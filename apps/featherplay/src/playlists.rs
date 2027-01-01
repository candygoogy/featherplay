//! Selection is tied to a single loaded list. The service identifies individual
//! occurrences of a song by entry id, including when a playlist contains repeats.
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::sync::{Arc, Weak};

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{
    Action, PendingRemovalState, PlaylistAction, PlaylistEvent, QueueAction, UiEvent,
    default_queue_playlist_name,
};
use featherplay_controller::playlist_tools::clicked;
use featherplay_core::model::{PlaylistId, Track, TrackId, VideoType};
use featherplay_core::{tr, trn};
use featherplay_ytm::api::LibraryRead;
use featherplay_ytm::convert::{account_playlist, bare_playlist_id, podcast_playlist};
use featherplay_ytm::{Playlist, PlaylistPrivacy, PlaylistRemove, PlaylistSummary};
use rune::{Color, El, Key, KeyEvent, Mods, TextEdit, Tx, el, row};

use crate::messages::{self, Message};
use crate::ui::parts::{Say, menu};
use crate::ui::{Icon, button, icon_button};
use crate::{Page, State, browse, home, menus};

mod bar;
pub(crate) mod copy;
mod dialog;
mod editor;
pub(crate) mod marks;
pub(crate) use bar::{TOOLS, selection_bar};
mod reorder;
pub(crate) mod sheet;
#[cfg(test)]
mod tests;
pub(crate) use dialog::{
    create_from_row, panel, sidebar_edit, sidebar_remove, tick, toggle_library,
};
pub(crate) use marks::put;
pub(crate) use reorder::{lifted, movable, move_key, moves, restored_focus};

#[derive(Default)]
pub(crate) struct Playlists {
    selection: Selection,
    dialog: Option<Dialog>,
    draft: TextEdit,
    description: TextEdit,
    privacy: PlaylistPrivacy,
    revision: u64,
    created: VecDeque<PlaylistId>,
    edits: std::collections::HashMap<String, Edit>,
    saving: HashSet<PlaylistId>,
    pending: Option<PendingRemovalState>,
    /// What goes out of which playlist, for the message that tells of it.
    leaving: Option<Leaving>,
    /// The number of that message.
    told: u64,
    reorder: reorder::Reorder,
    sheet: sheet::Sheet,
    /// The number of the copy that is being made.
    copying: Option<u64>,
    #[cfg(feature = "probe")]
    pub(crate) pretend: Option<Arc<std::sync::Mutex<copy::Book>>>,
    marks: marks::Marks,
    /// What waits until a removal from this playlist is written.
    after: Vec<(String, After)>,
}

type After = Box<dyn FnOnce(&mut State)>;

enum Edit {
    /// A rename or deletion is pending, then leaves a notice.
    Pending,
    Told(u64),
}

struct Leaving {
    id: u64,
    from: String,
    songs: Vec<Track>,
}

#[derive(Default)]
struct Selection {
    visit: Weak<Source>,
    indices: BTreeSet<usize>,
    // Shift extends a range in the displayed order. A sort or filter ends it.
    anchor: Option<(u64, usize)>,
}

impl Selection {
    fn on(&self, source: &Arc<Source>) -> bool {
        self.visit.ptr_eq(&Arc::downgrade(source))
    }

    fn pick(
        &self,
        source: &Arc<Source>,
        order: Option<&[usize]>,
        count: usize,
        revision: u64,
        index: usize,
        mods: Mods,
    ) -> Self {
        let same = self.on(source);
        let anchor = self
            .anchor
            .and_then(|(rev, slot)| (same && rev == revision).then_some(slot));
        let slot = order.map_or(index, |rows| {
            rows.iter().position(|&i| i == index).unwrap_or(rows.len())
        });
        let shown = 0..order.map_or(count, <[usize]>::len);
        let toggle = mods.ctrl || mods.cmd;
        if !toggle && !mods.shift && shown.contains(&slot) {
            return Self {
                visit: Arc::downgrade(source),
                indices: BTreeSet::from([index]),
                anchor: Some((revision, slot)),
            };
        }
        let at = |i: usize| order.map_or(i, |rows| rows[i]);
        let before: Vec<_> = shown
            .map(|i| same && self.indices.contains(&at(i)))
            .collect();
        let (now, anchor) = clicked(&before, anchor, slot, toggle, mods.shift);
        Self {
            visit: Arc::downgrade(source),
            indices: now
                .into_iter()
                .enumerate()
                .filter_map(|(i, picked)| picked.then_some(at(i)))
                .collect(),
            anchor: anchor.map(|slot| (revision, slot)),
        }
    }

    fn visible(&self, source: &Arc<Source>, order: Option<&[usize]>) -> Vec<usize> {
        if !self.on(source) || self.indices.is_empty() {
            return Vec::new();
        }
        match order {
            Some(order) => order
                .iter()
                .copied()
                .filter(|i| self.indices.contains(i))
                .collect(),
            None => self.indices.iter().copied().collect(),
        }
    }
}

struct Dialog {
    source: Arc<Source>,
    mode: Mode,
    /// Only submission from the selection bar or its menu consumes the picks.
    picks: bool,
    refreshing: bool,
    opening_height: f32,
    footer: std::cell::Cell<bool>,
    library: Option<LibraryRead<Vec<PlaylistSummary>>>,
}

#[derive(Clone)]
struct EditTarget {
    id: PlaylistId,
    title: String,
}

pub(crate) fn current_playlist<'a>(s: &'a State, id: &str) -> Option<(&'a str, bool)> {
    if !s.signed_in || crate::account::pending(s) || s.browse.saves.gone(id) {
        return None;
    }
    s.home.sidebar_playlist(id)
}

pub(crate) fn owned<'a>(s: &'a State, id: &str) -> Option<&'a str> {
    let (name, mine) = current_playlist(s, id)?;
    mine.then_some(name)
}

enum Mode {
    Add(Vec<Track>),
    Create(Vec<Track>),
    Copy(Box<copy::Copy>),
    Import(crate::imports::Making),
    SaveQueue,
    Edit(Box<editor::Editor>),
    Delete(EditTarget),
}

pub(crate) fn dialog_open(s: &State) -> bool {
    s.playlists.dialog.is_some()
}

pub(crate) fn close(s: &mut State) -> bool {
    let lists = &mut s.playlists;
    if lists.dialog.take().is_none() {
        return false;
    }
    let draft = std::mem::take(&mut lists.draft);
    lists
        .sheet
        .leave(&draft.text, std::mem::take(&mut lists.privacy));
    lists.sheet.description = std::mem::take(&mut lists.description);
    true
}

fn show(s: &mut State, source: Arc<Source>, mode: Mode, draft: &str) {
    present(s, source, mode, draft, false);
}

fn present(s: &mut State, source: Arc<Source>, mode: Mode, draft: &str, picks: bool) {
    menus::close(s);
    if !menus::current(s, &source) {
        return;
    }
    let needs_library = matches!(mode, Mode::Add(_));
    let library = if let Mode::Add(songs) = &mode {
        marks::ask(s, &source, songs);
        s.home.destinations()
    } else {
        None
    };
    let lists = &mut s.playlists;
    lists.revision = lists.revision.wrapping_add(1);
    lists.sheet.prepare(&mode, draft);
    lists.draft = TextEdit::new(draft);
    lists.dialog = Some(Dialog {
        source: source.clone(),
        mode,
        picks,
        refreshing: false,
        opening_height: dialog::opening_height(library.as_ref()),
        footer: Default::default(),
        library,
    });
    if needs_library && s.signed_in && source.signed_in() {
        read_destinations(s);
    }
}

fn read_destinations(s: &mut State) {
    let revision = s.playlists.revision;
    let Some(dialog) = &mut s.playlists.dialog else {
        return;
    };
    if dialog.refreshing {
        return;
    }
    dialog.refreshing = true;
    let source = dialog.source.clone();
    let asked = std::time::Instant::now();
    menus::request(
        s,
        source,
        |src| async move { src.library_playlists().await },
        move |s, result| destinations_read(s, revision, asked, result),
    );
}

fn destinations_read(
    s: &mut State,
    revision: u64,
    asked: std::time::Instant,
    result: Result<LibraryRead<Vec<PlaylistSummary>>, featherplay_ytm::ApiError>,
) {
    let Some(dialog) = s
        .playlists
        .dialog
        .as_mut()
        .filter(|_| s.playlists.revision == revision)
    else {
        return;
    };
    dialog.refreshing = false;
    let mut page = result.unwrap_or_else(|error| LibraryRead {
        rows: Vec::new(),
        complete: false,
        error: Some(error),
    });
    // The picker reads the same unfiltered library as the sidebar.
    use featherplay_store::LibraryList;
    use featherplay_ytm::HomeItem;
    let mut items: Vec<_> = page.rows.into_iter().map(HomeItem::Playlist).collect();
    if page.complete || !items.is_empty() {
        s.browse
            .saves
            .mend_kind(LibraryList::Playlists, &mut items, asked, false);
        items.retain(|item| !s.browse.saved_shows.contains(browse::card_id(item)));
        s.home.playlist_cards(&items, page.complete, Some(asked));
    }
    // Keep every slot for this opening. A missing row stays disabled, and can
    // become available in the same position if a later read restores it.
    let mut rows = dialog
        .library
        .take()
        .map(|old| old.rows)
        .unwrap_or_default();
    let mut seen = HashSet::new();
    let slots: std::collections::HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, p)| (bare_playlist_id(&p.id.0).to_owned(), i))
        .collect();
    for item in items {
        let HomeItem::Playlist(p) = item else {
            continue;
        };
        let key = bare_playlist_id(&p.id.0);
        if !seen.insert(key.to_owned()) {
            continue;
        }
        if let Some(&slot) = slots.get(key) {
            rows[slot] = p;
        } else if destination(&p) {
            rows.push(p);
        }
    }
    page.rows = rows;
    dialog.library = Some(page);
}

fn destination(p: &PlaylistSummary) -> bool {
    p.owned && !account_playlist(&p.id.0) && !podcast_playlist(&p.id.0)
}

/// Whether playlists can be written there. If not, it is said why.
fn writable(s: &mut State, source: &Source) -> bool {
    menus::account(s, source, "Sign in to add songs to your playlists")
}

pub(crate) fn create(s: &mut State, tx: &mut Tx) {
    let source = s.source();
    s.playlists.sheet.grow_from(tx);
    if writable(s, &source) {
        show(s, source, Mode::Create(Vec::new()), "");
    }
}

/// The same, out of the menu beside the button with the key `back`.
pub(crate) fn create_from_menu(s: &mut State, back: &str, tx: &Tx) {
    let source = s.source();
    let sheet = &mut s.playlists.sheet;
    sheet.grow_from_menu(Some(back.to_owned()), false, tx);
    if writable(s, &source) {
        show(s, source, Mode::Create(Vec::new()), "");
    }
}

/// The songs of an import in a new one.
pub(crate) fn make_import(s: &mut State, of: crate::imports::Making, name: &str, tx: &Tx) {
    let source = s.source();
    s.playlists.sheet.grow_from(tx);
    if writable(s, &source) {
        show(s, source, Mode::Import(of), name);
    }
}

/// The open form is for this import, and for this one of its playlists.
pub(crate) fn asks_import(s: &State) -> Option<(u64, usize)> {
    match &s.playlists.dialog.as_ref()?.mode {
        Mode::Import(of) => Some(of.place()),
        _ => None,
    }
}

/// What the open form asks of an import.
pub(crate) fn making(s: &mut State) -> Option<&mut crate::imports::Making> {
    match &mut s.playlists.dialog.as_mut()?.mode {
        Mode::Import(of) => Some(of),
        _ => None,
    }
}

pub(crate) fn editing(s: &State, id: &str) -> bool {
    let id = bare_playlist_id(id);
    editor::asked(s).is_some_and(|e| e.busy() && bare_playlist_id(&e.target.id.0) == id)
        || matches!(s.playlists.edits.get(id), Some(Edit::Pending))
        || matches!(&s.playlists.dialog, Some(Dialog { mode: Mode::Delete(target), refreshing: true, .. })
            if bare_playlist_id(&target.id.0) == id)
}

/// A new one with these songs. It grows out of the button they were let go on.
pub(crate) fn create_with(s: &mut State, source: Arc<Source>, songs: Vec<Track>, button: &str) {
    if writable(s, &source) {
        s.playlists.sheet.grow_out_of(button);
        show(s, source, Mode::Create(songs), "");
    }
}

fn selection_name(songs: &[Track]) -> String {
    let count = trn!("{n} song" | "{n} songs" % songs.len());
    match songs.first() {
        Some(first) => format!(
            "{count} · {}",
            featherplay_core::text::plain(&first.display_title())
        ),
        None => count,
    }
}

pub(crate) fn add(s: &mut State, source: Arc<Source>, songs: Vec<Track>) {
    if !songs.is_empty() && writable(s, &source) {
        show(s, source, Mode::Add(songs), "");
    }
}

/// The entries that an answer has for the songs that were asked for, each entry
/// once. One that was asked for twice has two.
fn arrived(asked: &[TrackId], mut added: Vec<PlaylistRemove>) -> Vec<PlaylistRemove> {
    let mut seen = HashSet::new();
    added.retain(|entry| seen.insert(entry.entry.clone()));
    let mine = asked.iter().filter_map(|id| {
        let at = added.iter().position(|entry| entry.track == *id)?;
        Some(added.remove(at))
    });
    mine.collect()
}

#[test]
fn what_was_added_is_what_was_asked_for_and_each_entry_once() {
    // The number of an entry, and its song.
    let there = |answer: &str| {
        let answer = answer.split_whitespace().map(|entry| PlaylistRemove {
            entry: featherplay_ytm::EntryId(entry[..1].into()),
            track: TrackId(entry[1..].into()),
        });
        let asked = ["a", "b", "a"].map(|id| TrackId(id.into()));
        let added = arrived(&asked, answer.collect()).into_iter();
        let added = added.map(|x| format!("{}{}", x.entry.0, x.track.0));
        added.collect::<Vec<_>>().join(" ")
    };
    assert_eq!(there("1a 2a 3b"), "1a 3b 2a");
    assert_eq!(there("1a 2b 3b"), "1a 2b");
    assert_eq!(there("1a 1a 2b"), "1a 2b");
    assert_eq!(there("1a 2c"), "1a");
    assert_eq!(there(""), "");
}

/// An unreadable reply leaves the result of an edit open.
fn edit_failure(s: &State, name: &str, what: &str, e: &featherplay_ytm::ApiError) -> Message {
    if matches!(e, featherplay_ytm::ApiError::Parse(_)) && !e.refused() {
        let line =
            s.tr("Couldn't tell whether the playlist changed. Check it before trying again.");
        return Message::of(name, line).failed();
    }
    menus::failed(s, name, what, e)
}

fn take_out(
    s: &mut State,
    source: Arc<Source>,
    (id, name): (PlaylistId, String),
    added: Vec<PlaylistRemove>,
    mut songs: Vec<Track>,
) {
    let to = id.clone();
    songs.retain(|song| added.iter().any(|entry| entry.track == song.id));
    let work = move |src: Arc<Source>| async move { src.remove_from_playlist(&to, &added).await };
    menus::request(s, source, work, move |s, result| match result {
        Ok(()) => {
            refresh(s, &id);
            let gone = songs.iter().map(|song| song.id.clone());
            s.playlists.marks.went(&id, gone);
            let event = tr!("Removed from {}", name);
            let message = messages::of_songs(s, &songs, None, &event);
            s.tell(message.gone());
        }
        Err(e) => s.tell(edit_failure(
            s,
            &name,
            tr!("Couldn't remove the songs."),
            &e,
        )),
    });
}

pub(crate) fn save_queue(s: &mut State) {
    let source = s.source();
    if !writable(s, &source) {
        return;
    }
    let Some(p) = s.player.as_deref().filter(|p| p.queue_savable()) else {
        return;
    };
    let name = default_queue_playlist_name(&p.queue.playing_from);
    show(s, source, Mode::SaveQueue, &name);
}

/// For pictures: one of the questions about a playlist, over any page.
#[cfg(feature = "probe")]
pub(crate) fn preview(s: &mut State, what: &str, name: &str) -> Result<(), String> {
    let source = s.source();
    let Source::Fixtures(fixtures) = &*source else {
        return Err("No offline catalog".into());
    };
    let lists = fixtures.library_playlists().map_err(|e| e.to_string())?;
    let mut list = lists.into_iter().next().ok_or("No playlist")?;
    if what == "copy" {
        copy::preview(s, source.clone(), list, name);
        return Ok(());
    }
    if !name.is_empty() {
        list.title = name.into();
    }
    let songs = fixtures.radio().map_err(|e| e.to_string())?;
    let some = songs[..songs.len().min(5)].to_vec();
    let target = EditTarget {
        id: list.id,
        title: list.title,
    };
    match what {
        "delete" => show(s, source, Mode::Delete(target), ""),
        "rename" | "edit" => editor::preview(s, source, target, name),
        "add" => match name.parse() {
            // As if this many had come.
            Ok(n) => {
                if s.playlists.dialog.is_none() {
                    show(s, source.clone(), Mode::Add(some), "");
                }
                let lists = fixtures.library_playlists().map_err(|e| e.to_string())?;
                let distinct = lists.len();
                let rows: Vec<_> = lists
                    .into_iter()
                    .cycle()
                    .take(n)
                    .enumerate()
                    .map(|(i, mut row)| {
                        if i >= distinct {
                            row.id.0.push_str(&format!("-{i}"));
                        }
                        row.owned = true;
                        row
                    })
                    .collect();
                s.playlists.revision += 1;
                let page = LibraryRead::complete(rows);
                s.home.playlist_answers(page.rows.iter());
                if let Some(d) = &mut s.playlists.dialog {
                    d.library = Some(page);
                }
            }
            Err(_) => show(s, source, Mode::Add(some), ""),
        },
        "consent" => destinations_read(
            s,
            s.playlists.revision,
            std::time::Instant::now(),
            Err(featherplay_ytm::ApiError::ConsentRequired),
        ),
        // The answer for what is shown: every third has the songs, or some of them. The first
        // of those can have a long name.
        "marks" => {
            let Some(Dialog {
                library: Some(page),
                ..
            }) = &mut s.playlists.dialog
            else {
                return Err("No playlists shown".into());
            };
            if name == "long" {
                let row = page.rows.get_mut(1).ok_or("Too few playlists")?;
                row.title =
                    "Everything we played on the long drive to the coast last summer".into();
                s.home.playlist_answers(page.rows.iter());
                s.playlists.revision += 1;
            }
            let holds = if name == "some" {
                marks::Holds::Some
            } else {
                marks::Holds::All
            };
            let rows = page.rows.iter().map(|p| p.id.clone());
            let found = rows.enumerate().filter(|(i, _)| i % 3 == 1);
            let found: Vec<_> = found.map(|(_, id)| (id, holds)).collect();
            marks::preview(s, found);
        }
        "make" => {
            show(s, source, Mode::Create(some), "");
            s.playlists.sheet.art = songs
                .first()
                .and_then(crate::art::track_url)
                .map(|u| u.into_owned());
        }
        "queue" => save_queue(s),
        _ => return Err(format!("No {what} to ask")),
    }
    Ok(())
}

/// Made in this run, so the library that was read may not have it yet.
pub(crate) fn made(s: &State, id: &str) -> bool {
    let id = bare_playlist_id(id);
    !s.browse.saves.denied(id)
        && s.playlists
            .created
            .iter()
            .any(|list| bare_playlist_id(&list.0) == id)
}

fn same(a: &PlaylistId, b: &PlaylistId) -> bool {
    bare_playlist_id(&a.0) == bare_playlist_id(&b.0)
}

/// Let the next complete library decide. Only a confirmed delete is permanent.
pub(crate) fn forget_creation(s: &mut State, id: &PlaylistId) {
    s.playlists.created.retain(|other| !same(other, id));
    s.browse.saves.forget_creation(id);
    s.home.forget_playlist(id);
}

fn refresh(s: &mut State, id: &PlaylistId) {
    s.browse.forget_playlist(id);
    // An add can also overtake a new visit's first page.
    if s.library() == Page::Library || browse::Visit::shows_playlist(s, id) {
        browse::refresh_playlist(s);
    }
}

/// A create reply or a successful check of a linked playlist can be ahead
/// of Library. Restore a missing row without treating a resume as a creation.
pub(crate) fn confirmed(
    s: &mut State,
    id: &PlaylistId,
    title: &str,
    makes: bool,
    count: Option<usize>,
    songs: impl IntoIterator<Item = TrackId>,
) -> Option<PlaylistSummary> {
    let key = bare_playlist_id(&id.0);
    if key.trim().is_empty() || s.browse.saves.gone(key) {
        return None;
    }
    let title = owned(s, key)
        .or_else(|| s.browse.saves.local_title(key))
        .unwrap_or(title);
    let list = PlaylistSummary {
        owned: true,
        count: count.and_then(|n| u32::try_from(n).ok()),
        ..dialog::named(&id.0, title)
    };
    s.playlists.marks.came(id, songs);
    if makes {
        const RECENT: usize = 256;
        let recent = &mut s.playlists.created;
        recent.retain(|other| !same(other, id));
        recent.push_front(id.clone());
        if recent.len() > RECENT
            && let Some(old) = recent.pop_back()
        {
            s.browse.saves.forget_creation(&old);
        }
        crate::home::filled(s, id, &list.title);
    } else {
        s.browse.forget_playlist(id);
        if browse::Visit::shows_playlist(s, id) {
            browse::refresh_playlist(s);
        }
    }
    // Keep an open picker's existing rows under the same keys and pointer.
    let listed = s.home.sidebar_playlist(key);
    if let Some(Dialog {
        mode: Mode::Add(_),
        library,
        ..
    }) = &mut s.playlists.dialog
        && (makes || !matches!(listed, Some((_, false))))
    {
        let page = library.get_or_insert_with(|| LibraryRead::partial(Vec::new()));
        if !page.rows.iter().any(|row| same(&row.id, id)) {
            page.rows.push(list.clone());
        }
    }
    if makes || listed.is_none() {
        let item = featherplay_ytm::HomeItem::Playlist(list.clone());
        if makes {
            crate::home::opened(s, &item);
        }
        browse::changed(s, &item, None, true);
    }
    Some(list)
}

pub(crate) fn announce(s: &mut State, list: PlaylistSummary, message: Message, open_now: bool) {
    let origin = s.source();
    let open = move |s: &mut State| {
        if menus::current(s, &origin) && !crate::account::pending(s) {
            s.open_item(featherplay_ytm::HomeItem::Playlist(list.clone()));
        }
    };
    if open_now && !menus::visible(s) && !s.asking() && !crate::account::pending(s) {
        open(s);
        s.tell(message);
    } else {
        s.tell(message.open(s.tr("Open"), open));
    }
    if s.library() == Page::Library {
        browse::refresh(s);
    }
}

pub(crate) fn event(s: &mut State, ev: &UiEvent) {
    menus::event(s, ev);
    match ev {
        UiEvent::Account { .. }
        | UiEvent::Identity(_)
        | UiEvent::AskIdentity
        | UiEvent::Unreachable => {
            // Keep the run-wide id sequence. An old undo or read cannot
            // match the next identity's dialog even if both show the same id.
            dismiss_removal(s);
            if s.playlists.copying.is_some() {
                s.worked();
            }
            *s.playlists = Playlists {
                revision: s.playlists.revision.wrapping_add(1),
                marks: s.playlists.marks.cleared(),
                ..Default::default()
            };
        }
        UiEvent::Playlist(event) => match event {
            PlaylistEvent::PendingRemoval(pending) => {
                dismiss_removal(s);
                s.playlists.pending.clone_from(pending);
                if let Some(p) = pending {
                    s.browse.forget_playlist(&p.playlist);
                    let id = p.id;
                    let leaving = s.playlists.leaving.take().filter(|of| of.id == id);
                    let message = if let Some(of) = leaving {
                        messages::of_songs(s, &of.songs, None, &tr!("Removed from {}", of.from))
                    } else {
                        Message::line(trn!("Removed {n} song" | "Removed {n} songs" % p.count))
                    };
                    let undo = move |s: &mut State| undo_removal(s, id);
                    s.tell(message.gone().act(s.tr("Undo"), undo));
                    s.playlists.told = s.messages.last();
                    if browse::Visit::shows_playlist(s, &p.playlist) {
                        browse::drop_removed(s, p.id);
                    }
                }
            }
            PlaylistEvent::RemovalUndone { id, playlist, .. } => {
                s.playlists.marks.settled(*id);
                restore(s, *id, playlist);
                marks::after_removal(s, playlist);
            }
            PlaylistEvent::RemovalFinished {
                id,
                playlist,
                items,
                error,
            } => {
                let title = s.playlists.marks.settled(*id);
                if let Some(e) = error {
                    s.tell(edit_failure(
                        s,
                        &title,
                        tr!("Couldn't remove the songs."),
                        e,
                    ));
                    restore(s, *id, playlist);
                } else {
                    let gone = items.iter().map(|item| item.track.clone());
                    s.playlists.marks.went(playlist, gone);
                    s.browse.forget_playlist(playlist);
                    s.browse.forget_removal(*id);
                }
                marks::after_removal(s, playlist);
            }
            PlaylistEvent::QueueSaved {
                title,
                tracks,
                result,
            } => match result {
                Ok(id) => {
                    let Some(list) = confirmed(
                        s,
                        id,
                        title,
                        true,
                        Some(tracks.len()),
                        tracks.iter().cloned(),
                    ) else {
                        return;
                    };
                    let songs = s.player.as_ref().map(|p| p.upcoming.clone());
                    let message =
                        Message::of(list.title.as_str(), tr!("Saved as a playlist")).done();
                    let message = message.songs(s, songs.iter().flat_map(|songs| songs.iter()));
                    announce(s, list, message, false);
                }
                Err(e) => s.tell(menus::failed(s, title, tr!("Couldn't save the queue."), e)),
            },
        },
        _ => {}
    }
}

fn restore(s: &mut State, id: u64, playlist: &PlaylistId) {
    if !s.browse.restore_removal(id) {
        refresh(s, playlist);
    }
}

fn dismiss_removal(s: &mut State) {
    s.withdraw(s.playlists.told);
}

fn undo_removal(s: &mut State, id: u64) {
    if s.playlists.pending.as_ref().is_some_and(|p| p.id == id) {
        s.send(Action::Playlist(PlaylistAction::UndoRemoval(Some(id))));
    }
}

/// Whether any playlist is being saved or taken out.
pub(crate) fn saves(s: &State) -> bool {
    !s.playlists.saving.is_empty()
}

pub(crate) fn saving(s: &State) -> bool {
    let busy = |p: &Playlist| s.playlists.saving.iter().any(|id| same(id, &p.summary.id));
    browse::playlist(s).is_some_and(busy)
}

pub(crate) fn toolbar(s: &State, side: f32, ground: Color) -> El {
    let (Some(id), Some(source)) = (browse::playlist_id(s), browse::playlist_source(s)) else {
        return el();
    };
    let mut bar = row().key("playlist-toolbar").gap(6.).center_y();
    // The controller holds the removal longer than the message can be seen.
    if let Some(pending) = &s.playlists.pending
        && same(&pending.playlist, id)
        && !s.tells(s.playlists.told)
    {
        let id = pending.id;
        let undo = button(&s.theme, "playlist-undo", &s.tr("Undo"), true);
        bar = bar.child(undo.on_press(move |s: &mut State| undo_removal(s, id)));
    }
    let label = s.tr("Playlist menu");
    let tools = icon_button(&s.theme, home::PLAYLIST_TOOLS, &label, Icon::More, false)
        .size(side, side)
        .radius(side / 2.)
        .fill(ground);
    bar.child(home::page_tools(s, tools, source, false))
}

/// While songs are picked the menu of the page is about them alone.
pub(crate) fn picked_menu(s: &State, source: &Arc<Source>) -> Option<(El, Vec<Vec<El>>)> {
    let p = active(s, source)?;
    let order = browse::playlist_order(s);
    let selection = s.playlists.selection.visible(source, order);
    let (first, last) = (*selection.first()?, *selection.last()?);
    let n = selection.len();
    let row = |key: &str, name: &'static str, icon: Icon| {
        let face = || icon.element(20., s.look.ink2);
        let row = menu::Row {
            face: Some(&face),
            ..Default::default()
        };
        menu::item(&s.look, Say::new(key, &s.tr(name)), row)
    };
    let item = |key: &str, name, icon, action| {
        let source = source.clone();
        row(key, name, icon).on_press(move |s: &mut State| on_page(s, source.clone(), action))
    };
    let mut queue = Vec::new();
    if !s.following() {
        queue.push(item("playlist-next", "Play next", Icon::Next, Bulk::Next));
        queue.push(item(
            "playlist-queue",
            "Add to queue",
            Icon::Queue,
            Bulk::Queue,
        ));
    }
    let mut songs = vec![item(
        "playlist-add",
        "Add to playlist",
        Icon::Plus,
        Bulk::Add,
    )];
    let mut entries = selection.iter().map(|&i| p.entries.get(i));
    if s.signed_in && p.editable && entries.all(|entry| entry.is_some_and(Option::is_some)) {
        if browse::custom_order(s) {
            if first > 0 {
                songs.push(item(
                    "playlist-up",
                    /* tr */ "Move up",
                    Icon::Up,
                    Bulk::Up,
                ));
            }
            if last + 1 < p.tracks.len() {
                let name = /* tr */ "Move down";
                songs.push(item("playlist-down", name, Icon::Down, Bulk::Down));
            }
        }
        let name = /* tr */ "Remove from playlist";
        songs.push(item("playlist-remove", name, Icon::Remove, Bulk::Remove));
    }
    let clear = row("playlist-unpick", "Clear selection", Icon::Close);
    let clear = clear.on_press(|s: &mut State| {
        home::dismiss_menu(s);
        clear_selection(s);
    });
    let art = crate::art::track_url(&p.tracks[first]);
    let picture = s.image_in(art.as_deref(), 40., 4.);
    let name = trn!("{n} song" | "{n} songs" % n);
    let head = menu::about(s, picture, &name, &p.summary.title);
    Some((head, vec![queue, songs, vec![clear]]))
}

/// The list that `source` loaded, while the person can act on it.
pub(crate) fn active<'a>(s: &'a State, source: &Arc<Source>) -> Option<&'a Playlist> {
    loaded(s, source).filter(|_| s.library_live())
}

/// The same for the reply to an earlier edit, which may come under the song.
fn loaded<'a>(s: &'a State, source: &Arc<Source>) -> Option<&'a Playlist> {
    browse::playlist(s).filter(|_| same_read(s, source))
}

fn same_read(s: &State, source: &Arc<Source>) -> bool {
    browse::playlist_source(s).is_some_and(|read| Arc::ptr_eq(&read, source))
        && menus::current(s, source)
}

fn selectable<'a>(s: &'a State, source: &Arc<Source>) -> Option<&'a Playlist> {
    browse::playlist_rows(s).filter(|_| s.library_live() && same_read(s, source))
}

pub(crate) fn dragging(s: &State) -> bool {
    s.playlists.reorder.dragging()
}

pub(crate) fn has_picks(s: &State) -> bool {
    let selection = &s.playlists.selection;
    !selection.indices.is_empty()
        && browse::playlist_rows(s).is_some()
        && browse::playlist_source(s).is_some_and(|source| selection.on(&source))
}

pub(crate) fn selection_visible(s: &State) -> bool {
    has_picks(s) && s.library_live() && !dragging(s)
}

pub(crate) fn clear_selection(s: &mut State) {
    s.playlists.selection = Selection::default();
}

pub(crate) fn selected(s: &State, index: usize) -> bool {
    let selection = &s.playlists.selection;
    selection.indices.contains(&index)
        && browse::playlist_source(s).is_some_and(|source| selection.on(&source))
}

// A filtered-out pick must not reappear when Find is cleared.
pub(crate) fn retain_visible(s: &mut State) {
    if s.playlists.selection.indices.is_empty() || browse::playlist_rows(s).is_none() {
        return;
    }
    let Some(source) = browse::playlist_source(s) else {
        return;
    };
    if let Some(order) = browse::playlist_order(s) {
        let visible = s.playlists.selection.visible(&source, Some(order));
        s.playlists.selection.indices = visible.into_iter().collect();
    }
    s.playlists.selection.anchor = None;
}

pub(crate) fn selection_key(s: &mut State, event: &KeyEvent) -> bool {
    let clear = event.key == Key::Escape && event.mods.is_empty();
    let all = crate::shell::primary(event) && event.is_command('a');
    if !(clear || all) {
        return false;
    }
    let Some(source) = browse::playlist_source(s) else {
        return false;
    };
    let Some(p) = selectable(s, &source) else {
        return false;
    };
    if clear {
        let selection = &s.playlists.selection;
        let picked = selection.on(&source) && !selection.indices.is_empty();
        clear_selection(s);
        return picked;
    }
    let indices = match browse::playlist_order(s) {
        Some(shown) => shown.iter().copied().collect(),
        None => (0..p.tracks.len()).collect(),
    };
    s.playlists.selection = Selection {
        visit: Arc::downgrade(&source),
        indices,
        anchor: None,
    };
    true
}

pub(crate) fn pick(s: &mut State, index: usize, revision: u64, mods: Mods) {
    let Some(source) = browse::playlist_source(s) else {
        return;
    };
    let Some(p) = selectable(s, &source).filter(|p| index < p.tracks.len()) else {
        return;
    };
    s.playlists.selection = s.playlists.selection.pick(
        &source,
        browse::playlist_order(s),
        p.tracks.len(),
        revision,
        index,
        mods,
    );
}

#[derive(Clone, Copy)]
pub(crate) enum Bulk {
    Queue,
    Next,
    Add,
    Up,
    Down,
    Remove,
}

/// A menu can outlive a reorder or a refresh of the same playlist.
#[derive(PartialEq, Eq)]
pub(crate) struct Occurrence {
    playlist: PlaylistId,
    entry: featherplay_ytm::EntryId,
}

impl Occurrence {
    fn list(s: &State) -> Option<&Playlist> {
        let p = browse::playlist(s)?;
        (s.signed_in && s.library_live() && p.editable).then_some(p)
    }

    pub(crate) fn at(s: &State, index: usize) -> Option<Self> {
        let p = Self::list(s)?;
        Some(Self {
            playlist: p.summary.id.clone(),
            entry: p.entries.get(index)?.clone()?,
        })
    }

    pub(crate) fn position(&self, s: &State, song: &TrackId) -> Option<usize> {
        let p = Self::list(s)?;
        if !same(&p.summary.id, &self.playlist) {
            return None;
        }
        let index = p
            .entries
            .iter()
            .position(|id| id.as_ref() == Some(&self.entry))?;
        (p.tracks.get(index)?.id == *song).then_some(index)
    }

    pub(crate) fn remove(&self, s: &mut State, song: &TrackId) {
        if let Some(index) = self.position(s, song)
            && let Some(source) = browse::playlist_source(s)
        {
            remove(s, &source, &[index]);
        }
    }
}

fn removals(p: &Playlist, indices: &[usize]) -> Option<Vec<PlaylistRemove>> {
    if !p.editable || indices.is_empty() {
        return None;
    }
    indices
        .iter()
        .map(|&i| {
            Some(PlaylistRemove {
                entry: p.entries.get(i)?.clone()?,
                track: p.tracks.get(i)?.id.clone(),
            })
        })
        .collect()
}

/// What the menu of the page does with the picked songs, or with all that it shows.
pub(crate) fn on_page(s: &mut State, source: Arc<Source>, action: Bulk) {
    home::dismiss_menu(s);
    apply_bulk(s, source, action, true);
}

fn apply_bulk(s: &mut State, source: Arc<Source>, action: Bulk, allow_whole: bool) {
    let list = match action {
        Bulk::Queue | Bulk::Next | Bulk::Add => selectable(s, &source),
        Bulk::Up | Bulk::Down | Bulk::Remove => active(s, &source),
    };
    let Some(p) = list else { return };
    let picked = s
        .playlists
        .selection
        .visible(&source, browse::playlist_order(s));
    let selected = !picked.is_empty();
    if !selected && !allow_whole {
        return;
    }
    let places = if selected {
        picked
    } else {
        browse::playlist_order(s)
            .map_or_else(|| (0..p.tracks.len()).collect(), |order| order.to_vec())
    };
    if places.is_empty() {
        return;
    }
    match action {
        Bulk::Queue | Bulk::Next => {
            let tracks = places.iter().map(|&i| p.tracks[i].clone()).collect();
            let edit = if matches!(action, Bulk::Queue) {
                QueueAction::Enqueue(tracks)
            } else {
                QueueAction::PlayNextAll(tracks)
            };
            let name = (places.len() == p.tracks.len()).then(|| p.summary.title.clone());
            if !messages::queue(s, edit, name.as_deref(), &[], source) {
                return;
            }
        }
        Bulk::Add => {
            let songs = places.iter().map(|&i| p.tracks[i].clone()).collect();
            if writable(s, &source) {
                present(s, source, Mode::Add(songs), "", selected);
            }
            return;
        }
        Bulk::Remove => {
            if selected {
                remove(s, &source, &places);
            }
            return;
        }
        Bulk::Up | Bulk::Down => {
            if !p.editable || !selected || !browse::custom_order(s) {
                return;
            }
            let key = if matches!(action, Bulk::Up) {
                Key::Up
            } else {
                Key::Down
            };
            reorder::by_key(s, source, &places, &key, None);
            return;
        }
    }
    s.playlists.selection = Selection::default();
}

fn remove(s: &mut State, source: &Arc<Source>, places: &[usize]) {
    let Some(p) = active(s, source) else { return };
    let Some(items) = removals(p, places) else {
        s.notice(s.tr("Some of these songs can't be removed here. Nothing was removed."));
        return;
    };
    let id = p.summary.id.clone();
    let from = p.summary.title.clone();
    let songs = places.iter().map(|&i| p.tracks[i].clone()).collect();
    if !writable(s, source) {
        return;
    }
    let number = s.playlists.revision.wrapping_add(1);
    let gone = items.iter().map(|item| item.track.clone()).collect();
    let request = PlaylistAction::Remove {
        id: number,
        playlist: id.clone(),
        items,
    };
    if !s.send(Action::Playlist(request)) {
        return;
    }
    s.playlists.revision = number;
    s.playlists.leaving = Some(Leaving {
        id: number,
        from: from.clone(),
        songs,
    });
    s.playlists.marks.leaves(number, &id, from, gone);
    s.browse.remove_picked(number, places);
    clear_selection(s);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_failed_reorder_keeps_the_rows_and_non_adjacent_picks_for_retry() {
    let mut s = crate::probe::start("playlist", true).unwrap();
    let source = browse::playlist_source(&s).unwrap();
    let original = browse::playlist(&s).unwrap().clone();
    pick(&mut s, 0, 0, Mods::NONE);
    pick(&mut s, 2, 0, Mods::CTRL);
    on_page(&mut s, source.clone(), Bulk::Down);
    assert_eq!(s.playlists.selection.visible(&source, None), [2, 3]);
    let serial = s.playlists.revision;
    // A second move depends on the first. A refusal must undo both.
    on_page(&mut s, source.clone(), Bulk::Up);
    assert_eq!(s.playlists.selection.visible(&source, None), [1, 2]);
    // The fixture only acknowledges moves. Deliver a refusal before the
    // window drains that reply, as a live write could fail here. The song
    // has covered the list by then, and Back does not read it again.
    s.navigate(Page::NowPlaying);
    reorder::finished(
        &mut s,
        serial,
        Err(featherplay_ytm::ApiError::Network("offline".into())),
    );
    s.back();
    assert_eq!(s.page, Page::List);
    assert_eq!(browse::playlist(&s), Some(&original));
    assert_eq!(s.playlists.selection.visible(&source, None), [0, 2]);
    let expected = s
        .tr("{} Check the connection, then try again.")
        .replace("{}", &s.tr("Couldn't reorder the playlist."));
    assert_eq!(
        s.said(),
        Some(format!("{}. {expected}", original.summary.title))
    );
}
