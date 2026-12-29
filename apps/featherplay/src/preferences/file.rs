//! A settings file travels through the desktop chooser and an off-thread
//! read. Only Apply reaches the controller, with the values already checked.
use featherplay_controller::task;
use featherplay_store::portable::{Edit, Error, File};
use rune::{FileDialogOptions, FileDialogResult, Tx};

use super::form::{Form, Row};
use super::table::Entry;
use super::{AccountAction, Action, Open, State, editor};
use crate::messages::{Message, Topic};
use crate::ui::parts::{Can, Say, setting};

const LOAD: &str = "pref-Settings file";
const SAVE: &str = "pref-Settings file-save";

#[derive(Default)]
pub(super) enum Transfer {
    #[default]
    Idle,
    Saving,
    Reading,
    Review(Box<Edit>, ResultLine, bool),
    Applying(Box<Edit>, ResultLine),
}

#[derive(Clone, Copy)]
pub(super) enum ResultLine {
    Loaded { unknown: bool, omitted: bool },
    Undo,
}

pub(super) fn row(f: &Form<'_>, _: &Entry) -> Row {
    let s = f.s;
    if Open::LoadSettings.shows(s) && matches!(s.preferences.file, Transfer::Review(..)) {
        let apply = setting::act(f.look, Say::new("pref-apply-file", &f.tr("Apply")), true);
        let apply = f.acts(apply, confirm);
        return Row::new([apply, f.cancel("pref-no", 0.)])
            .text(f.tr("Apply playback and display settings? Active services may refresh music, Discord status or lyrics."))
            .safe("pref-no")
            .turns();
    }
    let busy = match s.preferences.file {
        Transfer::Reading => Some(f.tr("Reading settings…")),
        Transfer::Saving | Transfer::Applying(..) => Some(f.tr("Saving settings…")),
        _ => None,
    };
    let button = |key, label: String, save| {
        let can = if busy.is_some() { Can::Busy } else { f.can() };
        let button = setting::act(f.look, Say::new(key, &label).can(can), false);
        f.acts(button, move |s, tx| choose(s, tx, save))
    };
    let mut row = Row::new([
        button(SAVE, f.tr("Save to file…"), true),
        button(LOAD, f.tr("Load from file…"), false),
    ])
    .turns();
    row.text = busy;
    row
}

fn choose(s: &mut State, tx: &mut Tx, save: bool) {
    if !matches!(s.preferences.file, Transfer::Idle) {
        return;
    }
    let options = FileDialogOptions {
        title: if save {
            s.tr("Save settings")
        } else {
            s.tr("Load settings")
        },
        file_name: save.then(|| "featherplay-settings.json".into()),
        ..FileDialogOptions::default()
    }
    .filter(s.tr("Settings file"), &["json"])
    .add_to_recent(false);
    if save {
        tx.save_file(options, |s: &mut State, result, _| chosen(s, result, true));
    } else {
        tx.open_file(options, |s: &mut State, result, _| chosen(s, result, false));
    }
}

fn failed(s: &mut State, text: String) {
    s.tell(
        Message::line(text)
            .failed()
            .whole()
            .topic(Topic::SettingsFile),
    );
}

fn chosen(s: &mut State, result: FileDialogResult, save: bool) {
    let path = match result {
        Ok(Some(path)) => path,
        Ok(None) => return,
        Err(_) => return failed(s, s.tr("Couldn't open the file window.")),
    };
    if !matches!(s.preferences.file, Transfer::Idle) {
        return;
    }
    // Retire the last import's Undo before starting another operation.
    s.withdraw_of(Topic::SettingsFile);
    let post = s.post();
    if save {
        s.preferences.file = Transfer::Saving;
        let file = File::capture(&s.settings);
        task::blocking_detached(&s.transport.runtime, move || {
            let saved = file.write(&path).is_ok();
            post.send(move |s| {
                s.preferences.file = Transfer::Idle;
                if saved {
                    s.mention(
                        result_message(s, s.tr("Settings saved"), false, file.omitted()).done(),
                    );
                } else {
                    failed(s, s.tr("Couldn't save the file. Try another folder."));
                }
            });
        });
    } else {
        editor::turn(s, Open::LoadSettings);
        s.preferences.file = Transfer::Reading;
        task::blocking_detached(&s.transport.runtime, move || {
            let file = File::read(&path);
            post.send(move |s| read(s, file));
        });
    }
}

fn read(s: &mut State, result: Result<File, Error>) {
    s.preferences.file = Transfer::Idle;
    if !Open::LoadSettings.shows(s) {
        return;
    }
    match result {
        Ok(file) => {
            let (unknown, omitted) = (file.unknown, file.omitted());
            if let Some(edit) = file.edit(&s.settings) {
                let line = ResultLine::Loaded { unknown, omitted };
                s.preferences.file = Transfer::Review(Box::new(edit), line, true);
            } else {
                editor::end(s);
                s.mention(result_message(
                    s,
                    s.tr("Settings already match"),
                    unknown,
                    omitted,
                ));
            }
        }
        Err(error) => {
            editor::end(s);
            let text = match error {
                Error::Read => s.tr("Couldn't read the settings file."),
                Error::TooLarge => {
                    s.tr("This file is too large. Choose a settings file up to 64 KB.")
                }
                Error::Foreign => s.tr("This isn't a featherplay settings file."),
                Error::Broken => s.tr("The settings file is damaged or incomplete."),
                Error::Newer => s.tr("This file needs a newer version of featherplay."),
            };
            failed(s, text);
        }
    }
}

// The read finishes between frames. Give the first key to Cancel, and
// discard the proposal if the listener has left the question.
pub(super) fn poll(s: &mut State, tx: &mut Tx) {
    if let Transfer::Review(_, _, first) = &mut s.preferences.file {
        if s.preferences.open != Some(Open::LoadSettings) {
            s.preferences.file = Transfer::Idle;
        } else if std::mem::take(first) {
            tx.focus_when_shown("pref-no", tx.focus_visible());
            tx.scroll_into_view("pref-no");
        }
    }
}

fn confirm(s: &mut State, tx: &mut Tx) {
    if !Open::LoadSettings.shows(s) || !matches!(s.preferences.file, Transfer::Review(..)) {
        return;
    }
    let Transfer::Review(edit, line, _) = std::mem::take(&mut s.preferences.file) else {
        return;
    };
    editor::shut(s, tx);
    submit(s, *edit, line);
}

fn submit(s: &mut State, edit: Edit, line: ResultLine) {
    if !matches!(s.preferences.file, Transfer::Idle) {
        return;
    }
    if s.send(Action::Account(AccountAction::ApplySettings(Box::new(
        edit.clone(),
    )))) {
        s.preferences.file = Transfer::Applying(Box::new(edit), line);
    } else {
        failed(s, s.tr("Couldn't apply settings. Nothing changed."));
    }
}

pub(super) fn applied(s: &mut State, ok: bool) {
    let Transfer::Applying(edit, line) = std::mem::take(&mut s.preferences.file) else {
        return;
    };
    if !ok {
        return failed(
            s,
            s.tr("Couldn't save settings on this PC. Nothing changed."),
        );
    }
    let language = s.settings.language.clone();
    edit.apply(&mut s.settings);
    s.update_theme();
    crate::home::listening(s);
    if language != s.settings.language {
        super::language_changed(s);
    }
    #[cfg(not(feature = "probe"))]
    {
        crate::mini::tick(s);
        crate::quick::tick(s);
    }
    match line {
        ResultLine::Loaded { unknown, omitted } => {
            let message = result_message(s, s.tr("Settings loaded"), unknown, omitted);
            s.tell(
                message
                    .done()
                    .topic(Topic::SettingsFile)
                    .undo(s.tr("Undo"), move |s| {
                        submit(s, edit.reversed(), ResultLine::Undo);
                    }),
            );
        }
        ResultLine::Undo => s.tell(Message::line(s.tr("Previous settings restored")).done()),
    }
}

fn result_message(s: &State, title: String, unknown: bool, omitted: bool) -> Message {
    let note = match (unknown, omitted) {
        (true, true) => s.tr("Skipped device and unknown settings."),
        (true, false) => s.tr("Skipped unknown settings."),
        (false, true) => s.tr("Device settings stayed on this PC."),
        (false, false) => return Message::line(title),
    };
    Message::of(title, note).whole()
}
