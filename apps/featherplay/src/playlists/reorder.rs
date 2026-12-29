//! A move names playlist entries. Keep the visible order optimistic, but
//! submit writes in sequence because each successor assumes the earlier moves.
use std::collections::VecDeque;

use featherplay_controller::playlist_edit::{Moved, move_rows};
use featherplay_ytm::{ApiError, EntryId, HomeItem};
use rune::{DragPayload, PointerPress, Tx};

use super::*;
use crate::browse::rows::ROW;
use crate::carry::{self, Carry, Lifted, Row};

#[derive(Default)]
pub(super) struct Reorder {
    writes: VecDeque<Write>,
    drag: Option<Row>,
    target: Option<usize>,
    /// The order put back by a failed write, until the window can move the focus.
    restored: Option<((u64, u64), Vec<usize>)>,
}

impl Reorder {
    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }
}

struct Write {
    serial: u64,
    visit: u64,
    source: Arc<Source>,
    playlist: PlaylistId,
    title: String,
    moved: Moved,
}

fn editable(s: &State) -> Option<Arc<Source>> {
    let source = browse::playlist_source(s)?;
    (s.signed_in && browse::custom_order(s) && active(s, &source)?.editable).then_some(source)
}

pub(crate) fn move_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if e.mods != Mods::ALT || s.playlists.reorder.dragging() {
        return false;
    }
    let Some(source) = editable(s) else {
        return false;
    };
    let places = s.playlists.selection.visible(&source, None);
    by_key(s, source, &places, &e.key, Some(tx))
}

pub(super) fn by_key(
    s: &mut State,
    source: Arc<Source>,
    places: &[usize],
    key: &Key,
    tx: Option<&mut Tx>,
) -> bool {
    let (Some(&first), Some(&last)) = (places.first(), places.last()) else {
        return false;
    };
    let before = match key {
        Key::Up => Some(first.saturating_sub(1)),
        Key::Down => Some(last + 2),
        Key::Home => Some(0),
        Key::End => None,
        _ => return false,
    };
    if submit(s, source, places, before)
        && let Some(tx) = tx
    {
        let picked = &s.playlists.selection.indices;
        let edge = if matches!(key, Key::Up | Key::Home) {
            picked.first()
        } else {
            picked.last()
        }
        .copied();
        // The picked entries stay in their relative order, including repeats.
        let focus = row_control(tx).and_then(|(part, row)| {
            let n = places.binary_search(&row).ok()?;
            Some((part, *picked.iter().nth(n)?))
        });
        reveal(s, tx, focus, edge);
    }
    true
}

// The playlist is group zero. Its rows and their buttons are keyed by place.
fn row_control(tx: &Tx) -> Option<(&'static str, usize)> {
    let (part, row) = tx.focused()?.rsplit_once('-')?;
    let part = [
        "playlist-pick",
        "browse-track-0",
        "browse-add-0",
        "browse-like-0",
        "browse-menu-0",
    ]
    .into_iter()
    .find(|&name| name == part)?;
    Some((part, row.parse().ok()?))
}

fn reveal(s: &mut State, tx: &mut Tx, focus: Option<(&str, usize)>, edge: Option<usize>) {
    if let Some(i) = focus.map(|(_, i)| i).or(edge) {
        let (generation, _) = s.browse.prepare_version();
        s.wheel.stop();
        tx.scroll_into_view(format!("{generation}-0-{i}"));
    }
    if let Some((part, i)) = focus {
        tx.focus_when_shown(format!("{part}-{i}"), true);
    }
}

pub(crate) fn restored_focus(s: &mut State, tx: &mut Tx) {
    if let Some((version, order)) = s.playlists.reorder.restored.take()
        && version == s.browse.prepare_version()
        && let Some((part, old)) = row_control(tx)
        && let Some(to) = order.iter().position(|&was| was == old)
        && old != to
    {
        reveal(s, tx, Some((part, to)), None);
    }
}

// Use the controller's permutation in both directions. A rollback must
// follow the current selection even if the user picked again in the meantime.
fn apply<T>(
    s: &mut State,
    edit: impl FnOnce(&mut Vec<usize>, &mut Vec<Option<EntryId>>) -> Option<T>,
) -> Option<T> {
    let selection = &mut s.playlists.selection;
    let result = s.browse.edit_order(|p| {
        let mut order: Vec<_> = (0..p.tracks.len()).collect();
        if !p.added.is_empty() && p.added.len() != order.len() {
            return None;
        }
        let result = edit(&mut order, &mut p.entries)?;
        selection.indices = order
            .iter()
            .enumerate()
            .filter_map(|(i, was)| selection.indices.contains(was).then_some(i))
            .collect();
        // Walk each cycle once, as in Queue::reorder. Swapping the tracks
        // avoids cloning all their strings and artwork.
        for start in 0..order.len() {
            let mut to = start;
            loop {
                let from = std::mem::replace(&mut order[to], to);
                if from == start {
                    break;
                }
                p.tracks.swap(to, from);
                if !p.added.is_empty() {
                    p.added.swap(to, from);
                }
                to = from;
            }
        }
        Some(result)
    })?;
    let (_, revision) = s.browse.prepare_version();
    selection.anchor = selection.indices.first().map(|&i| (revision, i));
    Some(result)
}

fn submit(s: &mut State, source: Arc<Source>, places: &[usize], before: Option<usize>) -> bool {
    let Some(p) = active(s, &source).filter(|p| p.editable && browse::custom_order(s)) else {
        return false;
    };
    let playlist = p.summary.id.clone();
    let title = p.summary.title.clone();
    if !writable(s, &source) {
        return false;
    }
    let Some(moved) = apply(s, |order, entries| {
        move_rows(order, entries, places, before)
    }) else {
        return false;
    };
    s.playlists.revision = s.playlists.revision.wrapping_add(1);
    let writes = &mut s.playlists.reorder.writes;
    writes.push_back(Write {
        serial: s.playlists.revision,
        visit: s.browse.visit,
        source,
        playlist,
        title,
        moved,
    });
    if writes.len() == 1 {
        next(s);
    }
    true
}

fn next(s: &State) {
    let Some(write) = s.playlists.reorder.writes.front() else {
        return;
    };
    let id = write.playlist.clone();
    let moves = write.moved.moves.clone();
    let serial = write.serial;
    menus::request(
        s,
        write.source.clone(),
        move |src| async move { src.move_in_playlist(&id, &moves).await },
        move |s, result| finished(s, serial, result),
    );
}

pub(super) fn finished(s: &mut State, serial: u64, result: Result<(), ApiError>) {
    let writes = &mut s.playlists.reorder.writes;
    if writes.front().is_none_or(|w| w.serial != serial) {
        return;
    }
    let write = writes.pop_front().unwrap();
    s.browse.forget_playlist(&write.playlist);
    if let Err(e) = result {
        // A removal changes the row handles, but moves made afterwards
        // still depend on the order the service refused on this visit.
        let mut undo = vec![write.moved];
        while writes.front().is_some_and(|w| w.visit == write.visit) {
            undo.push(writes.pop_front().unwrap().moved);
        }
        if s.browse.visit == write.visit && browse::Visit::shows_playlist(s, &write.playlist) {
            // Only reverse permutations over the exact same rows. A new
            // read filters pending removals by entry, including repeats.
            let back = if loaded(s, &write.source).is_some() {
                apply(s, |order, entries| {
                    undo.iter()
                        .rev()
                        .all(|m| m.put_back(order, entries))
                        .then(|| order.clone())
                })
            } else {
                None
            };
            match back {
                Some(order) if browse::custom_order(s) => {
                    s.playlists.reorder.restored = Some((s.browse.prepare_version(), order));
                }
                Some(_) => retain_visible(s),
                None => browse::refresh(s),
            }
        }
        s.tell(edit_failure(
            s,
            &write.title,
            tr!("Couldn't reorder the playlist."),
            &e,
        ));
    }
    next(s);
}

/// What a drag of this row takes: the picked songs if it is one of them, or its
/// own. In a list whose order is the person's to change, their places go along.
pub(crate) fn lifted(s: &State, index: usize) -> Option<Carry> {
    let source = browse::playlist_source(s)?;
    let p = selectable(s, &source)?;
    let places = if selected(s, index) {
        let order = browse::playlist_order(s);
        s.playlists.selection.visible(&source, order)
    } else {
        vec![index]
    };
    let songs = places.iter().filter_map(|&i| p.tracks.get(i).cloned());
    let from = Lifted::Playlist(p.summary.id.clone());
    let mut held = Carry::new(songs.map(HomeItem::Track).collect(), source, from);
    held.row = moves(s).then(|| Row {
        version: s.browse.prepare_version(),
        from: index,
        places,
    });
    Some(held)
}

/// Whether the songs of this list are dragged to another place in it.
pub(crate) fn moves(s: &State) -> bool {
    s.signed_in && browse::custom_order(s) && browse::playlist(s).is_some_and(|p| p.editable)
}

/// A row that others of its list are let go on, to stand beside it. `id` is
/// what it is lifted by.
pub(crate) fn movable(
    s: &State,
    mut tile: El,
    id: &str,
    (i, revision): (usize, u64),
    menu: impl Fn(&mut State, PointerPress, &mut Tx) + 'static,
) -> El {
    let version = s.browse.prepare_version();
    let reorder = &s.playlists.reorder;
    if reorder.target == Some(i)
        && let Some(d) = reorder.drag.as_ref().filter(|d| d.version == version)
    {
        let y = if d.from < i { ROW - 1. } else { -1. };
        tile = tile.child(
            el().key("insertion-line")
                .absolute(0., y)
                .w_full()
                .h(2.)
                .fill(s.theme.accent),
        );
    }
    let tile = carry::shows(tile)
        .on_payload_drag_start(move |s: &mut State, held: &DragPayload, _| {
            let row = held
                .downcast_ref::<Carry>()
                .and_then(|held| held.row.as_ref());
            if let Some(row) = row
                && row.version == s.browse.prepare_version()
                && editable(s).is_some()
            {
                if !selected(s, i) {
                    pick(s, i, revision, Mods::NONE);
                }
                s.playlists.reorder.drag = Some(row.clone());
            }
        })
        .on_payload_drag_end(|s: &mut State, _, _| {
            s.playlists.reorder.drag = None;
            s.playlists.reorder.target = None;
        });
    carry::takes(
        tile,
        id,
        move |s, held| {
            held.row.as_ref().is_some_and(|d| {
                d.from != i
                    && d.version == version
                    && version == s.browse.prepare_version()
                    && Some(d) == s.playlists.reorder.drag.as_ref()
            })
        },
        move |s, held, at, tx| {
            let mine = held.row.as_ref().is_some_and(|d| d.from == i);
            let target = &mut s.playlists.reorder.target;
            if at.entered() && !mine {
                *target = Some(i);
            } else if at.left() && *target == Some(i) {
                *target = None;
            } else {
                carry::unchanged(at, tx);
            }
        },
        move |s, held, _| {
            if let Some(d) = held.row.as_ref().filter(|d| d.from != i)
                && d.version == version
                && version == s.browse.prepare_version()
                && let Some(source) = editable(s)
            {
                submit(s, source, &d.places, Some(i + usize::from(d.from < i)));
            }
        },
        menu,
    )
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_song_button_keeps_its_entry_when_a_move_is_refused() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("playlist", true).unwrap();
    let mut rt = browse::tests::still(s, (1100., 760.));
    rt.click("playlist-pick-1");
    rt.update(|_, tx| tx.focus("browse-menu-0-1", true));
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("browse-menu-0-1"));
    rt.update(|s, tx| {
        let event = KeyEvent {
            key: Key::Down,
            mods: Mods::ALT,
        };
        drop(s.capture_replies(|s| assert!(move_key(s, &event, tx))));
    });
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("browse-menu-0-2"));
    let serial = rt.state.playlists.revision;
    rt.state.post().send(move |s| {
        finished(s, serial, Err(ApiError::Network("offline".into())));
    });
    rt.frame(0.);
    assert!(selected(&rt.state, 1));
    assert_eq!(rt.presented_focus_key(), Some("browse-menu-0-1"));
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn failed_move_after_removal_reloads_without_the_removed_entry_or_dependent_moves() {
    let mut s = crate::probe::start("playlist", true).unwrap();
    let mut expected = browse::playlist(&s).unwrap().clone();
    let source = editable(&s).unwrap();
    assert!(submit(&mut s, source, &[0], None));
    let serial = s.playlists.revision;

    // Removing the second row in the new order takes the original third
    // entry. The controller hides that occurrence while Undo is available.
    let removed = expected.entries.remove(2).unwrap();
    expected.tracks.remove(2);
    s.playlists.revision += 1;
    let id = s.playlists.revision;
    s.browse.remove_picked(id, &[1]);
    s.transport
        .catalog
        .removing(id, &expected.summary.id, vec![removed]);
    let changed = editable(&s).unwrap();
    assert!(submit(&mut s, changed, &[0], None));

    // Deliver the failure before draining the fixture's acknowledgement.
    finished(&mut s, serial, Err(ApiError::Network("offline".into())));
    let notice = s
        .tr("{} Check the connection, then try again.")
        .replace("{}", &s.tr("Couldn't reorder the playlist."));
    assert_eq!(
        s.said(),
        Some(format!("{}. {notice}", expected.summary.title))
    );
    assert!(s.playlists.reorder.writes.is_empty());
    // The controller can acknowledge the removal before the first page.
    browse::drop_removed(&mut s, id);
    crate::probe::wait(&mut s, browse::perf_ready).unwrap();
    assert_eq!(browse::playlist(&s), Some(&expected));
}
