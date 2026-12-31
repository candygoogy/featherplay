//! Sidebar rows and Library tiles edit the same account, by ID.
use super::*;

#[cfg(all(test, feature = "probe"))]
mod tests;
use crate::ui::{
    motion,
    parts::{Glyph, Say, choice, felt, menu, target},
};
use rune::{Align, El, Key, KeyEvent, Mods, PointerPress, Side, TextEdit, Tx, row};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Sidebar,
    Library,
}

impl Place {
    pub(crate) fn key(self, id: &FolderId) -> String {
        let prefix = match self {
            Self::Sidebar => "sidebar",
            Self::Library => "library",
        };
        format!("{prefix}-folder-{}", id.0)
    }
}

#[derive(Clone)]
enum Panel {
    New,
    Options(FolderId),
    Add(FolderId),
    Move(Arc<[String]>),
}

struct Popup {
    place: Place,
    key: String,
    at: Option<PointerPress>,
    panel: Panel,
}

struct Editing {
    place: Place,
    id: Option<FolderId>,
    playlist: Option<Arc<[String]>>,
    return_to: Option<String>,
}

#[derive(Default)]
pub(super) struct Interface {
    popup: Option<Popup>,
    editing: Option<Editing>,
    name: TextEdit,
    moving: Option<String>,
}

pub(crate) fn ready(s: &State) -> bool {
    status(s) == Status::Ready && !crate::account::pending(s)
}

pub(crate) fn offered(s: &State, playlist: &str) -> bool {
    ready(s) && store::accepts_playlist(playlist)
}

fn problem(s: &mut State, error: Error) {
    let name = match error {
        Error::EmptyName => s.tr("Enter a folder name."),
        Error::InvalidName => tr!("At most {} characters", store::MAX_NAME_CHARS),
        Error::TooLarge => s.tr("There isn’t room for more playlist folders."),
        Error::SignedOut | Error::NotReady | Error::NotFound => return,
        _ => s.tr("Couldn't save playlist folders."),
    };
    s.notice(name);
}

pub(crate) fn apply<T>(s: &mut State, edit: impl FnOnce(&mut State) -> Result<T, Error>) {
    if let Err(error) = edit(s) {
        problem(s, error);
    }
}

pub(crate) fn editing(s: &State, place: Place, id: Option<&FolderId>) -> bool {
    s.folders
        .ui
        .editing
        .as_ref()
        .is_some_and(|e| e.place == place && e.id.as_ref() == id)
}

pub(super) fn draft(s: &State, place: Place) -> bool {
    editing(s, place, None)
}

pub(crate) fn dismiss(s: &mut State) {
    s.folders.ui.popup = None;
    if s.folders.ui.editing.take().is_some() {
        s.folders.ui.name.clear();
        changed_views(s, None);
    }
}

pub(crate) fn begin(
    s: &mut State,
    tx: &mut Tx,
    place: Place,
    id: Option<FolderId>,
    playlist: Option<Arc<[String]>>,
) {
    if !ready(s) {
        return;
    }
    // Only Playlists has a draft slot. Keep other tabs and mixed selections intact.
    let place = if id.is_none() && !s.browse.on_playlists()
        || playlist
            .as_ref()
            .is_some_and(|ids| s.browse.picked_count() > ids.len())
    {
        Place::Sidebar
    } else {
        place
    };
    let text = match &id {
        Some(id) => {
            let Some(folder) = get(s, id) else { return };
            TextEdit::new(&folder.name)
        }
        None => TextEdit::default(),
    };
    let return_to = s.folders.ui.popup.as_ref().map(|p| p.key.clone());
    dismiss(s);
    s.wheel.stop();
    match place {
        Place::Sidebar => crate::home::Home::show_folder_list(s),
        Place::Library => crate::browse::prepare_folder(s, tx, id.as_ref()),
    }
    s.folders.ui.name = text;
    s.folders.ui.editing = Some(Editing {
        place,
        id: id.clone(),
        playlist,
        return_to,
    });
    changed_views(s, None);
    if place == Place::Sidebar {
        let key = id
            .as_ref()
            .map_or_else(|| "sidebar-folder-draft".into(), |id| place.key(id));
        tx.scroll_into_view(key);
    }
    tx.focus_when_shown("folder-name", true);
}

fn finish(s: &mut State, tx: &mut Tx, save: bool) {
    let Some(edit) = s.folders.ui.editing.take() else {
        return;
    };
    let place = edit.place;
    let key = if save {
        let name = s.folders.ui.name.text.trim().to_owned();
        let result = match &edit.id {
            Some(id) => rename(s, id, &name).map(|_| id.clone()),
            None => create_with(
                s,
                &name,
                edit.playlist.as_deref().unwrap_or_default(),
                Some(0),
            ),
        };
        match result {
            Ok(id) => {
                if place == Place::Library && edit.id.is_none() {
                    crate::browse::prepare_folder(s, tx, Some(&id));
                }
                Some(id)
            }
            Err(error) => {
                s.folders.ui.editing = Some(edit);
                problem(s, error);
                tx.focus("folder-name", true);
                return;
            }
        }
    } else {
        changed_views(s, None);
        edit.id
    };
    s.folders.ui.name.clear();
    let fallback = if place == Place::Sidebar {
        "sidebar-create"
    } else {
        "library-create"
    };
    tx.focus_when_shown(
        key.map(|id| place.key(&id))
            .or(edit.return_to)
            .unwrap_or_else(|| fallback.to_owned()),
        true,
    );
}

pub(crate) fn editor(s: &State, width: f32) -> El {
    let name = s.tr("Folder name");
    // A resize can fold the sidebar while the name is still being typed.
    // Keep the draft and reopen it in the drawer from the same row.
    if width < 64. {
        return target(&s.look, Say::new("folder-edit", &name), false)
            .size(width, 40.)
            .help(name)
            .child(Glyph::Folder.el(20., s.look.ink))
            .on_press(|s: &mut State, tx: &mut Tx| {
                crate::shell::open_sidebar(s);
                tx.focus_when_shown("folder-name", true);
            });
    }
    let typed = &s.folders.ui.name;
    let compact = width < 140.;
    let hint = if width < 164. {
        s.tr("Name")
    } else {
        name.clone()
    };
    let field = choice::field(&s.look, Say::new("folder-name", &name), typed, &hint, None)
        .grow(1.)
        .min_w(0.)
        .h(32.)
        .pl(6.)
        .pr(if compact { 6. } else { 60. })
        .autofocus()
        .focus_ring_always()
        .select_all_on_focus(true)
        .on_edit(|s: &mut State| &mut s.folders.ui.name)
        .on_submit(|s: &mut State, tx: &mut Tx| finish(s, tx, true));
    let button = |key, name: &str, glyph: Glyph, save| {
        let b = target(&s.look, Say::new(key, name), true)
            .size(28., 28.)
            .radius(14.)
            .child(glyph.el(17., s.look.ink))
            .help(name);
        let b = felt(b, 0.94)
            .hover_fill(s.look.hover)
            .on_press(move |s: &mut State, tx: &mut Tx| finish(s, tx, save));
        if save && typed.text.trim().is_empty() {
            b.disabled(true).opacity(0.42)
        } else {
            b
        }
    };
    let controls = row()
        .child(button("folder-save", &s.tr("Save"), Glyph::Check, true))
        .child(button(
            "folder-cancel",
            &s.tr("Cancel"),
            Glyph::Close,
            false,
        ));
    // Compact cards have a whole cover available above the name. Keep the
    // field usable even at the smallest grid size and the ring inside its row.
    let controls = if compact {
        controls
            .fill(s.look.float)
            .radius(15.)
            .absolute(width - 62., -width + 2.)
    } else {
        controls.absolute(width - 62., 6.)
    };
    row()
        .w(width)
        .h(40.)
        .px(4.)
        .center_y()
        .child(field)
        .child(controls)
        .on_key_preview(|s: &mut State, event: &KeyEvent, tx: &mut Tx| {
            if event.key != Key::Escape {
                return false;
            }
            finish(s, tx, false);
            true
        })
}

fn open(s: &mut State, place: Place, key: String, at: Option<PointerPress>, panel: Panel) {
    if ready(s) {
        s.wheel.stop();
        s.folders.ui.popup = Some(Popup {
            place,
            key,
            at,
            panel,
        });
    }
}

pub(crate) fn new_menu(s: &mut State) {
    open(s, Place::Sidebar, "sidebar-create".into(), None, Panel::New);
}

pub(crate) fn options(s: &mut State, place: Place, id: &FolderId, at: Option<PointerPress>) {
    let key = if place == Place::Library
        && s.browse.shelf.folder.as_ref() == Some(id)
        && !s.browse.finding_folders()
    {
        "folder-tools".into()
    } else {
        place.key(id)
    };
    open(s, place, key, at, Panel::Options(id.clone()));
}

pub(crate) fn add(s: &mut State, place: Place, id: &FolderId, key: &str) {
    open(s, place, key.into(), None, Panel::Add(id.clone()));
}

pub(crate) fn move_menu(
    s: &mut State,
    place: Place,
    ids: Arc<[String]>,
    key: String,
    at: Option<PointerPress>,
) {
    if !ids.is_empty() {
        open(s, place, key, at, Panel::Move(ids));
    }
}

pub(crate) fn move_label(s: &State, place: Place, ids: &[String]) -> String {
    let n = ids.len();
    let moving = ids.iter().any(|id| folder_of(s, id).is_some());
    let count = n > 1 || (place == Place::Library && s.browse.picked_count() > n);
    match (moving, count) {
        (true, false) => s.tr("Move to folder"),
        (false, false) => s.tr("Add to folder"),
        (true, _) => tr!("Move {} to folder", n),
        (false, _) => tr!("Add {} to folder", n),
    }
}

pub(crate) fn key(
    s: &mut State,
    place: Place,
    id: &FolderId,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if event.mods.is_empty() && event.key == Key::Function(2) {
        if !tx.key_repeat() {
            begin(s, tx, place, Some(id.clone()), None);
        }
        return true;
    }
    if menu::menu_key(event) {
        if !tx.key_repeat() {
            options(s, place, id, None);
        }
        return true;
    }
    arrow(s, place, &Subject::Folder(id.clone()), event, tx)
}

pub(crate) fn arrow(
    s: &mut State,
    place: Place,
    what: &Subject,
    event: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if event.mods != Mods::ALT {
        return false;
    }
    let down = match event.key {
        Key::Up | Key::Left => false,
        Key::Down | Key::Right => true,
        _ => return false,
    };
    let Some(key) = tx.focused().map(str::to_owned) else {
        return false;
    };
    if !tx.key_repeat() {
        s.folders.ui.moving = Some(key.clone());
    }
    if s.folders.ui.moving.as_ref() == Some(&key)
        && let Some(to) = neighbour(s, place, what, down)
    {
        reposition(s, what, &to, down);
        tx.scroll_into_view(key.clone());
        tx.focus_when_shown(key, true);
    }
    true
}

pub(crate) fn popup(s: &State, place: Place) -> Option<El> {
    let open = s.folders.ui.popup.as_ref();
    // The page has its own, as a narrow window shows no list beside it.
    let open = open.filter(|p| p.place == place && p.key != crate::home::PLAYLIST_TOOLS);
    draw(s, open?)
}

/// The one that a page's button asked for.
pub(crate) fn popup_at(s: &State, button: &str) -> Option<El> {
    let open = s.folders.ui.popup.as_ref();
    draw(s, open.filter(|p| p.key == button)?)
}

fn draw(s: &State, popup: &Popup) -> Option<El> {
    if !ready(s) {
        return None;
    }
    let place = popup.place;
    let (key, title) = match &popup.panel {
        Panel::New => ("folder-new-menu", s.tr("New")),
        Panel::Options(id) => ("folder-options", plain(&get(s, id)?.name).into_owned()),
        Panel::Add(_) => ("folder-add-menu", s.tr("Add playlists")),
        Panel::Move(ids) => ("folder-move-menu", move_label(s, place, ids)),
    };
    let mut panel = menu::menu(&s.look, key, &title, &popup.key, 264.)
        .modal(true, |s: &mut State| s.folders.ui.popup = None)
        .modal_wheel_outside(true);
    panel = match popup.at {
        Some(at) => panel.anchored_rect_fit([at.x, at.y, 0., 0.], Side::Right, Align::Start, 0.),
        None => panel.anchored_fit(&popup.key, Side::Bottom, Align::Start, 4.),
    };
    let item = |key: &str, name: &str, glyph| {
        menu::item(
            &s.look,
            Say::new(key, name),
            menu::Row {
                glyph: Some(glyph),
                ..Default::default()
            },
        )
    };
    let new = |playlist: Option<Arc<[String]>>| {
        item("folder-new", &s.tr("New folder"), Glyph::Plus)
            .on_press(move |s: &mut State, tx: &mut Tx| begin(s, tx, place, None, playlist.clone()))
    };
    let line = || menu::line(&s.look);
    match &popup.panel {
        Panel::New => {
            panel = panel
                .child(
                    item("folder-make-playlist", &s.tr("New playlist"), Glyph::Plus).on_press(
                        |s: &mut State, tx: &mut Tx| {
                            dismiss(s);
                            crate::playlists::create_from_menu(s, "sidebar-create", tx);
                        },
                    ),
                )
                .child(new(None));
        }
        Panel::Options(id) => {
            let [rename, add, remove] = std::array::from_fn(|_| id.clone());
            panel = panel.child(
                item("folder-rename", &s.tr("Rename folder"), Glyph::Pen).on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        begin(s, tx, place, Some(rename.clone()), None)
                    },
                ),
            );
            if choices(s, id).next().is_some() {
                panel = panel.child(
                    item("folder-add", &s.tr("Add playlists"), Glyph::Plus).on_press(
                        move |s: &mut State| {
                            if let Some(p) = &mut s.folders.ui.popup {
                                p.panel = Panel::Add(add.clone())
                            }
                        },
                    ),
                );
            }
            panel = order_items(s, panel, place, Subject::Folder(id.clone()));
            panel = panel.child(line()).child(
                item("folder-delete", &s.tr("Delete folder"), Glyph::Bin)
                    .description(s.tr("Your playlists stay in Library."))
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        if tx.press_clicks() == 0
                            && place == Place::Library
                            && s.browse.shelf.folder.as_ref() == Some(&remove)
                            && !s.browse.finding_folders()
                        {
                            // The open folder has no siblings until we return to Playlists.
                            crate::browse::prepare_folder(s, tx, Some(&remove));
                        }
                        let next = match place {
                            Place::Sidebar => s.home.after_folder(&remove),
                            Place::Library => s.browse.after_folder(&remove),
                        };
                        dismiss(s);
                        apply(s, |s| delete(s, &remove));
                        if tx.press_clicks() == 0 {
                            let key = next.unwrap_or_else(|| match place {
                                Place::Sidebar => "sidebar-new-folder".into(),
                                Place::Library => "library-create".into(),
                            });
                            tx.scroll_into_view(key.clone());
                            tx.focus_when_shown(key, true);
                        }
                    }),
            );
        }
        Panel::Move(ids) => {
            let from = folder_of(s, &ids[0])
                .filter(|first| ids.iter().all(|id| folder_of(s, id) == Some(*first)));
            let visible: std::collections::HashMap<_, _> = s.home.folder_choices().collect();
            let first = |f: &Folder| {
                let name = f.playlists.iter().find_map(|id| visible.get(id.as_str()));
                name.map(|name| plain(name).into_owned())
            };
            for (at, f) in list(s).iter().enumerate() {
                if Some(&f.id) == from {
                    continue;
                }
                let (folder, ids) = (f.id.clone(), ids.clone());
                let n = f
                    .playlists
                    .iter()
                    .filter(|id| visible.contains_key(id.as_str()))
                    .count();
                // Folders may share a name. A playlist in each tells them
                // apart, or else their place in the sidebar.
                let mut same = list(s)
                    .iter()
                    .filter(|g| g.id != f.id && plain(&g.name) == plain(&f.name))
                    .peekable();
                let told = same.peek().is_some().then(|| {
                    let own = first(f);
                    own.filter(|own| same.all(|g| first(g).as_ref() != Some(own)))
                        .unwrap_or_else(|| tr!("Folder {} in the sidebar", at + 1))
                });
                let mut count = trn!("{n} playlist" | "{n} playlists" % n);
                if let Some(told) = &told {
                    count = format!("{told} · {count}");
                }
                let row = menu::Row {
                    glyph: Some(Glyph::Folder),
                    end: &n.to_string(),
                    small: told.as_deref().unwrap_or_default(),
                    ..Default::default()
                };
                panel = panel.child(
                    menu::item(
                        &s.look,
                        Say::new(&format!("to-{}", folder.0), &plain(&f.name)),
                        row,
                    )
                    .description(count)
                    .on_press(move |s: &mut State| {
                        dismiss(s);
                        apply(s, |s| file(s, &ids, Some(&folder), None));
                    }),
                );
            }
            panel = panel.child(new(Some(ids.clone())));
            if ids.iter().any(|p| folder_of(s, p).is_some()) {
                let ids = ids.clone();
                if let [id] = ids.as_ref() {
                    panel = order_items(s, panel, place, Subject::Playlist(id.clone()));
                }
                panel = panel.child(line()).child(
                    item("folder-out", &s.tr("Take out of folder"), Glyph::Return).on_press(
                        move |s: &mut State| {
                            dismiss(s);
                            apply(s, |s| file(s, &ids, None, None));
                        },
                    ),
                );
            }
        }
        Panel::Add(folder) => {
            for (id, name) in choices(s, folder) {
                let (folder, id) = (folder.clone(), id.to_owned());
                panel = panel.child(
                    item(&format!("add-{id}"), &plain(name), Glyph::Note).on_press(
                        move |s: &mut State| {
                            dismiss(s);
                            apply(s, |s| put_playlist(s, &folder, &id, None));
                        },
                    ),
                );
            }
        }
    }
    let panel = crate::frosted::Surface::Menu.apply(s, menu::scrolling(panel));
    Some(motion::pop(panel, s.wheel.reduced.get()))
}

fn choices<'a>(s: &'a State, folder: &'a FolderId) -> impl Iterator<Item = (&'a str, &'a str)> {
    s.home
        .folder_choices()
        .filter(move |(id, _)| store::accepts_playlist(id) && folder_of(s, id) != Some(folder))
}

fn order_items(s: &State, mut panel: El, place: Place, what: Subject) -> El {
    for down in [false, true] {
        let Some(to) = neighbour(s, place, &what, down) else {
            continue;
        };
        let (key, name, glyph) = if down {
            ("folder-lower", s.tr("Move down"), Glyph::ArrowDown)
        } else {
            ("folder-higher", s.tr("Move up"), Glyph::ArrowUp)
        };
        let what = what.clone();
        let row = menu::Row {
            glyph: Some(glyph),
            ..Default::default()
        };
        panel = panel.child(menu::item(&s.look, Say::new(key, &name), row).on_press(
            move |s: &mut State| {
                dismiss(s);
                reposition(s, &what, &to, down);
            },
        ));
    }
    panel
}
