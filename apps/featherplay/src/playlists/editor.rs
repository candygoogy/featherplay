//! The server's last complete answer stays separate from the draft. A check can
//! authorize only the save that requested it, in the same window and account.
use super::*;
use featherplay_ytm::{ApiError, PlaylistChange, PlaylistDetails};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Reading,
    Ready,
    Saving,
    CheckAgain,
    Compare,
    Blocked,
}

struct Sent {
    change: PlaylistChange,
    refused: bool,
    owner: Option<String>,
}

pub(super) struct Editor {
    pub target: EditTarget,
    saved: Option<PlaylistDetails>,
    sent: Option<Sent>,
    step: Step,
    note: Option<String>,
    proposed: bool,
    draft: Option<(TextEdit, TextEdit)>,
}

impl Editor {
    fn new(target: EditTarget, proposed: bool) -> Self {
        Self {
            target,
            saved: None,
            sent: None,
            step: Step::Reading,
            note: None,
            proposed,
            draft: None,
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.step, Step::Reading | Step::Saving)
    }

    pub fn saving(&self) -> bool {
        self.step == Step::Saving
    }

    pub fn locked(&self) -> bool {
        self.step != Step::Ready
    }

    fn changed(&self, lists: &Playlists) -> (bool, bool) {
        let Some(old) = &self.saved else {
            return (false, false);
        };
        let name = &lists.draft.text;
        (
            name != &old.summary.title && name.trim() != old.summary.title,
            lists.description.text != old.description,
        )
    }

    pub fn dirty(&self, lists: &Playlists) -> bool {
        self.draft.is_some()
            || self.proposed
            || self.saved.as_ref().is_some_and(|old| {
                lists.draft.text != old.summary.title || lists.description.text != old.description
            })
    }

    pub fn action(&self, s: &State) -> String {
        match self.step {
            Step::Reading => s.tr("Checking…"),
            Step::CheckAgain => s.tr("Check details"),
            Step::Compare => s.tr("Back to draft"),
            Step::Saving => s.tr("Saving…"),
            _ => s.tr("Save"),
        }
    }

    pub fn disabled(&self, s: &State) -> bool {
        match self.step {
            Step::CheckAgain | Step::Compare => false,
            Step::Ready => self.changed(&s.playlists) == (false, false),
            _ => true,
        }
    }

    pub fn status(&self, s: &State) -> Option<String> {
        if self.step == Step::Compare {
            return Some(s.tr("Changed elsewhere. These are the saved details."));
        }
        if self.busy() {
            return None;
        }
        if self.step == Step::Ready && s.playlists.draft.text.trim().is_empty() {
            return Some(s.tr("Enter a playlist name."));
        }
        if let Some(note) = &self.note {
            return Some(note.clone());
        }
        match self.changed(&s.playlists) {
            (true, true) => Some(s.tr("Name and description changed")),
            (true, false) => Some(s.tr("Name changed")),
            (false, true) => Some(s.tr("Description changed")),
            _ => None,
        }
    }
}

pub(super) fn asked(s: &State) -> Option<&Editor> {
    match &s.playlists.dialog.as_ref()?.mode {
        Mode::Edit(editor) => Some(editor),
        _ => None,
    }
}

fn set(s: &mut State, step: Step, note: Option<String>) {
    if let Some(Dialog {
        mode: Mode::Edit(editor),
        ..
    }) = &mut s.playlists.dialog
    {
        editor.step = step;
        editor.note = note;
    }
}

pub(super) fn open(s: &mut State, source: Arc<Source>, target: EditTarget, draft: Option<&str>) {
    if account_playlist(&target.id.0) || podcast_playlist(&target.id.0) {
        return;
    }
    let title = draft.unwrap_or(&target.title).to_owned();
    let editor = Editor::new(target, draft.is_some());
    show(s, source, Mode::Edit(Box::new(editor)), &title);
    read(s, false);
}

pub(super) fn submit(s: &mut State) {
    let Some(editor) = asked(s) else {
        return;
    };
    if editor.disabled(s) {
        return;
    }
    match editor.step {
        Step::Compare => {
            if let Some(Dialog {
                mode: Mode::Edit(editor),
                ..
            }) = &mut s.playlists.dialog
                && let Some((title, description)) = editor.draft.take()
            {
                s.playlists.draft = title;
                s.playlists.description = description;
            }
            set(s, Step::Ready, None);
            s.presses.opened();
        }
        Step::CheckAgain => read(s, false),
        Step::Ready => {
            let name = s.playlists.draft.text.trim();
            if !name.is_empty() && featherplay_controller::playlist_write::bad_name(name).is_none()
            {
                read(s, true);
            }
        }
        _ => {}
    }
}

fn current(s: &State, revision: u64, source: &Arc<Source>) -> bool {
    s.playlists.revision == revision
        && asked(s).is_some()
        && Arc::ptr_eq(source, &s.source())
        && s.signed_in
        && !crate::account::pending(s)
}

fn read(s: &mut State, save: bool) {
    let Some(Dialog {
        mode: Mode::Edit(editor),
        source,
        ..
    }) = &s.playlists.dialog
    else {
        return;
    };
    let id = editor.target.id.clone();
    let source = source.clone();
    let revision = s.playlists.revision;
    if !current(s, revision, &source) || !writable(s, &source) {
        return;
    }
    if save {
        let key = bare_playlist_id(&id.0);
        if let Some(Edit::Told(notice)) = s.playlists.edits.remove(key) {
            s.withdraw(notice);
        }
    }
    set(s, if save { Step::Saving } else { Step::Reading }, None);
    let service = copy::Service::new(s, &source);
    let work = move |_| async move { service.details(&id).await };
    menus::request(s, source.clone(), work, move |s, result| {
        if !current(s, revision, &source) {
            return;
        }
        let Some(now) = verified(s, result) else {
            return;
        };
        let editor = asked(s).unwrap();
        if editor.sent.is_some() {
            confirm(s, source, now);
            return;
        }
        let (name, description) = editor.changed(&s.playlists);
        let same_text = editor.saved.as_ref().is_some_and(|old| {
            old.summary.title == now.summary.title && old.description == now.description
        });
        if save && same_text {
            let change = PlaylistChange {
                title: name.then(|| s.playlists.draft.text.trim().to_owned()),
                description: description.then(|| s.playlists.description.text.clone()),
            };
            write(s, source, now.summary.id, change);
            return;
        }
        let compare = editor.saved.is_some() && !same_text && (name || description);
        let initial = editor.saved.is_none();
        let proposed = editor.proposed && initial;
        if !name && !proposed {
            let mut field = TextEdit::new(now.summary.title.as_str());
            // The field can already have received focus while the read was in flight.
            if initial {
                field.set_selection(0, now.summary.title.len());
            }
            s.playlists.draft = field;
        }
        if !description {
            s.playlists.description = TextEdit::new(now.description.as_str());
        }
        s.home.playlist_answers(std::iter::once(&now.summary));
        if compare
            && let Some(Dialog {
                mode: Mode::Edit(editor),
                ..
            }) = &mut s.playlists.dialog
        {
            editor.draft = Some((
                std::mem::replace(
                    &mut s.playlists.draft,
                    TextEdit::new(now.summary.title.as_str()),
                ),
                std::mem::replace(
                    &mut s.playlists.description,
                    TextEdit::new(now.description.as_str()),
                ),
            ));
        }
        remember(s, now);
        set(s, if compare { Step::Compare } else { Step::Ready }, None);
        s.presses.opened();
    });
}

fn remember(s: &mut State, now: PlaylistDetails) {
    if let Some(Dialog {
        mode: Mode::Edit(editor),
        ..
    }) = &mut s.playlists.dialog
    {
        editor.target.title.clone_from(&now.summary.title);
        editor.saved = Some(now);
        editor.proposed = false;
    }
}

fn verified(s: &mut State, result: Result<PlaylistDetails, ApiError>) -> Option<PlaylistDetails> {
    let editor = asked(s)?;
    let id = editor.target.id.clone();
    let missing = s.browse.saves.gone(&id.0)
        || (editor.saved.is_some()
            && editor.sent.is_none()
            && matches!(result, Err(ApiError::NotFound)));
    let line = if missing {
        forget_creation(s, &id);
        s.tr("This playlist isn't in your library any more")
    } else {
        match result {
            Ok(now) if !destination(&now.summary) || !same(&id, &now.summary.id) => {
                forget_creation(s, &id);
                s.tr("You don't own this playlist.")
            }
            Ok(now)
                if editor
                    .saved
                    .as_ref()
                    .is_some_and(|old| old.privacy != now.privacy) =>
            {
                s.tr("Playlist settings changed. Close and reopen to edit.")
            }
            Ok(now) => return Some(now),
            Err(error) => {
                let note = if editor.sent.is_some() {
                    s.tr("Couldn't confirm what was saved. Check details.")
                } else if matches!(error, ApiError::NotFound) {
                    s.tr("Can't read this playlist yet. Try again.")
                } else if matches!(error, ApiError::Network(_)) {
                    s.tr("Check your connection. Nothing was sent.")
                } else {
                    s.tr("Couldn't check the playlist. Nothing was sent.")
                };
                set(s, Step::CheckAgain, Some(note));
                return None;
            }
        }
    };
    set(s, Step::Blocked, Some(line));
    None
}

fn write(s: &mut State, source: Arc<Source>, id: PlaylistId, change: PlaylistChange) {
    let owner = crate::imports::rename_owner(s, &id);
    let revision = s.playlists.revision;
    let service = copy::Service::new(s, &source);
    let work = move |_| async move {
        // Even a refused or lost reply can have changed one field. Read, never replay.
        let result = service.update(&id, &change).await;
        let read = service.details(&id).await;
        Ok((result, read, owner.await, change))
    };
    menus::request(s, source.clone(), work, move |s, result| {
        if !current(s, revision, &source) {
            return;
        }
        let Ok((result, read, owner, change)) = result else {
            return;
        };
        if let Some(Dialog {
            mode: Mode::Edit(editor),
            ..
        }) = &mut s.playlists.dialog
        {
            editor.sent = Some(Sent {
                change,
                refused: result.is_err(),
                owner,
            });
        }
        if let Some(now) = verified(s, read) {
            confirm(s, source, now);
        }
    });
}

// A later Check details can confirm a write whose first readback failed.
fn confirm(s: &mut State, source: Arc<Source>, now: PlaylistDetails) {
    let Some(Dialog {
        mode: Mode::Edit(editor),
        ..
    }) = &mut s.playlists.dialog
    else {
        return;
    };
    let Some(Sent {
        change,
        refused,
        owner,
    }) = editor.sent.take()
    else {
        return;
    };
    let mut before = editor.saved.take().unwrap();
    let title = change
        .title
        .as_ref()
        .is_some_and(|t| t == &now.summary.title);
    let text = change
        .description
        .as_ref()
        .is_some_and(|d| d == &now.description);
    if title {
        dialog::renamed(
            s,
            &before.summary.id,
            &before.summary.title,
            &now.summary.title,
            owner.as_deref(),
        );
    }
    if title == change.title.is_some() && text == change.description.is_some() {
        close(s);
        dialog::saved(
            s,
            source,
            &before.summary,
            &now.summary.title,
            title && !text,
        );
        return;
    }
    // A concurrent edit of the other field must still be compared with the draft.
    let note = if title {
        before.summary.title = now.summary.title;
        s.tr("Name saved. Description not saved.")
    } else if text {
        before.description = now.description;
        s.tr("Description saved. Name not saved.")
    } else if refused {
        s.tr("Couldn't save changes. Check details.")
    } else {
        s.tr("Changes not confirmed. Check details.")
    };
    remember(s, before);
    set(s, Step::CheckAgain, Some(note));
}

#[cfg(all(test, feature = "probe"))]
pub(super) fn wait_editor(s: &mut State) {
    crate::probe::wait(s, |s| Ok(asked(s).is_some_and(|e| !e.busy()))).unwrap();
}

#[cfg(feature = "probe")]
pub(super) fn preview(s: &mut State, source: Arc<Source>, mut target: EditTarget, sample: &str) {
    if matches!(
        sample,
        "saving" | "error" | "long" | "ready" | "missing" | "uncertain"
    ) {
        target.title = "Quiet hours".into();
    }
    let title = target.title.clone();
    let mut editor = Editor::new(target, false);
    let summary = dialog::named(&editor.target.id.0, &title);
    editor.saved = Some(PlaylistDetails {
        summary,
        description: String::new(),
        privacy: None,
    });
    editor.step = match sample {
        "saving" => Step::Saving,
        "missing" => {
            editor.saved = None;
            editor.note = Some(s.tr("Can't read this playlist yet. Try again."));
            Step::CheckAgain
        }
        "uncertain" => {
            editor.note = Some(s.tr("Couldn't confirm what was saved. Check details."));
            Step::CheckAgain
        }
        "error" => {
            editor.note = Some(s.tr("Name saved. Description not saved."));
            Step::CheckAgain
        }
        _ => Step::Ready,
    };
    show(s, source, Mode::Edit(Box::new(editor)), &title);
    if sample == "missing" {
        return;
    }
    let text = "Piano and acoustic songs for the last train home.\nSunday edition.";
    s.playlists.description = TextEdit::new(text.repeat(if sample == "long" { 30 } else { 1 }));
}
