//! What a drag does over the sidebar. A card is pinned where it is let go,
//! songs go onto a playlist, and a button that it rests on opens what is
//! behind it.
use super::sidebar::{peek, row_key};
use super::*;
use crate::carry::{self, Carry, Lifted};
use crate::folders::{self, DropAt, Place as Surface, Subject};
use crate::ui::look::Look;
use crate::{album_actions, menus, playlists};
use featherplay_core::model::VideoType;
use rune::{PayloadHover, PointerEvent, PointerPress, Tx, WakeKey};

/// How long a drag rests on a button until that opens.
const REST: f64 = 0.45;
const OPENS: WakeKey = WakeKey::new(u64::from_be_bytes(*b"dragRest"));
/// The part of a pin, at its top and its foot, where a drag points between two.
const EDGE: f32 = 8.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Opens {
    /// Everything of a kind, in the place of the short list.
    Everything,
    Kind(Kind),
    /// The drawer, from the button in the top row.
    Menu,
}

/// What letting go would do, and to what. A list can change under a pointer
/// that rests, and what was shown then is not done to another one.
#[derive(Clone, PartialEq, Eq)]
enum On {
    /// Pins it before the pin with this key, or after them all.
    Between(Option<String>),
    /// Puts its songs into this playlist, by id.
    Into(String),
    File(DropAt),
    Opens(Opens),
}

#[derive(Default)]
pub(super) struct Drops {
    /// The element that the drag is over, and what it would do there.
    on: Option<(String, On)>,
    /// That, as it was let go. In a list that scrolls under it, Rune can say
    /// that the drag has left before it brings the drop.
    last: Option<(String, On)>,
    /// Where the pointer was when that was said. Only a move says more.
    at: Option<(f32, f32)>,
    rest: Option<(Opens, f64)>,
    /// The drawer has come out for this drag, and goes with it.
    opened: bool,
    /// That drag is over. What was let go arrives after the poll that sees
    /// this, and needs the drawer still.
    over: bool,
    pub(super) outside: bool,
}

impl Drops {
    /// Whether this is what would take what is held.
    fn would_take(&self, owner: &str, what: &On) -> bool {
        let on = self.on.as_ref();
        on.is_some_and(|(key, on)| key == owner && on == what)
    }
}

/// With its ground on while it would take what is held.
fn lit(s: &State, el: El, owner: &str, what: &On) -> El {
    if s.home.shortcuts.drops.would_take(owner, what) {
        el.border(2., s.look.ink).fill(s.look.hover)
    } else {
        el
    }
}

/// Where it would stand among the pins of this list.
pub(super) fn line(sc: &Shortcuts, list: usize, look: &Look, wide: f32) -> Option<El> {
    let Some((_, On::Between(before))) = &sc.drops.on else {
        return None;
    };
    let at = place(&sc.pins, before.as_deref())?;
    let rows = sc.sidebar_rows[list].iter();
    let nth = rows
        .take_while(|row| matches!(row, SidebarRow::Pin(i) if *i < at))
        .count();
    let y = (nth as f32 * sidebar::ROW - 1.).max(0.);
    let line = el().key("pin-line").absolute(0., y).size(wide, 2.);
    Some(line.radius(1.).fill(look.accent).inert())
}

/// The place of the pin with this key, or the one after them all.
fn place(pins: &[Entry], before: Option<&str>) -> Option<usize> {
    let Some(key) = before else {
        return Some(pins.len());
    };
    pins.iter().position(|pin| pin.key() == key)
}

/// An element that a drag can be let go on: `on` says what that does at a
/// height in it, `drop` does it. `rests` is for a finger that has lifted this
/// one itself, and went nowhere.
fn takes(
    el: El,
    owner: String,
    accepts: impl Fn(&State, &Carry) -> bool + 'static,
    on: impl Fn(&State, &Carry, &PointerEvent) -> Option<On> + 'static,
    drop: impl Fn(&mut State, &Carry, On) + 'static,
    rests: impl Fn(&mut State, PointerPress, &mut Tx) + 'static,
) -> El {
    let on = std::rc::Rc::new(on);
    let (hovers, took, id) = (on.clone(), owner.clone(), owner.clone());
    // A list has a copy of its own of the login it was read with.
    let accepts =
        move |s: &State, held: &Carry| menus::current(s, &held.source) && accepts(s, held);
    let over = move |s: &mut State, held: &Carry, at: &PayloadHover, tx: &mut Tx| {
        // The one it leaves hears of it before the one it comes to.
        let point = at.point().filter(|_| !at.left());
        let now = point.and_then(|point| hovers(s, held, &point));
        let drops = &mut s.home.shortcuts.drops;
        let mine = drops.on.as_ref().filter(|(key, _)| *key == owner);
        let same = mine.map(|(_, on)| on) == now.as_ref();
        let point = point.map(|at| (at.window_x, at.window_y));
        let still = point.is_some() && drops.at == point;
        if !at.left() {
            drops.at = point;
            if same {
                return carry::unchanged(at, tx);
            }
        }
        // It has gone, or something else has come under it.
        if still || now.is_none() {
            let ended = at.left() && !tx.is_app_dragging();
            drops.last = drops.on.take().filter(|_| ended);
            drops.rest = None;
            return;
        }
        drops.rest = match now {
            Some(On::Opens(what)) => {
                let at = tx.clock() + REST;
                tx.wake_at_key(OPENS, at);
                Some((what, at))
            }
            _ => None,
        };
        drops.on = now.map(|on| (owner.clone(), on));
    };
    let drop = move |s: &mut State, held: &Carry, at: &PointerEvent| {
        let now = on(s, held, at);
        let drops = &mut s.home.shortcuts.drops;
        let last = drops.last.take();
        let shown = drops.on.take().or(last).filter(|(key, _)| *key == took);
        drops.rest = None;
        if let Some(now) = now
            && shown.is_some_and(|(_, on)| on == now)
        {
            drop(s, held, now);
        }
    };
    carry::takes(el, &id, accepts, over, drop, rests)
}

/// What is still there of what was lifted.
fn still<'a>(s: &State, held: &'a Carry) -> Vec<&'a HomeItem> {
    let shelf = held.from == Lifted::Shelf && s.library() == Page::Library;
    let here = shelf.then(|| s.browse.cards_here());
    let there = held.items.iter().filter(|item| {
        let id = Entry::card(item).map(|entry| entry.id);
        here.as_ref()
            .is_none_or(|here| id.is_some_and(|id| here.contains(&*id)))
    });
    there.collect()
}

fn pinnable(s: &State, held: &Carry) -> bool {
    held.items
        .iter()
        .any(|item| super::card_pinned(s, item).is_some())
}

/// Whether these can be pins of this list, and are seen there then.
fn pinnable_in(s: &State, held: &Carry, list: usize) -> bool {
    let kind = |item| Entry::card(item).is_some_and(|entry| entry.kind as usize == list);
    pinnable(s, held) && (list == SHORT || held.items.iter().all(kind))
}

/// Whether this is a playlist of the person's own that these are not in.
fn own(s: &State, entry: &Entry, held: &Carry) -> bool {
    let same = |id: &PlaylistId| bare_playlist_id(&id.0) == entry.id;
    entry.kind == Kind::Playlist
        && matches!(s.home.sidebar_playlist(&entry.id), Some((_, true)))
        && !matches!(&held.from, Lifted::Playlist(id) if same(id))
        && !held
            .items
            .iter()
            .any(|item| matches!(item, HomeItem::Playlist(p) if same(&p.id)))
}

/// The pin, of any kind, that comes after a place among those of this list: the
/// one that is there, or else the one behind the last of them.
fn after(sc: &Shortcuts, list: usize, nth: usize) -> Option<String> {
    let pin = |row: usize| match sc.sidebar_rows[list].get(row) {
        Some(SidebarRow::Pin(i)) => Some(*i),
        _ => None,
    };
    let last = || Some(pin(nth.checked_sub(1)?)? + 1);
    let at = pin(nth).or_else(last)?;
    sc.pins.get(at).map(Entry::key)
}

fn over_row(s: &State, held: &Carry, list: usize, place: &Place, y: f32) -> Option<On> {
    let sc = &s.home.shortcuts;
    let (i, entry, _) = sidebar_row(s, place)?;
    // On itself it has not gone anywhere.
    if held.is_of(&row_key(list, entry)) {
        return None;
    }
    if matches!(held.from, Lifted::Folder(_)) {
        return None;
    }
    if list == Kind::Playlist as usize
        && i >= sc.sidebar_pins[list]
        && folders::folder_of(s, &entry.id).is_some()
        && held
            .items
            .iter()
            .any(|i| matches!(i, HomeItem::Playlist(_)))
    {
        // A playlist dropped on a member changes local order only. It must
        // never fall through to adding songs to a service playlist.
        return folders::destination(
            s,
            held,
            Surface::Sidebar,
            &Subject::Playlist(entry.id.clone()),
            y > sidebar::ROW / 2.,
        )
        .map(On::File);
    }
    // Going past a folder boundary must not copy all of the member's songs
    // into the next owned playlist. Pin edges still work as before.
    let into = || {
        (own(s, entry, held) && !folders::show_outside(s, held)).then(|| On::Into(entry.id.clone()))
    };
    if !pinnable_in(s, held, list) {
        return into();
    }
    let between = |nth| Some(On::Between(after(sc, list, nth)));
    // A playlist is a place for songs. A pin has a new one beside it, at its
    // edges, and another pin anywhere.
    let songs = entry.kind == Kind::Playlist;
    let pins = sc.sidebar_pins[list];
    let pinned = |item| super::card_pinned(s, item) == Some(true);
    let edge = !(EDGE..=sidebar::ROW - EDGE).contains(&y);
    if i < pins && (!songs || edge || held.items.iter().all(pinned)) {
        return between(i + usize::from(y > sidebar::ROW / 2.));
    }
    // All after the pins of the short list stands for their end. In a whole one
    // only the next row does, or a card would be pinned out of sight.
    let end = list == SHORT || i == pins;
    if songs && (list == SHORT || !end || y >= EDGE) {
        return into();
    }
    end.then(|| between(pins)).flatten()
}

/// A row of either list: a drag onto it, and one that begins on it. `menu` is
/// what a finger that rests on it asks for.
pub(super) fn on_row(
    s: &State,
    item: El,
    list: usize,
    entry: &Entry,
    menu: impl Fn(&mut State, PointerPress, &mut Tx) + 'static,
) -> El {
    let owner = row_key(list, entry);
    let [place, over, near, held] = std::array::from_fn(|_| entry.place());
    let into = On::Into(entry.id.clone());
    let item = marked(s, lit(s, item, &owner, &into), &owner, None);
    let what = move |s: &State| {
        let sc = &s.home.shortcuts;
        let card = sc.card_of(sidebar_row(s, &held)?.1);
        Some(Carry::new(vec![card], s.source(), Lifted::Elsewhere))
    };
    let item = carry::shows(carry::lifts(item, &owner, what, |_, _, _| ()));
    let item = if matches!(place, Place::Playlist(_)) && folders::ready(s) {
        folders::above_pointer(item)
    } else {
        item
    };
    takes(
        item,
        owner,
        // Also what it does not take ends here, and is not pinned behind it.
        move |s, held| {
            let mut spots = [0., sidebar::ROW / 2.].into_iter();
            list == SHORT || spots.any(|y| over_row(s, held, list, &near, y).is_some())
        },
        move |s, held, at| over_row(s, held, list, &over, at.y),
        move |s, held, on| match on {
            On::Between(before) => pin_before(s, &still(s, held), before.as_deref()),
            On::Into(id) => {
                let to = sidebar_row(s, &place);
                if let Some(title) = to.map(|(_, entry, _)| plain(&entry.title).into_owned()) {
                    put(s, held, (PlaylistId(id), title));
                }
            }
            On::File(at) => folders::release(s, held, at),
            On::Opens(_) => {}
        },
        menu,
    )
}

impl Home {
    // Let a row stay under a resting pointer. The gutters and gaps still scroll.
    pub(crate) fn hold_folder(&self, list: El) -> El {
        if matches!(
            self.shortcuts.drops.on,
            Some((_, On::File(DropAt::Into(_) | DropAt::BesideFolder(..))))
        ) {
            list.scroll_drag_auto_scroll(rune::DragAutoScroll::disabled())
        } else {
            list
        }
    }
}

fn marked(s: &State, item: El, key: &str, card: Option<f32>) -> El {
    let Some((owner, On::File(at))) = &s.home.shortcuts.drops.on else {
        return item;
    };
    if owner != key {
        return item;
    }
    let (DropAt::BesideMember(_, _, after) | DropAt::BesideFolder(_, after)) = at else {
        return item.border(2., s.look.ink).fill(s.look.tone);
    };
    let bar = el().fill(s.look.ink).radius(1.).inert();
    let line = match card {
        Some(side) => bar
            .absolute(if *after { side + 6. } else { -8. }, 0.)
            .size(2., side),
        None => bar
            .pin(
                Some(4.),
                (!after).then_some(0.),
                Some(4.),
                after.then_some(0.),
            )
            .h(2.),
    };
    item.child(line)
}

/// One hover/drop guard for the shelf and the sidebar. A line marks an
/// insertion. An outline means the target itself, including a closed folder.
pub(crate) fn folder_target(
    s: &State,
    item: El,
    owner: &str,
    place: Surface,
    target: Subject,
    card: Option<f32>,
    menu: impl Fn(&mut State, PointerPress, &mut Tx) + 'static,
) -> El {
    let item = marked(s, item, owner, card);
    let accepts = target.clone();
    takes(
        item,
        owner.into(),
        move |s, held| folders::destination(s, held, place, &accepts, false).is_some(),
        move |s, held, at| {
            let after = match card {
                Some(side) => at.x > side * 0.5,
                None if place == Surface::Sidebar => at.y > sidebar::ROW * 0.5,
                None => at.y > crate::ui::tokens::height::SONG * 0.5,
            };
            folders::destination(s, held, place, &target, after).map(On::File)
        },
        |s, held, on| {
            if let On::File(at) = on {
                folders::release(s, held, at)
            }
        },
        menu,
    )
}

/// All around the rows of the short list. What is let go there is the last pin.
pub(super) fn on_pins(list: El) -> El {
    takes(
        list,
        "sidebar-list".into(),
        pinnable,
        |_, _, _| Some(On::Between(None)),
        |s, held, on| {
            if let On::Between(before) = on {
                pin_before(s, &still(s, held), before.as_deref());
            }
        },
        |_, _, _| (),
    )
}

/// Pins these so that they stand before the pin with this key, or after them
/// all. Those that are pins already move there.
pub(super) fn pin_before(s: &mut State, items: &[&HomeItem], before: Option<&str>) {
    let entries = items.iter().filter_map(|item| Entry::card(item));
    pin_entries(s, entries.collect(), before);
}

/// The same for a pin and a place among those of this list.
pub(super) fn pin_to(s: &mut State, entry: Entry, list: usize, nth: usize) {
    let before = after(&s.home.shortcuts, list, nth);
    pin_entries(s, vec![entry], before.as_deref());
}

fn pin_entries(s: &mut State, entries: Vec<Entry>, before: Option<&str>) {
    let stays = |pin: &&Entry| !entries.iter().any(|entry| entry.same(pin));
    let pins = &s.home.shortcuts.pins;
    let Some(at) = place(pins, before) else {
        return;
    };
    let before = pins.iter().skip(at).find(stays).map(Entry::key);
    change_all(s, entries, Command::Pin, Some(before));
}

fn put(s: &mut State, held: &Carry, to: (PlaylistId, String)) {
    let items = still(s, held).into_iter().cloned().collect();
    let source = held.source.clone();
    let origin = source.clone();
    let done = move |s: &mut State, found: menus::Gathered| {
        let notes = found.notes();
        playlists::put(s, origin, to, found.tracks, notes);
    };
    menus::gather(s, source, items, |_| true, done);
}

/// A song let go on Liked is liked.
pub(super) fn on_liked(s: &State, link: El) -> El {
    let into = On::Into("LM".into());
    let link = lit(s, link, "liked-songs", &into);
    let song =
        |item: &HomeItem| matches!(item, HomeItem::Track(t) if t.video_type != VideoType::Episode);
    let liked = |held: &Carry| matches!(&held.from, Lifted::Playlist(id) if bare_playlist_id(&id.0) == "LM");
    takes(
        link,
        "liked-songs".into(),
        move |s, held| {
            !s.following()
                && s.menus.rating_album.is_none()
                && !liked(held)
                && held.items.len() == 1
                && held.items.iter().all(song)
        },
        move |_, _, _| Some(into.clone()),
        |s, held, _| {
            if let [song] = &carry::songs(&held.items)[..] {
                album_actions::rate_song(s, held.source.clone(), song, true);
            }
        },
        |_, _, _| (),
    )
}

/// The button for a new playlist, which begins with what is let go on it.
pub(super) fn on_new(s: &State, button: El) -> El {
    const KEY: &str = sidebar::NEW;
    let into = On::Into(KEY.into());
    let button = lit(s, button, KEY, &into);
    takes(
        button,
        KEY.into(),
        |s, held| s.signed_in && !held.items.is_empty(),
        move |_, _, _| Some(into.clone()),
        |s, held, _| {
            let items = still(s, held).into_iter().cloned().collect();
            let source = held.source.clone();
            let origin = source.clone();
            menus::gather(
                s,
                source,
                items,
                |_| true,
                move |s, found| {
                    let notes = found.notes();
                    let tracks = found.tracks;
                    // What was opened since stays as it is, and the songs wait for it.
                    if menus::visible(s) {
                        let ready = menus::ready(s, &tracks, &notes);
                        let new = move |s: &mut State| {
                            playlists::create_with(s, origin.clone(), tracks.clone(), KEY);
                        };
                        return s.tell(ready.act(s.tr("New playlist"), new));
                    }
                    playlists::create_with(s, origin, tracks, KEY);
                    if !notes.is_empty() {
                        s.tell(notes.join(". "));
                    }
                },
            );
        },
        |_, _, _| (),
    )
}

/// A button that opens when a drag rests on it.
pub(super) fn opens(s: &State, button: El, key: &'static str, what: Opens) -> El {
    let button = lit(s, button, key, &On::Opens(what));
    takes(
        button,
        key.into(),
        move |s, _| match what {
            Opens::Everything => sidebar_list(s) == SHORT,
            Opens::Kind(kind) => sidebar_kind(s) != kind,
            // A rail has no tabs. They are in the drawer.
            Opens::Menu => s.signed_in && s.sidebar.expandable(s),
        },
        move |_, _, _| Some(On::Opens(what)),
        |_, _, _| (),
        |_, _, _| (),
    )
}

/// The button in the top row that has the sidebar behind it.
pub(crate) fn opens_sidebar(s: &State, button: El) -> El {
    opens(s, button, "sidebar", Opens::Menu)
}

/// Whether the drawer is only there for the drag that is under way.
pub(crate) fn opened_by_drag(s: &State) -> bool {
    s.home.shortcuts.drops.opened
}

/// Opens what a drag rests on, and tidies up after a drag. Says whether to
/// build again.
pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let drag = tx.active_app_drag();
    let outside = drag
        .as_ref()
        .and_then(|d| d.payload().downcast_ref::<Carry>())
        .is_some_and(|held| folders::show_outside(s, held));
    let drops = &mut s.home.shortcuts.drops;
    let changed = std::mem::replace(&mut drops.outside, outside) != outside;
    let Some(held) = drag else {
        // What it would do stays for the drop, which comes after this. The
        // element hears that the drag has left it.
        let was = drops.rest.take().is_some() || changed;
        drops.at = None;
        let peeks = s.home.shortcuts.peek.is_some();
        if !drops.opened && !peeks {
            return was;
        }
        drops.over = !drops.over;
        if drops.over {
            tx.wake_after(std::time::Duration::ZERO);
            return was;
        }
        if std::mem::take(&mut drops.opened) {
            crate::shell::close_sidebar(s);
        }
        if peeks {
            peek(s, None);
        }
        return true;
    };
    (drops.over, drops.last) = (false, None);
    if held.pointer().map(|[x, y]| (x, y)) != drops.at {
        // It has moved, and can come back to the same point.
        drops.at = None;
    }
    let Some((what, at)) = drops.rest else {
        return changed;
    };
    if tx.clock() < at {
        tx.wake_at_key(OPENS, at);
        return changed;
    }
    (drops.on, drops.rest) = (None, None);
    let kind = match what {
        Opens::Kind(kind) => kind,
        _ => Kind::Playlist,
    };
    if !matches!(what, Opens::Kind(_)) && s.sidebar.expandable(s) {
        crate::shell::open_sidebar(s);
        s.home.shortcuts.drops.opened = true;
    }
    peek(s, Some(kind));
    true
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::super::sidebar::sidebar_key;
    use super::*;
    use crate::browse::{perf_ready, tests::wait_for};
    use featherplay_controller::controller::{Action, UiEvent};
    use featherplay_core::model::{LikeStatus, TrackId};
    use rune::{Runtime, tooling::HeadlessScopeGuard};

    fn album(id: &str) -> HomeItem {
        HomeItem::Album(AlbumSummary {
            id: AlbumId(id.into()),
            title: format!("Album {id}"),
            artists: Vec::new(),
            year: None,
            thumbnail: None,
            single: false,
            list: None,
        })
    }

    /// The Library with a playlist of the person's own and two albums as pins,
    /// in this order.
    fn window(width: f32) -> (Runtime<State>, String) {
        let mut s = crate::probe::start("library", true).unwrap();
        s.settings.sidebar_short = true;
        let lists = s.transport.catalog.fixtures().unwrap();
        let lists = lists.library_playlists().unwrap();
        let own = lists.iter().find(|p| p.owned).unwrap().clone();
        let id = bare_playlist_id(&own.id.0).to_owned();
        let lists: Vec<_> = lists.into_iter().map(HomeItem::Playlist).collect();
        library(&mut s.home, &lists, LibraryList::Playlists);
        let pins = [HomeItem::Playlist(own), album("a"), album("b")];
        pin_before(&mut s, &pins.iter().collect::<Vec<_>>(), None);
        let mut rt = crate::browse::tests::still(s, (width, 900.));
        rt.frame(0.25);
        (rt, id)
    }

    fn at(rt: &Runtime<State>, key: &str, y: f32) -> (f32, f32) {
        let [left, top, w, _] = rt.presented(key).unwrap_or_else(|| panic!("{key}")).0;
        (left + w * 0.5, top + y)
    }

    fn hold(rt: &mut Runtime<State>, from: (f32, f32), to: (f32, f32)) {
        rt.pointer_down(from.0, from.1);
        rt.pointer_move(from.0 + 12., from.1);
        rt.pointer_move(to.0, to.1);
        rt.frame(1. / 60.);
    }

    fn drag(rt: &mut Runtime<State>, from: (f32, f32), to: (f32, f32)) {
        hold(rt, from, to);
        let_go(rt, to);
    }

    fn let_go(rt: &mut Runtime<State>, at: (f32, f32)) {
        rt.pointer_up(at.0, at.1);
        // Without a window, a timer in a longer step comes before the drop.
        rt.frame(0.005);
        rt.frame(0.1);
    }

    fn says(rt: &Runtime<State>, what: &str) -> bool {
        let all = rt.elements().into_iter();
        all.filter_map(|e| e.text).any(|text| text.contains(what))
    }

    #[test]
    fn songs_let_go_on_a_playlist_on_liked_and_on_new() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, own) = window(1280.);
        rt.click("library-songs");
        wait_for(&mut rt, "songs", |rt| perf_ready(&rt.state) == Ok(true));
        rt.frame(0.25);
        let song = at(&rt, "browse-row-0-1", 28.);
        let row = at(&rt, &sidebar_key(&rt.state, SHORT, 0), 20.);
        drag(&mut rt, song, row);
        wait_for(&mut rt, "the songs", |rt| says(rt, "Saved to"));
        rt.frame(0.25);
        rt.click("notice-act");
        wait_for(&mut rt, "Undo", |rt| says(rt, "Removed from"));

        // They are in it already where they come from.
        let track = rt.state.browse_visible_song(1).unwrap().clone();
        let from = Lifted::Playlist(PlaylistId(format!("VL{own}")));
        let mut held = Carry::new(
            vec![HomeItem::Track(track.clone())],
            rt.state.source(),
            from,
        );
        let over = |held: &Carry, i: usize| {
            let (entry, _) = rt.state.home.shortcuts.sidebar_entry(SHORT, i).unwrap();
            over_row(&rt.state, held, SHORT, &entry.place(), 20.)
        };
        assert!(over(&held, 0).is_none());
        held.from = Lifted::Elsewhere;
        assert!(over(&held, 0) == Some(On::Into(own.clone())));
        assert!(over(&held, 1).is_none());

        rt.update(|s, _| menus::confirm_rating(s, &track.id, LikeStatus::Dislike));
        let mut sent = rt.state.transport.capture_actions();
        let mut rated = || {
            std::iter::from_fn(|| sent.try_recv().ok())
                .filter_map(|a| match a {
                    Action::RateFrom(id, status, _) if id == track.id => Some(status),
                    Action::RateAlbum(ids, status, _) if ids == [track.id.clone()] => Some(status),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let liked = at(&rt, "liked-songs", 20.);
        let done = UiEvent::RatingResult(track.id.clone(), Some(LikeStatus::Like));
        drag(&mut rt, song, liked);
        assert_eq!(rated(), [LikeStatus::Like]);
        rt.update(|s, _| s.event(done));
        rt.frame(0.1);
        assert!(says(&rt, "Added to Liked songs") && rt.find("notice-act").is_none());
        drag(&mut rt, song, liked);
        assert_eq!(rated(), [LikeStatus::Like], "it is sent again");
        rt.state.transport.restore_actions();

        let new = at(&rt, "sidebar-create", 16.);
        drag(&mut rt, song, new);
        assert!(rt.find("playlist-submit").is_some() && says(&rt, "1 song"));
    }

    fn songs(rt: &mut Runtime<State>) -> (f32, f32) {
        rt.click("library-songs");
        wait_for(rt, "songs", |rt| perf_ready(&rt.state) == Ok(true));
        rt.frame(0.25);
        at(rt, "browse-row-0-1", 28.)
    }

    fn added(rt: &Runtime<State>, id: &str) -> usize {
        let lists = rt.state.transport.catalog.fixtures().unwrap();
        lists.added(&PlaylistId(id.into())).len()
    }

    /// The sidebar with all playlists: a saved one, then two of one's own.
    fn playlists_of(rt: &mut Runtime<State>) {
        let lists = ["x", "a", "b"].map(|id| {
            HomeItem::Playlist(PlaylistSummary {
                id: PlaylistId(id.into()),
                title: id.into(),
                author: None,
                count: None,
                views: None,
                avatar: None,
                thumbnail: None,
                web_only: false,
                owned: id != "x",
            })
        });
        rt.update(|s, _| {
            library(&mut s.home, &lists, LibraryList::Playlists);
            sidebar::choose(s, false, Kind::Playlist);
        });
        rt.frame(0.25);
    }

    /// Where the row of this playlist is.
    fn row(rt: &Runtime<State>, id: &str) -> (f32, f32) {
        let sc = &rt.state.home.shortcuts;
        let is = |i: &usize| sc.sidebar_entry(0, *i).is_some_and(|(x, _)| x.id == id);
        at(
            rt,
            &sidebar_key(&rt.state, 0, (0..9).find(is).unwrap()),
            20.,
        )
    }

    fn remove(rt: &mut Runtime<State>, id: &str) {
        rt.update(|s, _| {
            sidebar::playlist_changed(s, &PlaylistId(id.into()), None);
        });
        rt.frame(0.1);
    }

    #[test]
    fn a_playlist_that_comes_under_a_resting_drag_does_not_take_it() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, _) = window(1280.);
        let song = songs(&mut rt);
        playlists_of(&mut rt);
        let a = row(&rt, "a");
        hold(&mut rt, song, a);
        assert!(rt.state.home.shortcuts.drops.on.is_some());
        remove(&mut rt, "x");
        assert_eq!(row(&rt, "b"), a);
        // A window can be told of the same place again.
        rt.pointer_move(a.0, a.1);
        rt.frame(0.1);
        let_go(&mut rt, a);
        rt.frame(0.25);
        assert_eq!([added(&rt, "a"), added(&rt, "b")], [0, 0]);
        // A move aims at it.
        hold(&mut rt, song, a);
        rt.pointer_up(a.0, a.1);
        wait_for(&mut rt, "the song", |rt| says(rt, "Saved to"));
        assert_eq!([added(&rt, "a"), added(&rt, "b")], [0, 1]);
    }

    /// Neither a click nor a key that is held goes over to the next row. The
    /// focus does.
    #[test]
    fn a_press_ends_with_its_row_and_the_focus_goes_to_the_next() {
        use rune::Key;
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, _) = window(1280.);
        playlists_of(&mut rt);
        let page = rt.state.page;
        let (x, y) = row(&rt, "x");
        rt.pointer_down(x, y);
        rt.frame(0.02);
        remove(&mut rt, "x");
        assert_eq!(row(&rt, "a"), (x, y));
        let_go(&mut rt, (x, y));
        assert!(rt.state.page == page, "it opened the next one");

        rt.update(|s, tx| tx.focus(sidebar_key(s, 0, 0), true));
        rt.frame(0.1);
        remove(&mut rt, "a");
        let focus = |rt: &Runtime<State>| {
            let mut all = rt.elements().into_iter();
            all.find(|e| e.focused).and_then(|e| e.key)
        };
        assert_eq!(focus(&rt), Some(sidebar_key(&rt.state, 0, 0)));
        rt.repeat_key(Key::Enter.into());
        rt.frame(0.1);
        assert!(rt.state.page == page, "a key that is held opened it");
        rt.key_up(Key::Enter.into());
        rt.key(Key::Enter.into());
        rt.frame(0.1);
        assert!(rt.state.page == Page::List);
    }

    /// The same for the pin that `Alt` and an arrow move.
    #[test]
    fn keys_that_are_held_move_only_the_pin_they_began_on() {
        use rune::{Key, KeyEvent, Mods};
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, own) = window(1280.);
        let pins = |rt: &Runtime<State>| {
            let pins = rt.state.home.shortcuts.pins.iter();
            pins.map(|e| e.id.clone()).collect::<Vec<_>>()
        };
        let (key, mods) = (Key::Down, Mods::ALT);
        let down = KeyEvent { key, mods };
        rt.update(|s, tx| tx.focus(sidebar_key(s, SHORT, 0), true));
        rt.frame(0.1);
        rt.key(down.clone());
        rt.frame(0.1);
        assert_eq!(pins(&rt), ["a", &*own, "b"]);
        rt.repeat_key(down.clone());
        rt.frame(0.1);
        assert_eq!(pins(&rt), ["a", "b", &*own]);
        rt.update(|s, tx| tx.focus(sidebar_key(s, SHORT, 0), true));
        rt.frame(0.1);
        rt.repeat_key(down.clone());
        rt.frame(0.1);
        assert_eq!(pins(&rt), ["a", "b", &*own]);
    }

    #[test]
    fn a_row_that_changes_under_a_press_is_not_lifted() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, _) = window(1280.);
        playlists_of(&mut rt);
        let (x, y) = row(&rt, "a");
        rt.pointer_down(x, y);
        rt.frame(0.02);
        remove(&mut rt, "a");
        assert_eq!(row(&rt, "b"), (x, y));
        rt.pointer_move(x + 12., y);
        rt.frame(0.02);
        assert!(rt.active_app_drag().is_none(), "it lifted another one");
        rt.pointer_up(x + 12., y);
        rt.frame(0.1);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 12., y);
        rt.frame(0.02);
        assert!(rt.active_app_drag().is_some(), "a press of its own");
        rt.pointer_up(x + 12., y);
    }

    /// What was picked as the press went down is what a hand has, or nothing.
    #[test]
    fn a_hand_holds_what_was_there_when_it_pressed() {
        use rune::{Key, Mods};
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, own) = window(1280.);
        let song = songs(&mut rt);
        let to = at(&rt, &sidebar_key(&rt.state, SHORT, 0), 20.);
        let all = |rt: &mut Runtime<State>| {
            let (key, mods) = (Key::Command('a'), Mods::CMD);
            let event = rune::KeyEvent { key, mods };
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.1);
        };
        rt.pointer_down(song.0, song.1);
        rt.frame(0.02);
        all(&mut rt);
        assert!(says(&rt, "4 selected"));
        rt.pointer_move(song.0 + 12., song.1);
        rt.pointer_move(to.0, to.1);
        rt.frame(0.02);
        assert!(
            rt.active_app_drag().is_none(),
            "it took what was picked since"
        );
        let_go(&mut rt, to);
        assert_eq!(added(&rt, &own), 0);

        // The tools of what is picked do the same, and a click of its own acts.
        rt.click("browse-row-0-1");
        let ids = [0, 1, 2, 3].map(|i| rt.state.browse_visible_song(i).unwrap().id.clone());
        rt.update(|s, _| {
            for id in &ids {
                menus::confirm_rating(s, id, LikeStatus::Indifferent);
            }
        });
        rt.frame(0.1);
        let mut sent = rt.state.transport.capture_actions();
        let mut rated = || {
            let sent = std::iter::from_fn(|| sent.try_recv().ok());
            let sent = sent.filter_map(|a| match a {
                Action::RateFrom(id, to, _) => Some((vec![id], to)),
                _ => None,
            });
            sent.collect::<Vec<_>>()
        };
        let (x, y) = rt.find("picked-like").unwrap();
        rt.pointer_down(x, y);
        rt.frame(0.02);
        all(&mut rt);
        let_go(&mut rt, (x, y));
        assert!(rated().is_empty(), "it liked what was picked since");
    }

    /// A finger that rests on a song of an own playlist lifts it, and gets its
    /// menu when it goes nowhere.
    #[test]
    fn a_finger_that_rests_on_a_song_that_can_be_moved_opens_its_menu() {
        use rune::TouchPhase::{Ended, Started};
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("playlist", true).unwrap();
        let mut rt = crate::browse::tests::still(s, (1280., 900.));
        rt.frame(0.25);
        assert!(playlists::moves(&rt.state));
        let song = at(&rt, "playlist-pick-1", 28.);
        rt.touch(1, Started, song.0, song.1, rt.clock());
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
        assert!(rt.active_app_drag().is_some(), "it was not lifted");
        rt.touch(1, Ended, song.0, song.1, rt.clock());
        rt.frame(0.1);
        assert!(menus::song_open(&rt.state), "no menu");
    }

    #[test]
    fn a_drag_that_is_called_off_leaves_no_mark() {
        use rune::Key;
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, _) = window(1280.);
        let song = songs(&mut rt);
        playlists_of(&mut rt);
        let a = row(&rt, "a");
        hold(&mut rt, song, a);
        assert!(rt.state.home.shortcuts.drops.on.is_some());
        remove(&mut rt, "x");
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
        rt.frame(0.1);
        let_go(&mut rt, a);
        playlists_of(&mut rt);
        assert!(rt.state.home.shortcuts.drops.on.is_none());

        // Nor does it do anything, over the bar, outside or with Escape. This one
        // leaves from the edge of a list that scrolls.
        let new = at(&rt, "sidebar-create", 20.);
        let bar = at(&rt, "player-bar", 40.);
        for frame in [true, false] {
            for to in [Some(bar), Some((640., 950.)), None] {
                hold(&mut rt, song, new);
                assert!(rt.state.home.shortcuts.drops.on.is_some());
                if let Some(to) = to {
                    rt.pointer_move(to.0, to.1);
                } else {
                    rt.key(Key::Escape.into());
                    rt.key_up(Key::Escape.into());
                }
                if frame {
                    rt.frame(1. / 60.);
                }
                let_go(&mut rt, to.unwrap_or(new));
                rt.frame(0.25);
                assert!(rt.find("playlist-submit").is_none(), "{to:?}");
                assert!(rt.state.home.shortcuts.drops.on.is_none(), "{to:?}");
            }
        }
        drag(&mut rt, song, new);
        assert!(rt.find("playlist-submit").is_some());
    }

    fn named(s: &State, id: &str) -> Track {
        let songs = s.transport.catalog.fixtures().unwrap().library_songs();
        Track {
            id: TrackId(id.into()),
            ..songs.unwrap().swap_remove(0)
        }
    }

    /// The name of a playlist is not for the next account.
    #[test]
    fn what_was_said_goes_with_its_account() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, own) = window(1280.);
        for (signed_in, song) in [(true, "a"), (false, "b")] {
            rt.update(|s, _| {
                let (source, to) = (s.source(), (PlaylistId(own.clone()), "Private".to_owned()));
                let song = named(s, song);
                playlists::put(s, source, to, vec![song], Vec::new());
                s.notice("Private too");
            });
            wait_for(&mut rt, "the message", |rt| rt.find("notice-act").is_some());
            rt.update(|s, _| {
                let id = TrackId(song.into());
                menus::rate(s, &id, LikeStatus::Like, s.source());
                s.event(UiEvent::Account { signed_in });
            });
            rt.frame(0.02);
            assert!(!says(&rt, "Private") && rt.find("said").is_none());
            assert!(rt.state.said().is_none());
        }
    }

    /// Two additions follow each other. The second answers while the button of
    /// the first is held down.
    #[test]
    fn a_press_on_undo_is_only_for_the_message_that_it_began_on() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, own) = window(1280.);
        let put = |rt: &mut Runtime<State>, id: &str| {
            let (to, id) = ((PlaylistId(own.clone()), "Mine".to_owned()), id.to_owned());
            rt.update(|s, _| {
                let source = s.source();
                let song = named(s, &id);
                playlists::put(s, source, to, vec![song], Vec::new());
            });
        };
        let there = |rt: &Runtime<State>| {
            let lists = rt.state.transport.catalog.fixtures().unwrap();
            let there = lists.added(&PlaylistId(own.clone())).into_iter();
            there.map(|id| id.0).collect::<Vec<_>>()
        };
        put(&mut rt, "first");
        wait_for(&mut rt, "the first", |rt| rt.find("notice-act").is_some());
        rt.frame(0.3);
        let (x, y) = rt.find("notice-act").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.02);
        put(&mut rt, "second");
        wait_for(&mut rt, "the second", |rt| there(rt).len() == 2);
        for _ in 0..20 {
            rt.update(|s, _| _ = s.drain());
            std::thread::park_timeout(std::time::Duration::from_millis(5));
            rt.frame(0.02);
        }
        rt.pointer_up(x, y);
        rt.frame(0.1);
        for _ in 0..20 {
            rt.update(|s, _| _ = s.drain());
            std::thread::park_timeout(std::time::Duration::from_millis(5));
        }
        assert_eq!(there(&rt), ["first", "second"]);
        // The keyboard stays on the button, which is that of the second now.
        rt.update(|_, tx| tx.focus("notice-act", true));
        rt.frame(0.1);
        let second = rt.state.messages.last();
        put(&mut rt, "third");
        wait_for(&mut rt, "the third", |rt| {
            there(rt).len() == 3 && rt.state.messages.last() != second
        });
        rt.frame(0.3);
        rt.frame(0.1);
        assert_eq!(rt.presented_focus_key(), Some("notice-act"));
        // The three songs have the same title. A click where the previous
        // Undo was must leave this one there for a fresh press.
        let third = rt.state.messages.last();
        rt.click("notice-act");
        rt.frame(0.);
        assert!(rt.state.tells(third));
        assert_eq!(there(&rt), ["first", "second", "third"]);
        rt.frame(0.3);
        rt.click("notice-act");
        wait_for(&mut rt, "Undo", |rt| there(rt).len() < 3);
        assert_eq!(there(&rt), ["first", "second"]);
    }

    #[test]
    fn a_finger_that_rests_opens_the_menu_and_one_that_moves_moves_the_pin() {
        use rune::TouchPhase::{Ended, Moved, Started};
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, own) = window(1280.);
        let recent = album("recent");
        rt.update(|s, _| {
            let sc = &mut s.home.shortcuts;
            sc.recent = vec![Entry::card(&recent).unwrap()];
            sc.sidebar_rows[SHORT].truncate(sc.sidebar_pins[SHORT]);
            sc.sidebar_rows[SHORT].push(SidebarRow::Recent(0));
        });
        rt.frame(0.25);
        let pins = |rt: &Runtime<State>| {
            let pins = rt.state.home.shortcuts.pins.iter();
            pins.map(|e| e.id.clone()).collect::<Vec<_>>()
        };
        let row = at(&rt, &sidebar_key(&rt.state, SHORT, 3), 20.);
        let rest = |rt: &mut Runtime<State>| {
            rt.touch(1, Started, row.0, row.1, rt.clock());
            for _ in 0..60 {
                rt.frame(1. / 60.);
            }
            assert!(rt.active_app_drag().is_some(), "it was not lifted");
        };
        rest(&mut rt);
        rt.touch(1, Ended, row.0, row.1, rt.clock());
        rt.frame(0.1);
        assert_eq!(pins(&rt), [&*own, "a", "b"]);
        assert!(rt.find("sidebar-pin").is_some(), "no menu");
        rt.update(|s, _| s.home.shortcuts.dismiss_sidebar_menu());
        rt.frame(0.25);

        rest(&mut rt);
        let to = at(&rt, &sidebar_key(&rt.state, SHORT, 1), 4.);
        rt.touch(1, Moved, to.0, to.1, rt.clock());
        rt.frame(1. / 60.);
        rt.touch(1, Ended, to.0, to.1, rt.clock());
        rt.frame(0.25);
        assert_eq!(pins(&rt), [&*own, "recent", "a", "b"]);
        assert!(rt.find("sidebar-pin").is_none());
    }

    #[test]
    fn a_pin_goes_where_it_is_let_go_and_songs_of_a_card_into_a_playlist() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, own) = window(1280.);
        rt.click("library-albums");
        wait_for(&mut rt, "albums", |rt| perf_ready(&rt.state) == Ok(true));
        rt.frame(0.25);
        let own = own.as_str();
        let pins = |rt: &Runtime<State>| {
            let pins = rt.state.home.shortcuts.pins.iter();
            pins.map(|e| e.id.clone()).collect::<Vec<_>>()
        };
        assert_eq!(pins(&rt), [own, "a", "b"]);
        let row =
            |rt: &Runtime<State>, i: usize, y: f32| at(rt, &sidebar_key(&rt.state, SHORT, i), y);
        // Up, down, and to where it stands. A pin goes between the others also
        // over the middle of a playlist.
        for (from, to, want) in [
            ((2, 20.), (0, 2.), ["b", own, "a"]),
            ((0, 20.), (1, 30.), [own, "b", "a"]),
            ((1, 20.), (1, 30.), [own, "b", "a"]),
        ] {
            let (from, to) = (row(&rt, from.0, from.1), row(&rt, to.0, to.1));
            drag(&mut rt, from, to);
            rt.frame(0.25);
            assert_eq!(pins(&rt), want);
        }

        let card = rt.elements().into_iter().filter_map(|e| e.key);
        let card = card
            .into_iter()
            .find(|key| key.starts_with("card-demo-album"));
        let card = card.expect("an album on the shelf");
        let id = card["card-".len()..].to_owned();
        let from = at(&rt, &card, 40.);
        let to = row(&rt, 0, 20.);
        hold(&mut rt, from, to);
        assert!(
            rt.find("pin-line").is_none(),
            "it would go into the playlist"
        );
        rt.pointer_up(to.0, to.1);
        wait_for(&mut rt, "its songs", |rt| says(rt, "Saved to"));
        assert_eq!(pins(&rt), [own, "b", "a"]);
        let to = row(&rt, 1, 4.);
        hold(&mut rt, from, to);
        assert!(rt.find("pin-line").is_some());
        let_go(&mut rt, to);
        rt.frame(0.25);
        assert_eq!(pins(&rt), [own, &id, "b", "a"]);
        assert!(rt.find("pin-line").is_none());

        // One that is not the person's own takes neither.
        rt.update(|s, _| {
            s.home.shortcuts.playlists.get_mut(own).unwrap().1 = false;
        });
        let card = rt.elements().into_iter().filter_map(|e| e.key);
        let mut card = card.filter(|key| key.starts_with("card-demo-album") && !key.ends_with(&id));
        let from = at(&rt, &card.next().expect("another album"), 40.);
        let to = row(&rt, 0, 20.);
        hold(&mut rt, from, to);
        assert!(rt.state.home.shortcuts.drops.on.is_none());
        let_go(&mut rt, to);
        rt.frame(0.25);
        assert_eq!(pins(&rt), [own, &id, "b", "a"]);
    }

    #[test]
    fn a_button_opens_once_a_drag_rests_on_it_and_the_drawer_goes_with_the_drag() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, own) = window(860.);
        rt.click("library-kinds");
        rt.frame(0.1);
        rt.click("library-songs");
        wait_for(&mut rt, "songs", |rt| perf_ready(&rt.state) == Ok(true));
        rt.frame(0.25);
        let song = at(&rt, "browse-row-0-1", 28.);
        let menu = at(&rt, "sidebar", 18.);
        hold(&mut rt, song, menu);
        rt.frame(0.4);
        assert!(!rt.state.sidebar.open);
        // Going on starts again.
        rt.pointer_move(500., 600.);
        rt.frame(1. / 60.);
        rt.frame(0.2);
        assert!(!rt.state.sidebar.open);
        rt.pointer_move(menu.0, menu.1);
        rt.frame(1. / 60.);
        rt.frame(0.4);
        assert!(!rt.state.sidebar.open);
        rt.frame(0.1);
        rt.frame(0.1);
        assert!(rt.state.sidebar.open && sidebar_list(&rt.state) == 0);
        let kind = |rt: &Runtime<State>| sidebar_kind(&rt.state);
        for (tab, opens) in [
            ("sidebar-artists", Kind::Artist),
            ("sidebar-playlists", Kind::Playlist),
        ] {
            let tab = at(&rt, tab, 16.);
            rt.pointer_move(tab.0, tab.1);
            rt.frame(0.1);
            assert!(kind(&rt) != opens);
            rt.frame(0.4);
            rt.frame(0.1);
            assert!(kind(&rt) == opens);
            // Its rows are there once they can be seen.
            rt.frame(0.1);
        }
        let rows = 0..rt.state.home.shortcuts.sidebar_rows[0].len();
        let list = &rt.state.home.shortcuts;
        let mine = |&i: &usize| list.sidebar_entry(0, i).unwrap().0.id == own;
        let mine = rows.into_iter().find(mine).unwrap();
        let to = at(&rt, &sidebar_key(&rt.state, 0, mine), 20.);
        rt.pointer_move(to.0, to.1);
        rt.frame(1. / 60.);
        rt.pointer_up(to.0, to.1);
        wait_for(&mut rt, "the songs", |rt| says(rt, "Saved to"));
        rt.frame(0.25);
        assert!(!rt.state.sidebar.open, "the drawer stays");

        // The same with nothing done.
        hold(&mut rt, song, menu);
        rt.frame(0.5);
        rt.frame(0.1);
        assert!(rt.state.sidebar.open);
        rt.pointer_move(700., 600.);
        rt.pointer_up(700., 600.);
        rt.frame(0.1);
        rt.frame(0.1);
        assert!(!rt.state.sidebar.open);
        // What was chosen is as it was.
        assert_eq!(sidebar_list(&rt.state), SHORT);
    }

    /// The pins of one kind stand in an order of all of them.
    #[test]
    fn the_whole_list_pins_and_orders_too() {
        use rune::{KeyEvent, Mods};
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, own) = window(1280.);
        let list = Kind::Album as usize;
        let albums: Vec<_> = ["c", "d", "e"].map(album).into();
        rt.update(|s, _| {
            library(&mut s.home, &albums, LibraryList::Albums);
            let own = HomeItem::Playlist(PlaylistSummary {
                id: PlaylistId("two".into()),
                title: "Two".into(),
                author: None,
                count: None,
                views: None,
                avatar: None,
                thumbnail: None,
                web_only: false,
                owned: true,
            });
            pin_before(s, &[&own], Some("album:b"));
            sidebar::choose(s, false, Kind::Album);
        });
        rt.frame(0.25);
        let own = own.as_str();
        let pins = |rt: &Runtime<State>| {
            let pins = rt.state.home.shortcuts.pins.iter();
            pins.map(|e| e.id.clone()).collect::<Vec<_>>()
        };
        assert_eq!(pins(&rt), [own, "a", "two", "b"]);
        let row = |rt: &Runtime<State>, id: &str, y: f32| {
            at(rt, &format!("sidebar-row-{list}-album:{id}"), y)
        };
        assert_eq!(row(&rt, "c", 0.).1 - row(&rt, "b", 0.).1, sidebar::ROW + 8.);
        let (from, to) = (row(&rt, "d", 20.), row(&rt, "b", 4.));
        hold(&mut rt, from, to);
        let line = rt.presented("pin-line").unwrap().0[1];
        assert_eq!(line, row(&rt, "b", -1.).1);
        let_go(&mut rt, to);
        rt.frame(0.25);
        assert_eq!(pins(&rt), [own, "a", "two", "d", "b"]);
        // The row after the pins is their end, and further down nothing is.
        for (over, want) in [("e", 5), ("c", 6)] {
            let (from, to) = (row(&rt, "c", 20.), row(&rt, over, 20.));
            let to = if over == "c" { (to.0, to.1 - 40.) } else { to };
            drag(&mut rt, from, to);
            rt.frame(0.25);
            assert_eq!(pins(&rt).len(), want, "{over}");
        }
        assert_eq!(pins(&rt), [own, "a", "two", "d", "b", "c"]);
        // The new first row is in sight.
        assert_eq!(rt.state.home.shortcuts.tops[list].get(), 0.);

        let mods = Mods::ALT;
        rt.update(|s, tx| tx.focus(sidebar_key(s, list, 0), true));
        rt.frame(0.1);
        for (key, want) in [
            (Key::Down, [own, "two", "d", "a", "b", "c"]),
            (Key::Up, [own, "two", "a", "d", "b", "c"]),
        ] {
            rt.key(KeyEvent { key, mods });
            rt.frame(0.1);
            assert_eq!(pins(&rt), want);
        }
    }
}
