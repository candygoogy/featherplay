//! The menu of a playlist, an album or an artist: at its row in the sidebar, at Liked songs,
//! and at the ⋯ of the page that shows it. The groups, their order and the words are made
//! once here. A page's menu leaves out only what stands beside its button.
use super::*;
use crate::folders::{self, Place as Surface};
use crate::ui::parts::list::over;
use crate::ui::parts::{Glyph, Say, menu, slots};
use crate::ui::tokens::Type;
use crate::{album_actions, menus, playlists};
use featherplay_controller::controller::{PlayingFrom, QueueAction};
use featherplay_controller::link::Link;
use rune::{PointerPress, Tx};

/// What the menu is of, and where it was asked for.
#[derive(Clone)]
pub(super) enum Of {
    Row(Place, PointerPress),
    Liked(PointerPress),
    /// The open page. Its rows came with this source, or haven't come yet.
    Playlist(Arc<Source>, bool),
    Album(Arc<Source>),
}

pub(super) struct Menu {
    of: Of,
    /// Keep the first confirmed commands until dismissal. An old answer
    /// must never switch Remove to Delete while the listener uses the keys.
    ends: std::cell::OnceCell<Has>,
    /// Whether that was known when it opened. What comes later stands under the rows that
    /// are there, so none of them moves away from the pointer.
    known: bool,
    /// Whether a key opened it. Its commands run a frame after their own key.
    keys: bool,
    check: Option<browse::OwnerCheck>,
}

pub(crate) const PLAYLIST_TOOLS: &str = "playlist-tools";
pub(crate) const ALBUM_TOOLS: &str = "album-tools";

impl Of {
    fn page(&self) -> bool {
        matches!(self, Self::Playlist(..) | Self::Album(_))
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Row(a, _), Self::Row(b, _)) => a == b,
            (Self::Liked(_), Self::Liked(_)) => true,
            (Self::Playlist(a, _), Self::Playlist(b, _)) | (Self::Album(a), Self::Album(b)) => {
                Arc::ptr_eq(a, b)
            }
            _ => false,
        }
    }

    /// What the menu is about.
    fn entry(&self, s: &State) -> Option<Entry> {
        match self {
            Self::Row(place, _) => {
                let (_, entry, _) = sidebar_row(s, place)?;
                Some(entry.clone())
            }
            Self::Liked(_) => Some(Entry::new(Kind::Playlist, "LM", s.tr("Liked songs"))),
            Self::Playlist(source, whole) => {
                if *whole {
                    let list = playlists::active(s, source)?.summary.clone();
                    return Entry::card(&HomeItem::Playlist(list));
                }
                let id = bare_playlist_id(&browse::playlist_id(s)?.0);
                let sc = &s.home.shortcuts;
                let known = sc.stored.library[Kind::Playlist as usize].iter();
                let mut known = known.chain(&sc.pins).chain(&sc.recent);
                let known = known.find(|e| e.kind == Kind::Playlist && e.id == id && e.valid());
                let nameless = || Entry::new(Kind::Playlist, id, "");
                Some(known.cloned().unwrap_or_else(nameless))
            }
            Self::Album(source) => {
                let album = album_actions::active(s, source)?;
                let mut entry = Entry::new(Kind::Album, &album.id.0, album.title);
                entry.by = album.by.to_owned();
                entry.thumbnail = album.cover.map(str::to_owned);
                Some(entry)
            }
        }
    }

    /// What the library has of it now, which says how the menu ends. None while that is
    /// unknown or another edit is waiting for its answer.
    fn ends(&self, s: &State, entry: &Entry) -> Option<Has> {
        // Signed out a page still offers Save, which leads to the sign-in.
        let out = matches!(self, Self::Playlist(_, true)) && !s.signed_in;
        match (self, has(s, entry).or(out.then_some(Has::No))?) {
            (Self::Liked(_) | Self::Album(_), _) => None,
            // Without a name its page hasn't answered yet.
            (_, Has::No) => entry.valid().then_some(Has::No),
            _ if entry.kind != Kind::Playlist || playlists::editing(s, &entry.id) => None,
            (Self::Row(..) | Self::Playlist(_, false), _) if podcast_playlist(&entry.id) => None,
            (_, has) => Some(has),
        }
    }

    /// The disk row chooses the layout only. Until the live answer
    /// arrives, each command keeps its place but cannot be used.
    fn guess(&self, s: &State, entry: &Entry) -> Option<Has> {
        let id = &entry.id;
        if matches!(self, Self::Liked(_))
            || entry.kind != Kind::Playlist
            || account_playlist(id)
            || podcast_playlist(id)
        {
            return None;
        }
        let own = match s.home.sidebar_playlist(id) {
            Some((_, own)) => own,
            None => s.home.listed(id)?.owned,
        };
        Some(if own { Has::Own } else { Has::Saved })
    }
}

/// The row of the sidebar whose menu is open.
pub(super) fn of_row(s: &State) -> Option<String> {
    let Of::Row(place, _) = &s.home.shortcuts.sidebar_menu.as_ref()?.of else {
        return None;
    };
    let (i, ..) = sidebar_row(s, place)?;
    Some(sidebar::sidebar_key(s, sidebar_list(s), i))
}

fn open(s: &mut State, of: Of) {
    close_popup(s);
    let ends = std::cell::OnceCell::new();
    if let Some(entry) = of.entry(s)
        && let Some(now) = of.ends(s, &entry)
    {
        let _ = ends.set(now);
    }
    let check = match &of {
        Of::Row(Place::Playlist(id), _) => browse::OwnerCheck::start(s, id),
        _ => None,
    };
    let known = ends.get().is_some();
    s.home.shortcuts.sidebar_menu = Some(Menu {
        of,
        ends,
        known,
        keys: false,
        check,
    });
}

/// What takes its place elsewhere, or goes, takes the keyboard along.
pub(super) fn opened_by_key(s: &mut State) {
    if let Some(menu) = &mut s.home.shortcuts.sidebar_menu {
        menu.keys = true;
    }
}

pub(crate) fn dismiss(s: &mut State) {
    s.home.shortcuts.sidebar_menu = None;
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn is_open(s: &State) -> bool {
    s.home.shortcuts.sidebar_menu.is_some()
}

pub(super) fn open_row(s: &mut State, place: Place, at: PointerPress) {
    open(s, Of::Row(place, at));
}

/// Whether the menu of this row is open.
pub(super) fn marks(s: &State, place: &Place) -> bool {
    let menu = s.home.shortcuts.sidebar_menu.as_ref();
    menu.is_some_and(|menu| matches!(&menu.of, Of::Row(of, _) if of == place))
}

// Liked songs is a fixed navigation link, outside the virtual list.
pub(crate) fn liked_menu(s: &State, link: El) -> El {
    let source = s.source();
    drops::on_liked(s, link).on_secondary_press(move |s: &mut State, at, _| {
        if same_login(s, &source) && !crate::account::pending(s) {
            open(s, Of::Liked(at));
        }
    })
}

/// The ⋯ of a page, with its menu while that is open.
pub(crate) fn page_tools(s: &State, button: El, source: Arc<Source>, album: bool) -> El {
    let of = move |s: &State| {
        if album {
            Of::Album(source.clone())
        } else {
            let whole = playlists::active(s, &source).is_some();
            Of::Playlist(source.clone(), whole)
        }
    };
    let here = of(s);
    let menu = s.home.shortcuts.sidebar_menu.as_ref();
    let menu = menu.filter(|menu| menu.of.same(&here));
    let button = button
        .expanded(menu.is_some())
        .on_press(move |s: &mut State| {
            let of = of(s);
            if s.library_live() && of.entry(s).is_some() {
                menus::close(s);
                open(s, of);
            }
        });
    let mut base = row().key("page-tools").shrink_by(0.).child(button);
    if let Some(menu) = menu.and_then(|menu| view(s, menu)) {
        base = base.portal("home-popup", shown(s, menu));
    }
    if !album && let Some(menu) = folders::popup_at(s, PLAYLIST_TOOLS) {
        base = base.portal("home-popup", menu);
    }
    base
}

fn shown(s: &State, menu: El) -> El {
    let menu = crate::frosted::Surface::Menu.apply(s, menu);
    motion::pop(menu, s.wheel.reduced.get())
}

/// The open menu of a row or of Liked songs.
pub(super) fn popup(s: &State) -> Option<El> {
    let menu = s.home.shortcuts.sidebar_menu.as_ref()?;
    let menu = (!menu.of.page()).then(|| view(s, menu)).flatten()?;
    Some(shown(s, menu))
}

/// The ✕ of a row in Recent.
pub(super) fn close_button(s: &State, key: &str) -> El {
    over(
        Say::new(&format!("away-{key}"), &s.tr("Remove from Recent")),
        32.,
        Color::TRANSPARENT,
        s.look.ink2,
        Glyph::Close,
    )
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
    Save,
    /// Out of Recent, which is all it was in.
    Away,
    Rename,
    Delete,
    Remove,
}

fn view(s: &State, menu: &Menu) -> Option<El> {
    use Pick::*;
    let of = &menu.of;
    let entry = of.entry(s)?;
    let pin = pinned(s, entry.kind, &entry.id);
    let look = &s.look;
    let t = &s.theme;
    let (key, label, trigger) = match of {
        Of::Playlist(..) => (
            "playlist-menu",
            s.tr("Playlist menu"),
            PLAYLIST_TOOLS.to_owned(),
        ),
        Of::Album(_) => ("album-menu", s.tr("Album menu"), ALBUM_TOOLS.to_owned()),
        Of::Liked(_) => (
            "sidebar-menu",
            s.tr("Playlist menu"),
            "liked-songs".to_owned(),
        ),
        Of::Row(..) => {
            let label = match entry.kind {
                Kind::Album => s.tr("Album menu"),
                Kind::Artist => s.tr("Artist menu"),
                Kind::Playlist => s.tr("Playlist menu"),
            };
            (
                "sidebar-menu",
                label,
                sidebar::row_key(sidebar_list(s), &entry),
            )
        }
    };
    // Keep room for Copy even before the songs arrive. Album ratings can be
    // longer in translation, especially the two “Not for me” commands.
    let ratings = match of {
        Of::Album(source) => album_actions::ratings(s, source),
        _ => Vec::new(),
    };
    let copy = s.tr("Copy to a new playlist…");
    let wide = ratings
        .iter()
        .filter_map(El::label_ref)
        .chain([copy.as_str()])
        .map(|name| slots::wide(name, Type::Text.style(), 36.))
        .fold(256., f32::max)
        .min(320.);
    let panel = menu::menu(look, key, &label, &trigger, wide)
        .modal(true, dismiss)
        .modal_wheel_outside(true);
    let panel = match of {
        Of::Row(_, at) | Of::Liked(at) => {
            panel.anchored_rect_fit([at.x, at.y, 0., 0.], Side::Right, Align::Start, 0.)
        }
        // Beside the button the menu has the height of the window. Over or under it a
        // usual window would cut it.
        _ => panel.anchored_fit(&trigger, Side::Right, Align::Start, 4.),
    };
    if let Of::Playlist(source, true) = of
        && let Some((head, groups)) = playlists::picked_menu(s, source)
    {
        return Some(menu::scrolling(menu::grouped(look, panel, head, groups)));
    }

    let picture = if matches!(of, Of::Liked(_)) {
        row()
            .size(40., 40.)
            .center()
            .radius(4.)
            .fill(t.hover)
            .child(Icon::Like.element(20., t.dim))
    } else {
        let corner = if entry.kind == Kind::Artist { 20. } else { 4. };
        entry_art(s, &entry, 40., corner)
    };
    let by = if entry.subtitle.is_empty() {
        &entry.by
    } else {
        &entry.subtitle
    };
    let nameless = entry.title.is_empty();
    let head = if nameless {
        menu::about(s, picture, &label, "")
    } else {
        menu::about(s, picture, &entry.title, by)
    };

    let action = |pick, key: &str, name: &str, icon: Icon| {
        let key = match of {
            Of::Playlist(..) => format!("playlist-{key}"),
            Of::Album(_) => format!("album-{key}"),
            _ => format!("sidebar-{key}"),
        };
        let (source, of) = (s.source(), of.clone());
        let face = || icon.element(20., look.ink2);
        let row = menu::Row {
            face: Some(&face),
            ..menu::Row::default()
        };
        menu::item(look, Say::new(&key, name), row).on_press(move |s: &mut State, tx: &mut Tx| {
            let menu = s.home.shortcuts.sidebar_menu.as_ref();
            if same_source(s, &source)
                && !crate::account::pending(s)
                && menu.is_some_and(|menu| menu.of.same(&of))
                && let Some(entry) = of.entry(s)
            {
                let keys = menu.is_some_and(|menu| menu.keys);
                dismiss(s);
                act(s, tx, &of, entry, pick, keys);
            }
        })
    };
    let stopped = |row: El, why: String| {
        row.aria_disabled(true)
            .opacity(0.5)
            .help(why.as_str())
            .description(why)
    };
    let tr = |name: &'static str| s.tr(name);

    let playlist = entry.kind == Kind::Playlist;
    let podcast = playlist && podcast_playlist(&entry.id);
    let player = !s.following();
    // The songs of a page are there, or not one of them. The rest goes by the id.
    let list = match of {
        Of::Playlist(source, true) => playlists::active(s, source),
        _ => None,
    };
    let songs = list.is_none_or(|p| !p.tracks.is_empty());
    let shows =
        list.is_none_or(|p| browse::playlist_order(s).map_or(p.tracks.len(), <[usize]>::len) > 0);
    // They stand beside the ⋯ once the page has its songs.
    let beside = if list.is_some() {
        browse::starts(s)
    } else {
        [false; 2]
    };

    let mut start = ratings;
    let mut queue = Vec::new();
    let mut place = Vec::new();
    if !matches!(of, Of::Album(_)) && player && !nameless {
        if songs && !beside[0] {
            start.push(action(Play, "play", &tr("Play"), Icon::Play));
        }
        if songs && !beside[1] {
            start.push(action(Shuffle, "shuffle", &tr("Shuffle"), Icon::Shuffle));
        }
        if playlist && songs && !podcast && !matches!(of, Of::Liked(_)) {
            start.push(action(Radio, "radio", &tr("Start radio"), Icon::Radio));
        }
        if playlist && shows {
            queue.push(action(Next, "next", &tr("Play next"), Icon::Next));
            queue.push(action(Enqueue, "queue", &tr("Add to queue"), Icon::Queue));
        }
    }
    if !playlist && !of.page() {
        let go = if entry.kind == Kind::Album {
            tr("Go to album")
        } else {
            tr("Go to artist")
        };
        start.push(action(Open, "open", &go, Icon::Open));
    }
    if matches!(of, Of::Liked(_) | Of::Album(_)) || playlist && !account_playlist(&entry.id) {
        place.push(action(Copy, "link", &tr("Copy link"), Icon::Open));
    }
    if !matches!(of, Of::Liked(_)) && !podcast && !nameless && shows {
        place.push(action(Add, "add", &tr("Add to playlist"), Icon::Plus));
    }
    if (player || of.page()) && playlist && !podcast && !nameless && songs {
        let name = tr("Copy to a new playlist…");
        place.push(action(CopyAll, "copy", &name, Icon::Copy));
    }
    if !matches!(of, Of::Liked(_)) && !nameless {
        let ids = std::slice::from_ref(&entry.id);
        if playlist
            && folders::offered(s, &entry.id)
            && (!of.page() || s.home.folder_choices().any(|(id, _)| id == entry.id))
        {
            let name = folders::move_label(s, Surface::Sidebar, ids);
            place.push(action(Folder, "folder", &name, Icon::Folder));
        }
        if s.signed_in {
            let row = if pin == Some(true) {
                action(Unpin, "unpin", &tr("Unpin"), Icon::Pin)
            } else {
                action(Pin, "pin", &tr("Pin"), Icon::Pin)
            };
            place.push(if pin.is_some() {
                row
            } else {
                stopped(row, tr("Waiting for your library to refresh."))
            });
        }
    }

    let now = of.ends(s, &entry);
    let guess = of.guess(s, &entry);
    // Where Remove was drawn from the disk, Save doesn't take its place.
    if let Some(now) = now.filter(|now| *now != Has::No || guess.is_none()) {
        let _ = menu.ends.set(now);
    }
    let ends = menu.ends.get().copied().or(guess);
    let edit = |pick, key, name: String, icon| {
        let row = action(pick, key, &name, icon);
        if now == ends {
            return match browse::library_busy(s).filter(|_| matches!(pick, Save | Remove)) {
                Some(why) => stopped(row, why),
                None => row,
            };
        }
        let why = if now.is_some() {
            tr("Reopen the menu to see the current options.")
        } else if playlists::editing(s, &entry.id) {
            browse::wait(s)
        } else if s.home.web_playlist(&entry.id) {
            browse::OwnerCheck::reason(s, menu.check.as_ref())
        } else {
            tr("Waiting for your library to refresh.")
        };
        stopped(row, why)
    };
    let mut last = Vec::new();
    if let Of::Row(place, _) = of
        && sidebar::removable(s, place)
    {
        last.push(action(Away, "away", &tr("Remove from Recent"), Icon::Close));
    }
    if ends == Some(Has::No) {
        let name = if entry.kind == Kind::Artist {
            tr("Subscribe")
        } else {
            tr("Save to library")
        };
        let at = if menu.known { 0 } else { last.len() };
        last.insert(at, edit(Save, "save", name, Icon::PlaylistAdd));
    }
    match ends {
        Some(Has::Own) => {
            last.push(edit(Rename, "rename", tr("Edit playlist…"), Icon::Rename));
            last.push(edit(Delete, "delete", tr("Delete…"), Icon::Delete));
        }
        Some(Has::Saved) => {
            let name = tr("Remove from library");
            last.push(edit(Remove, "remove", name, Icon::Remove));
        }
        _ => {}
    }
    let groups = [start, queue, place, last];
    Some(menu::scrolling(menu::grouped(look, panel, head, groups)))
}

fn act(s: &mut State, tx: &mut Tx, of: &Of, entry: Entry, pick: Pick, keys: bool) {
    use Pick::*;
    let source = s.source();
    let place = if matches!(of, Of::Liked(_)) {
        Place::Playlist(PlaylistId("LM".into()))
    } else {
        entry.place()
    };
    // What a page shows is there already, and in the order that it shows.
    if let Of::Playlist(origin, true) = of {
        let bulk = match pick {
            Next => Some(playlists::Bulk::Next),
            Enqueue => Some(playlists::Bulk::Queue),
            Add => Some(playlists::Bulk::Add),
            _ => None,
        };
        if let Some(bulk) = bulk {
            return playlists::on_page(s, origin.clone(), bulk);
        }
        let list = playlists::active(s, origin).map(|p| p.summary.clone());
        if pick == CopyAll
            && let Some(list) = list
        {
            let back = (Some(PLAYLIST_TOOLS.to_owned()), false);
            return playlists::copy::ask(s, tx, origin.clone(), list, back);
        }
    }
    match pick {
        Play | Shuffle => play(s, place, pick == Shuffle),
        Open => browse::open_place(s, place),
        Folder => {
            let ids = Arc::from([entry.id.clone()]);
            let (key, at) = match of {
                Of::Row(_, at) => (sidebar::row_key(sidebar_list(s), &entry), Some(*at)),
                _ => (PLAYLIST_TOOLS.to_owned(), None),
            };
            folders::move_menu(s, Surface::Sidebar, ids, key, at);
        }
        Pin | Unpin if pinned(s, entry.kind, &entry.id) == Some(pick == Unpin) => {
            let command = if pick == Pin {
                Command::Pin
            } else {
                Command::Unpin
            };
            change(s, entry, command);
            if keys {
                sidebar::follow(s, tx, &place);
            }
        }
        CopyAll => {
            if let HomeItem::Playlist(list) = s.home.shortcuts.card_of(&entry) {
                playlists::copy::ask(s, tx, source, list, (None, false));
            }
        }
        Copy if entry.kind == Kind::Album => {
            menus::copy_link(s, tx, &Link::Album(AlbumId(entry.id)));
        }
        Radio | Next | Enqueue | Copy => playlist_action(s, tx, &entry, pick),
        Rename | Delete => playlists::sidebar_edit(s, &entry.id, pick == Delete),
        Save => {
            let item = s.home.shortcuts.card_of(&entry);
            browse::save(s, item, tx);
        }
        Away => recent::remove(s, &entry),
        Remove if s.home.web_playlist(&entry.id) => {
            let mut item = s.home.shortcuts.card_of(&entry);
            if let HomeItem::Playlist(list) = &mut item {
                list.web_only = true;
            }
            browse::remove(s, vec![item], tx);
        }
        Remove => {
            if let HomeItem::Playlist(list) = s.home.shortcuts.card_of(&entry) {
                playlists::sidebar_remove(s, list);
            }
        }
        Add => {
            if let Of::Album(origin) = of {
                album_actions::add(s, origin);
            } else {
                let card = s.home.shortcuts.card_of(&entry);
                menus::many(s, source, vec![card], menus::Many::Add);
            }
        }
        Pin | Unpin => {}
    }
}

pub(super) fn playlist_action(s: &mut State, tx: &mut Tx, entry: &Entry, pick: Pick) {
    let Place::Playlist(id) = entry.place() else {
        return;
    };
    let source = s.source();
    let liked = id.0 == "LM";
    if !same_source(s, &source) || crate::account::pending(s) {
        return;
    }
    // A link needs only the id, also before the page has said its name.
    if pick == Pick::Copy {
        if liked || !id.0.is_empty() && !account_playlist(&id.0) {
            menus::copy_link(s, tx, &Link::Playlist(id));
        }
        return;
    }
    if !(liked || entry.valid()) {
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
                if !same_source(s, &source)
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
mod tests;
