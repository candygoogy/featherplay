//! Resolve insertion positions against the saved IDs, including unseen slots.
use super::*;
use crate::carry::{self, Carry, Lifted};
use crate::ui::{
    parts::{Glyph, say},
    tokens::Type,
};
use featherplay_ytm::HomeItem;
use rune::{El, el, row};

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Subject {
    Folder(FolderId),
    Playlist(String),
    Outside,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum DropAt {
    Into(FolderId),
    BesideFolder(FolderId, bool),
    BesideMember(FolderId, String, bool),
    Outside,
}

fn manual(s: &State, place: Place) -> bool {
    place == Place::Sidebar || s.browse.manual_folders()
}

pub(super) fn neighbour(s: &State, place: Place, what: &Subject, down: bool) -> Option<Subject> {
    if !manual(s, place) {
        return None;
    }
    let delta = if down { 1 } else { -1 };
    match what {
        Subject::Folder(id) => {
            let i = list(s).iter().position(|f| f.id == *id)?;
            Some(Subject::Folder(
                list(s).get(i.checked_add_signed(delta)?)?.id.clone(),
            ))
        }
        Subject::Playlist(id) => {
            let folder = get(s, folder_of(s, id)?)?;
            let visible = |p: &String| match place {
                Place::Sidebar => s.home.folder_row(p),
                Place::Library => s.browse.folder_member(p),
            };
            if !visible(id) {
                return None;
            }
            let mut i = folder.playlists.iter().position(|p| p == id)?;
            loop {
                i = i.checked_add_signed(delta)?;
                let next = folder.playlists.get(i)?;
                if visible(next) {
                    return Some(Subject::Playlist(next.clone()));
                }
            }
        }
        Subject::Outside => None,
    }
}

pub(super) fn reposition(s: &mut State, what: &Subject, to: &Subject, after: bool) {
    match (what, to) {
        (Subject::Folder(from), Subject::Folder(id)) => {
            let at = |id: &FolderId| list(s).iter().position(|f| f.id == *id);
            if let (Some(a), Some(b)) = (at(from), at(id)) {
                let to = b + usize::from(after) - usize::from(a < b);
                apply(s, |s| reorder_folder(s, from, to));
            }
        }
        (Subject::Playlist(from), Subject::Playlist(id)) => {
            let Some(folder) = folder_of(s, id).cloned() else {
                return;
            };
            let Some(f) = get(s, &folder) else { return };
            let mut ids = f.playlists.iter().filter(|p| *p != from);
            if let Some(at) = ids.position(|p| p == id) {
                apply(s, |s| {
                    put_playlist(s, &folder, from, Some(at + usize::from(after)))
                });
            }
        }
        _ => {}
    }
}

pub(crate) fn eligible(item: &HomeItem) -> Option<&str> {
    let HomeItem::Playlist(p) = item else {
        return None;
    };
    store::accepts_playlist(&p.id.0).then(|| store::bare_playlist_id(&p.id.0))
}

pub(crate) fn show_outside(s: &State, held: &Carry) -> bool {
    held.items
        .iter()
        .filter_map(eligible)
        .any(|id| folder_of(s, id).is_some())
}

pub(crate) fn destination(
    s: &State,
    held: &Carry,
    place: Place,
    target: &Subject,
    after: bool,
) -> Option<DropAt> {
    if !ready(s) {
        return None;
    }
    if let Lifted::Folder(from) = &held.from {
        let Subject::Folder(to) = target else {
            return None;
        };
        return (from != to && get(s, from).is_some() && get(s, to).is_some() && manual(s, place))
            .then(|| DropAt::BesideFolder(to.clone(), after));
    }
    let mut ids = held.items.iter().filter_map(eligible).peekable();
    ids.peek()?;
    match target {
        Subject::Outside if show_outside(s, held) => Some(DropAt::Outside),
        Subject::Folder(to)
            if get(s, to).is_some() && ids.any(|id| folder_of(s, id) != Some(to)) =>
        {
            Some(DropAt::Into(to.clone()))
        }
        Subject::Playlist(to) if manual(s, place) && !ids.any(|id| id == to) => Some(
            DropAt::BesideMember(folder_of(s, to)?.clone(), to.clone(), after),
        ),
        _ => None,
    }
}

pub(crate) fn release(s: &mut State, held: &Carry, at: DropAt) {
    if !ready(s) || !crate::menus::current(s, &held.source) {
        return;
    }
    if let Lifted::Folder(id) = &held.from {
        if let DropAt::BesideFolder(to, after) = at {
            reposition(s, &Subject::Folder(id.clone()), &Subject::Folder(to), after);
        }
        return;
    }
    let here = (held.from == Lifted::Shelf).then(|| s.browse.cards_here());
    let mut seen = std::collections::HashSet::new();
    let ids: Vec<_> = held
        .items
        .iter()
        .filter_map(eligible)
        .filter(|id| here.as_ref().is_none_or(|cards| cards.contains(id)) && seen.insert(*id))
        .map(str::to_owned)
        .collect();
    if ids.is_empty() {
        return;
    }
    match at {
        DropAt::Into(folder) => apply(s, |s| file(s, &ids, Some(&folder), None)),
        DropAt::Outside => apply(s, |s| file(s, &ids, None, None)),
        DropAt::BesideMember(folder, to, after) => {
            let Some(f) = get(s, &folder) else { return };
            let mut remaining = f.playlists.iter().filter(|id| !seen.contains(id.as_str()));
            if let Some(i) = remaining.position(|id| *id == to) {
                apply(s, |s| {
                    file(s, &ids, Some(&folder), Some(i + usize::from(after)))
                });
            }
        }
        DropAt::BesideFolder(..) => {}
    }
}

// Keep the 56-point playlist preview clear of the row under the pointer.
pub(crate) fn above_pointer(item: El) -> El {
    item.drag_ghost_offset(12., -64.)
}

pub(crate) fn lift(base: El, key: &str, id: &FolderId) -> El {
    let folder = id.clone();
    let base = carry::lifts(
        base,
        key,
        move |s| {
            get(s, &folder)?;
            Some(Carry::new(
                Vec::new(),
                s.source(),
                Lifted::Folder(folder.clone()),
            ))
        },
        |_, _, _| (),
    );
    let id = id.clone();
    above_pointer(base).drag_preview(move |s: &State| {
        let Some(f) = get(s, &id) else { return el() };
        s.look
            .carried(row(), s.look.float)
            .h(40.)
            .px(12.)
            .max_w(240.)
            .radius(10.)
            .gap(8.)
            .center_y()
            .child(Glyph::Folder.el(20., s.look.ink2))
            .child(say(&plain(&f.name), Type::RowTitle, s.look.ink).shrink())
    })
}
