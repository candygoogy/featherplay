//! A settings file travels through the desktop chooser and an off-thread
//! read. Only Apply reaches the controller, with the values already checked.
use featherplay_controller::{catalog::Source, task};
use featherplay_core::{tr, trn};
use featherplay_store::portable::{Edit, Error, File};
use featherplay_store::{Hotkeys, Renderer, Settings};
use rune::{FileDialogOptions, FileDialogResult, Tx};
use std::sync::Arc;

use super::form::{Form, Row};
use super::table::{self, Entry};
use super::{AccountAction, Action, Open, State, editor};
use crate::folders::{self, Incoming};
use crate::messages::{Message, Topic};
use crate::ui::parts::{Can, Say, choice, setting};

const LOAD: &str = "pref-Settings file";
const SAVE: &str = "pref-Settings file-save";

#[derive(Clone, Copy)]
pub(super) struct RendererChange {
    from: Renderer,
    to: Renderer,
}

impl RendererChange {
    fn applies(self, s: &State) -> bool {
        effective_renderer(s) == self.from
    }
}

fn effective_renderer(s: &State) -> Renderer {
    s.renderer.pending().unwrap_or(s.settings.renderer)
}

pub(super) struct Plan {
    edit: Option<Edit>,
    renderer: Option<RendererChange>,
}

pub(super) struct Applying {
    rollback: Option<Edit>,
    renderer: Option<RendererChange>,
    before: Settings,
    line: ResultLine,
}

#[derive(Default)]
pub(super) enum Transfer {
    #[default]
    Idle,
    Saving,
    Reading,
    Review(Box<Plan>, ResultLine, String, bool),
    Applying(Box<Applying>),
    Switching(Option<Box<Edit>>, RendererChange, ResultLine),
}

pub(super) enum ResultLine {
    Loaded {
        unknown: bool,
        omitted: bool,
        folders: Option<Box<Incoming>>,
    },
    Undo {
        /// The merge to take back with the settings.
        folders: Option<u64>,
        /// The settings couldn't be saved.
        refused: bool,
    },
}

impl ResultLine {
    fn refresh_folders(
        &mut self,
        s: &mut State,
    ) -> Result<bool, featherplay_store::folders::Error> {
        let Self::Loaded { folders, .. } = self else {
            return Ok(false);
        };
        let Some(item) = folders else {
            return Ok(false);
        };
        if !item.current(s) {
            return Err(featherplay_store::folders::Error::SignedOut);
        }
        if item.unchanged(s) {
            return Ok(false);
        }
        *folders = folders::plan_import(s, item.plan.imported())?.map(Box::new);
        Ok(true)
    }

    fn incoming(&self) -> Option<&Incoming> {
        match self {
            Self::Loaded { folders, .. } => folders.as_deref(),
            Self::Undo { .. } => None,
        }
    }

    fn review(&self, s: &State, next: &Settings, downloads: bool) -> String {
        let mut text = question(s, next, downloads);
        if let Some(incoming) = self.incoming() {
            let n = incoming.plan.added_folders;
            let creating = if n == 0 {
                s.tr("No new folders.")
            } else {
                trn!("Create {n} folder." | "Create {n} folders." % n)
            };
            text.push(' ');
            text.push_str(&creating);
            let n = incoming.plan.added_playlists;
            if n > 0 {
                let previous: std::collections::HashSet<_> =
                    folders::list(s).iter().flat_map(|f| &f.playlists).collect();
                let ids = incoming
                    .plan
                    .merged
                    .folders()
                    .iter()
                    .flat_map(|f| &f.playlists)
                    .filter(|id| !previous.contains(id))
                    .map(String::as_str)
                    .collect();
                let playlists = trn!("{n} playlist" | "{n} playlists" % n);
                let found = match s.home.library_matches(&ids) {
                    Some(count) => tr!(
                        "Found {} of {} in this account’s library.",
                        count,
                        playlists
                    ),
                    None => tr!(
                        "Look for {} in this account. Missing playlists won’t appear.",
                        playlists
                    ),
                };
                text.push(' ');
                text.push_str(&found);
            }
        }
        text
    }
}

pub(super) fn row(f: &Form<'_>, _: &Entry) -> Row {
    let s = f.s;
    if Open::LoadSettings.shows(s)
        && let Transfer::Review(_, _, question, _) = &s.preferences.file
    {
        let apply = setting::act(f.look, Say::new("pref-apply-file", &f.tr("Apply")), true);
        let apply = f.acts(apply, confirm);
        return Row::new([apply, f.cancel("pref-no", 0.)])
            .text(question.clone())
            .safe("pref-no")
            .turns();
    }
    let busy = match s.preferences.file {
        Transfer::Reading => Some(f.tr("Reading settings…")),
        Transfer::Saving | Transfer::Applying(..) | Transfer::Switching(..) => {
            Some(f.tr("Saving settings…"))
        }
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
    if busy.is_none() && folders::ready(s) {
        let key = "pref-file-folders";
        let label = f.tr("Include playlist folders in this file");
        let turn = choice::Turn::of(s, key, s.folders.include_in_file);
        let toggle = choice::switch(f.look, Say::new(key, &label).can(f.can()), turn);
        let toggle = f.does(toggle, |s| {
            if folders::ready(s) {
                s.folders.include_in_file = !s.folders.include_in_file;
            }
        });
        row = row.under([rune::row()
            .w_full()
            .center_y()
            .gap(12.)
            .child(f.note(&label).grow(1.).min_w(0.).a11y_hidden())
            .child(toggle)]);
    }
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
    let source = s.source();
    let choose = move |s: &mut State, result: FileDialogResult, _: &mut Tx| {
        if Arc::ptr_eq(&source, &s.source()) {
            chosen(s, result, save);
        }
    };
    if save {
        tx.save_file(options, choose);
    } else {
        tx.open_file(options, choose);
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
        if !valid_shortcuts(&s.settings) {
            return failed(s, s.tr("Check the shortcuts in Keyboard before saving."));
        }
        s.preferences.file = Transfer::Saving;
        let file = folders::capture(s);
        task::blocking_detached(&s.transport.runtime, move || {
            let saved = file.write(&path).map_err(|e| e.kind());
            post.send(move |s| {
                s.preferences.file = Transfer::Idle;
                if saved.is_ok() {
                    let title = if file.folders().is_empty() {
                        s.tr("Settings saved")
                    } else {
                        s.tr("Settings saved with playlist folders")
                    };
                    s.tell(result_message(s, title, false, file.omitted()).done());
                } else if saved == Err(std::io::ErrorKind::FileTooLarge)
                    && !file.folders().is_empty()
                {
                    failed(
                        s,
                        s.tr("The file would exceed 64 KB. Leave folders out to save it."),
                    );
                } else {
                    failed(s, s.tr("Couldn't save the file. Try another folder."));
                }
            });
        });
    } else {
        editor::turn(s, Open::LoadSettings);
        s.preferences.file = Transfer::Reading;
        let owner = s.source();
        task::blocking_detached(&s.transport.runtime, move || {
            let file = File::read(&path);
            post.send(move |s| read(s, file, owner));
        });
    }
}

fn valid_shortcuts(p: &Settings) -> bool {
    editor::valid_keys(None, Some(&p.quick_search_key))
        && editor::valid_keys(
            p.hotkeys.as_ref(),
            p.quick_search.then_some(&p.quick_search_key),
        )
}

// Use the same availability tests as the rows. A keyboard or display that
// lacks a feature keeps its own preference, even if the file says otherwise.
fn on_this_desktop(s: &State, next: &mut Settings, downloads: bool) -> bool {
    let old = &s.settings;
    let offered = |name| table::find(name).is_some_and(|(_, e)| e.available(s));
    let mut skipped = false;
    macro_rules! keep {
        ($available:expr, $($field:ident),+) => {
            if !$available {
                $(if next.$field != old.$field {
                    next.$field = old.$field.clone();
                    skipped = true;
                })+
            }
        };
    }
    keep!(offered("Title bar"), system_title_bar);
    keep!(downloads, install_updates);
    keep!(offered("Background"), backdrop);
    keep!(offered("Draw with"), renderer);
    keep!(offered("Song notifications"), notifications);
    keep!(offered(table::AWAKE), keep_awake_on_speaker);
    keep!(offered(table::CORNER), mini_corner);
    keep!(
        crate::desktop::can_hide(s),
        close_action,
        tray_click_opens_window
    );
    keep!(
        table::hears_keys(s),
        hotkeys,
        quick_search,
        quick_search_key
    );
    keep!(table::floats(s), desktop_lyrics);
    skipped
}

// Name effective transitions, including a parent switch re-enabling a
// provider that was chosen earlier. Nothing in this text comes from the file.
fn question(s: &State, next: &Settings, downloads: bool) -> String {
    let old = &s.settings;
    let mut on = Vec::new();
    if next.discord && !old.discord {
        on.push(tr!("settings file" => "Discord status").to_owned());
    }
    if next.discord
        && old.discord
        && next.discord_options.auto_reconnect
        && !old.discord_options.auto_reconnect
    {
        on.push(tr!("settings file" => "reconnecting to Discord automatically").to_owned());
    }
    let mut starts = |name, enabled: fn(&Settings) -> bool| {
        if enabled(next) && !enabled(old) {
            on.push(s.tr(name));
        }
    };
    fn live(p: &Settings) -> bool {
        p.discord && p.lyrics && p.discord_options.live_lyrics
    }
    fn scrobbles(p: &Settings) -> bool {
        p.scrobbling && (p.lastfm_enabled || p.listenbrainz_enabled)
    }
    starts(/* tr */ "live lyrics on Discord", live);
    starts(/* tr */ "links to the song on Discord", |p| {
        p.discord && (p.discord_options.links || p.discord_options.play_button)
    });
    starts(/* tr */ "SponsorBlock", |p| p.sponsorblock);
    starts(
        /* tr */ "Last.fm scrobbling",
        |p| p.scrobbling && p.lastfm_enabled,
    );
    starts(/* tr */ "ListenBrainz scrobbling", |p| {
        p.scrobbling && p.listenbrainz_enabled
    });
    starts(/* tr */ "scrobbling podcasts and uploads", |p| {
        scrobbles(p) && p.scrobble_other_media
    });
    starts(/* tr */ "account play history", |p| p.play_history);
    starts(
        /* tr */ "listening stats on this PC",
        |p| p.keep_listening_stats,
    );
    starts(
        /* tr */ "suggestions from what you play",
        |p| p.shortcut_suggestions,
    );
    starts(/* tr */ "lyrics lookups", |p| p.lyrics);
    starts(/* tr */ "LRCLIB", |p| p.lyrics && p.lyrics_lrclib);
    starts(
        /* tr */ "Unison word timing",
        |p| p.lyrics && p.lyrics_word_timed,
    );
    starts(
        /* tr */ "lyrics translation via Google Translate",
        |p| p.lyrics && p.lyrics_translation,
    );
    starts(/* tr */ "romanization via Google Translate", |p| {
        p.lyrics && p.lyrics_romanization
    });
    // It goes on while every window is hidden.
    starts(
        /* tr */ "romanization for Discord via Google Translate",
        |p| live(p) && p.discord_options.romanize_lyrics,
    );
    starts(/* tr */ "update checks", |p| p.check_for_updates);
    if downloads {
        starts(/* tr */ "automatic update downloads", |p| {
            p.check_for_updates && p.install_updates
        });
    }
    starts(
        /* tr */ "finding speakers on the network",
        |p| p.find_speakers,
    );
    starts(/* tr */ "Listen together controls for everyone", |p| {
        p.listen_together_everyone
    });
    let mut text = s.tr("Apply these settings?");
    if let Some(last) = on.pop() {
        let list = if on.is_empty() {
            last
        } else {
            tr!("{} and {}", on.join(", "), last)
        };
        text.push(' ');
        text.push_str(&tr!("This also turns on {}.", list));
    }
    if next.discord && next.discord_options.custom_app_id != old.discord_options.custom_app_id {
        text.push(' ');
        text.push_str(&s.tr("Your status will use a different Discord app."));
    }
    if live(next) && next.discord_options.lyric_format != old.discord_options.lyric_format {
        text.push(' ');
        text.push_str(&s.tr("Discord will show different text with your live lyrics."));
    }
    text
}

fn read(s: &mut State, result: Result<File, Error>, owner: Arc<Source>) {
    s.preferences.file = Transfer::Idle;
    if !Open::LoadSettings.shows(s) {
        return;
    }
    match result {
        Ok(file) => {
            let (unknown, mut omitted) = (file.unknown, file.omitted());
            let has_folders = !file.folders().is_empty();
            let folders = if !has_folders {
                None
            } else if Arc::ptr_eq(&owner, &s.source())
                && let Ok(plan) = folders::plan_import(s, file.folders())
            {
                plan.map(Box::new)
            } else {
                editor::end(s);
                return failed(
                    s,
                    s.tr("Couldn't load playlist folders for this account. Nothing changed."),
                );
            };
            let current_renderer = effective_renderer(s);
            let mut next = s.settings.clone();
            next.renderer = current_renderer;
            if let Some(edit) = file.edit(&next) {
                edit.apply(&mut next);
            }
            if !valid_shortcuts(&next) {
                editor::end(s);
                return failed(
                    s,
                    s.tr("This settings file has shortcuts that can't be used or conflict."),
                );
            }
            let downloads = table::downloads();
            omitted |= on_this_desktop(s, &mut next, downloads);
            let renderer = (next.renderer != current_renderer).then_some(RendererChange {
                from: current_renderer,
                to: next.renderer,
            });
            next.renderer = s.settings.renderer;
            let edit = Edit::between(&s.settings, &next);
            if edit.is_some() || renderer.is_some() || folders.is_some() {
                let line = ResultLine::Loaded {
                    unknown,
                    omitted,
                    folders,
                };
                let ask = line.review(s, &next, downloads);
                s.preferences.file =
                    Transfer::Review(Box::new(Plan { edit, renderer }), line, ask, true);
            } else {
                editor::end(s);
                s.tell(result_message(
                    s,
                    if !has_folders {
                        s.tr("Settings already match")
                    } else {
                        s.tr("No new folders or playlists.")
                    },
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
    // The host wakes the window on completion. A different pending choice
    // means the listener has already replaced this request.
    if let Transfer::Switching(_, change, _) = &s.preferences.file
        && s.renderer.pending() != Some(change.to)
        && let Transfer::Switching(rollback, change, line) = std::mem::take(&mut s.preferences.file)
    {
        finish(s, rollback.map(|edit| *edit), Some(change), line);
    }
    if let Transfer::Review(_, line, ..) = &s.preferences.file
        && line.incoming().is_some_and(|item| !item.current(s))
    {
        s.preferences.file = Transfer::Idle;
        if Open::LoadSettings.shows(s) {
            editor::shut(s, tx);
        }
        return;
    }
    if let Transfer::Review(_, _, _, first) = &mut s.preferences.file {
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
    let Transfer::Review(plan, mut line, asked, _) = std::mem::take(&mut s.preferences.file) else {
        return;
    };
    // Another control can change while this question is open. Never
    // enable a provider on the strength of an earlier, shorter question,
    // and never apply shortcuts that now conflict with a newer edit.
    let mut next = s.settings.clone();
    if let Some(edit) = &plan.edit {
        edit.apply(&mut next);
    }
    if !valid_shortcuts(&next) {
        editor::shut(s, tx);
        return failed(
            s,
            s.tr("This settings file has shortcuts that can't be used or conflict."),
        );
    }
    let Ok(replanned) = line.refresh_folders(s) else {
        editor::shut(s, tx);
        return failed(
            s,
            s.tr("Couldn't load playlist folders for this account. Nothing changed."),
        );
    };
    let now = line.review(s, &next, table::downloads());
    // Two merges can have the same counts but create different folders.
    if replanned || now != asked {
        s.preferences.file = Transfer::Review(plan, line, now, true);
        return;
    }
    let edit = Edit::between(&s.settings, &next);
    let current_renderer = effective_renderer(s);
    let renderer = plan.renderer.and_then(|r| {
        (r.to != current_renderer).then_some(RendererChange {
            from: current_renderer,
            to: r.to,
        })
    });
    editor::shut(s, tx);
    if edit.is_none() && renderer.is_none() && line.incoming().is_none() {
        if let ResultLine::Loaded {
            unknown, omitted, ..
        } = line
        {
            s.tell(result_message(
                s,
                s.tr("Settings already match"),
                unknown,
                omitted,
            ));
        }
        return;
    }
    submit(s, Plan { edit, renderer }, line);
}

fn safe_undo(current: &Settings, edit: &Edit) -> Option<Edit> {
    let mut next = edit.undo_candidate(current);
    if valid_shortcuts(&next) {
        return Edit::between(current, &next);
    }
    // A shortcut changed after the import now collides with the restored
    // ones. Keep non-shortcut fields and every shortcut that still fits.
    let wanted_quick_key = next.quick_search_key.clone();
    let wanted_quick = next.quick_search;
    let wanted_hotkeys = next.hotkeys.clone();
    next.quick_search_key = current.quick_search_key.clone();
    next.quick_search = current.quick_search;
    next.hotkeys = current.hotkeys.clone();

    let try_quick = |next: &mut Settings, quick: bool, key: &str| {
        let mut cand = next.clone();
        cand.quick_search = quick;
        cand.quick_search_key = key.to_owned();
        if valid_shortcuts(&cand) {
            *next = cand;
            true
        } else {
            false
        }
    };
    if !try_quick(&mut next, wanted_quick, &wanted_quick_key) {
        let cur_key = next.quick_search_key.clone();
        try_quick(&mut next, wanted_quick, &cur_key);
        let cur_quick = next.quick_search;
        try_quick(&mut next, cur_quick, &wanted_quick_key);
    }
    if wanted_hotkeys != next.hotkeys {
        let mut cand = next.clone();
        cand.hotkeys = wanted_hotkeys.clone();
        if valid_shortcuts(&cand) {
            next = cand;
        } else if let (Some(cur), Some(wanted)) = (&next.hotkeys, &wanted_hotkeys) {
            let mut merged = cur.clone();
            let slots: [fn(&mut Hotkeys) -> &mut String; 3] =
                [|h| &mut h.play_pause, |h| &mut h.next, |h| &mut h.previous];
            for slot in slots {
                let mut hotkeys = merged.clone();
                let mut src = wanted.clone();
                let target = slot(&mut hotkeys);
                let wanted_slot = slot(&mut src);
                if target != wanted_slot {
                    *target = wanted_slot.clone();
                    let mut cand = next.clone();
                    cand.hotkeys = Some(hotkeys.clone());
                    if valid_shortcuts(&cand) {
                        merged = hotkeys;
                    }
                }
            }
            if next.hotkeys.as_ref() != Some(&merged) {
                let mut cand = next.clone();
                cand.hotkeys = Some(merged);
                if valid_shortcuts(&cand) {
                    next = cand;
                }
            }
        }
    }
    Edit::between(current, &next)
}

#[test]
fn undo_restores_the_two_media_shortcuts_the_listener_did_not_edit() {
    let keys = |play: &str, next: &str, previous: &str| Hotkeys {
        play_pause: play.into(),
        next: next.into(),
        previous: previous.into(),
    };
    let before = Settings {
        hotkeys: Some(keys("Ctrl+Alt+P", "Ctrl+Alt+N", "Ctrl+Alt+B")),
        ..Settings::default()
    };
    let mut current = before.clone();
    current.hotkeys = Some(keys("Ctrl+Alt+X", "Ctrl+Alt+Y", "Ctrl+Alt+Z"));
    let rollback = Edit::between(&current, &before).unwrap();
    current.hotkeys.as_mut().unwrap().next = "Ctrl+Alt+M".into();
    safe_undo(&current, &rollback).unwrap().apply(&mut current);
    assert_eq!(
        current.hotkeys,
        Some(keys("Ctrl+Alt+P", "Ctrl+Alt+M", "Ctrl+Alt+B"))
    );
}

fn submit(s: &mut State, plan: Plan, line: ResultLine) {
    if !matches!(s.preferences.file, Transfer::Idle) {
        return;
    }
    let Some(edit) = plan.edit else {
        return switch(s, None, plan.renderer, line);
    };
    if !s.send(Action::Account(AccountAction::ApplySettings(Box::new(
        edit.clone(),
    )))) {
        let nothing = s.tr("Couldn't apply settings. Nothing changed.");
        return refused(s, plan.renderer, line, nothing);
    }
    let old = s.settings.clone();
    // Keep edits made before the reply in controller order. Live windows
    // can save settings of their own, so only refresh them after the reply.
    edit.apply(&mut s.settings);
    let rollback = Edit::between(&s.settings, &old);
    s.preferences.file = Transfer::Applying(Box::new(Applying {
        rollback,
        renderer: plan.renderer,
        before: old,
        line,
    }));
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn try_file(s: &mut State, next: &Settings) {
    let edit = Edit::between(&s.settings, next);
    let renderer = None;
    let line = ResultLine::Loaded {
        unknown: false,
        omitted: false,
        folders: None,
    };
    submit(s, Plan { edit, renderer }, line);
}

fn sync_window(s: &mut State, old: &Settings) {
    #[cfg(not(feature = "probe"))]
    crate::lyrics::flush_place(s);
    s.update_theme();
    crate::home::listening(s);
    if old.sidebar_kind != s.settings.sidebar_kind
        || old.sidebar_short != s.settings.sidebar_short
        || old.shortcuts != s.settings.shortcuts
        || old.shortcut_suggestions != s.settings.shortcut_suggestions
    {
        crate::home::shortcuts_changed(s);
    }
    if old.language != s.settings.language {
        super::language_changed(s);
    } else {
        crate::lyrics::sync(s);
    }
    if old.keep_listening_stats != s.settings.keep_listening_stats {
        crate::stats::recording_changed(s);
    }
    if !s.preferences.hushed
        && (old.hotkeys != s.settings.hotkeys
            || old.quick_search != s.settings.quick_search
            || old.quick_search_key != s.settings.quick_search_key)
    {
        // Release all four first. A valid import may swap two hotkeys.
        crate::desktop::hush(s, true);
        crate::desktop::hush(s, false);
        s.preferences.others = crate::desktop::heard(s).contains(&crate::desktop::Got::Taken);
    }
    #[cfg(all(target_os = "linux", not(feature = "probe")))]
    if old.system_title_bar != s.settings.system_title_bar {
        crate::renderer::request_title_bar(s);
    }
    #[cfg(not(feature = "probe"))]
    {
        if old.mini_corner != s.settings.mini_corner {
            crate::mini::settle(s);
        }
        crate::mini::tick(s);
        crate::quick::tick(s);
    }
}

pub(super) fn applied(s: &mut State, ok: bool) {
    let applying = match std::mem::take(&mut s.preferences.file) {
        Transfer::Applying(applying) => applying,
        other => {
            s.preferences.file = other;
            return;
        }
    };
    let Applying {
        rollback,
        renderer,
        before,
        line,
    } = *applying;
    if !ok
        && let Some(undo) = rollback
            .as_ref()
            .and_then(|edit| safe_undo(&s.settings, edit))
    {
        undo.apply(&mut s.settings);
    }
    sync_window(s, &before);
    if !ok {
        let nothing = s.tr("Couldn't save settings on this PC. Nothing changed.");
        return refused(s, renderer, line, nothing);
    }
    #[cfg(not(feature = "probe"))]
    if (!before.check_for_updates && s.settings.check_for_updates)
        || (!before.install_updates && s.settings.install_updates)
    {
        super::update::resume(s);
    }
    switch(s, rollback, renderer, line);
}

/// The settings weren't taken. A file is then left alone as a whole, but an Undo goes on
/// with its other parts.
fn refused(s: &mut State, renderer: Option<RendererChange>, line: ResultLine, nothing: String) {
    match line {
        ResultLine::Undo { folders, .. } if folders.is_some() || renderer.is_some() => {
            let line = ResultLine::Undo {
                folders,
                refused: true,
            };
            switch(s, None, renderer, line);
        }
        _ => failed(s, nothing),
    }
}

fn switch(
    s: &mut State,
    rollback: Option<Edit>,
    renderer: Option<RendererChange>,
    line: ResultLine,
) {
    if let Some(change) = renderer.filter(|r| r.applies(s)) {
        crate::renderer::request(s, change.to);
        s.preferences.file = Transfer::Switching(rollback.map(Box::new), change, line);
    } else {
        finish(s, rollback, None, line);
    }
}

fn finish(
    s: &mut State,
    rollback: Option<Edit>,
    requested: Option<RendererChange>,
    line: ResultLine,
) {
    let skipped = requested.is_some_and(|r| {
        s.renderer.failure().is_some()
            || s.renderer.pending().is_some()
            || s.settings.renderer != r.to
    });
    let mut done = rollback.is_some() || (requested.is_some() && !skipped);
    // Each part that failed, in words of its own.
    let mut left = Vec::new();
    match line {
        ResultLine::Loaded {
            unknown,
            omitted,
            folders,
        } => {
            // Commit the local merge only after the settings write succeeds.
            // A folder-only load keeps the ordinary folder notice and Undo.
            let applied = folders.map_or(Ok(false), |incoming| {
                // An edit during the settings write would cause the store to
                // silently merge a different plan after confirmation.
                if !incoming.unchanged(s) {
                    return Err(featherplay_store::folders::Error::NotReady);
                }
                folders::apply_import(s, *incoming)
            });
            let merged = match applied {
                Ok(true) if rollback.is_none() && requested.is_none() => return,
                Ok(true) => Some(folders::join_undo(s)),
                _ => None,
            };
            done |= merged.is_some();
            if applied.is_err() {
                left.push(s.tr("Playlist folders couldn't be added."));
            }
            if skipped {
                left.push(s.tr("The drawing choice wasn't saved."));
            }
            if !done {
                return failed(s, left.join(" "));
            }
            let message = if left.is_empty() {
                result_message(s, s.tr("Settings loaded"), unknown, omitted).done()
            } else {
                left.insert(0, s.tr("Other settings loaded."));
                result_message(s, left.join(" "), unknown, omitted).whole()
            };
            s.tell(
                message
                    .topic(Topic::SettingsFile)
                    .undo(s.tr("Undo"), move |s| {
                        let edit = rollback
                            .as_ref()
                            .and_then(|edit| safe_undo(&s.settings, edit));
                        let renderer = requested
                            .filter(|_| !skipped)
                            .map(|r| RendererChange {
                                from: r.to,
                                to: r.from,
                            })
                            .filter(|r| r.applies(s));
                        let line = ResultLine::Undo {
                            folders: merged,
                            refused: false,
                        };
                        submit(s, Plan { edit, renderer }, line);
                    }),
            );
        }
        ResultLine::Undo { folders, refused } => {
            if refused {
                left.push(s.tr("Some settings couldn't be saved."));
            }
            if let Some(id) = folders {
                if folders::undo_import(s, id) {
                    done = true;
                } else {
                    left.push(s.tr("More recent folder edits were kept."));
                }
            }
            if skipped {
                left.push(s.tr("The drawing choice wasn't saved."));
            }
            if left.is_empty() {
                return s.tell(Message::line(s.tr("Previous settings restored")).done());
            }
            if done {
                left.insert(0, s.tr("Other settings restored."));
            }
            failed(s, left.join(" "));
        }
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

#[cfg(all(test, feature = "probe"))]
#[test]
fn review_skips_unavailable_downloads_and_flags_a_change_to_visible_lyrics() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-settings", true).unwrap();
    s.settings.discord = true;
    s.settings.lyrics = true;
    s.settings.discord_options.live_lyrics = true;
    s.settings.check_for_updates = true;
    s.settings.install_updates = false;
    let mut next = s.settings.clone();
    next.install_updates = true;
    next.discord_options.lyric_format = "Sample {lyrics}".into();
    assert!(question(&s, &next, true).contains("automatic update downloads"));
    assert!(on_this_desktop(&s, &mut next, false));
    assert!(!next.install_updates);
    assert_eq!(
        question(&s, &next, false),
        "Apply these settings? Discord will show different text with your live lyrics."
    );
    next.lyrics = false;
    assert_eq!(question(&s, &next, false), "Apply these settings?");
    s.settings.lyrics_romanization = true;
    s.settings.discord_options.romanize_lyrics = false;
    let mut next = s.settings.clone();
    next.discord_options.romanize_lyrics = true;
    assert_eq!(
        question(&s, &next, false),
        "Apply these settings? This also turns on romanization for Discord via Google Translate."
    );

    s.settings.discord_options.auto_reconnect = false;
    let mut next = s.settings.clone();
    next.discord_options.auto_reconnect = true;
    assert_eq!(
        question(&s, &next, false),
        "Apply these settings? This also turns on reconnecting to Discord automatically."
    );
    s.settings.discord_options.links = false;
    s.settings.discord_options.play_button = false;
    for (links, button) in [(true, false), (false, true), (true, true)] {
        let mut next = s.settings.clone();
        next.discord_options.links = links;
        next.discord_options.play_button = button;
        assert_eq!(
            question(&s, &next, false),
            "Apply these settings? This also turns on links to the song on Discord."
        );
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_folder_edit_during_the_settings_write_cannot_expand_the_approved_merge() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-settings", true).unwrap();
    folders::preview(&mut s);
    s.folders.include_in_file = true;
    let file = folders::capture(&mut s);
    let drives = folders::list(&s)[0].id.clone();
    let sunday = folders::list(&s)[2].id.clone();
    folders::delete(&mut s, &drives).unwrap();
    let incoming = folders::plan_import(&mut s, file.folders())
        .unwrap()
        .unwrap();
    assert_eq!(incoming.plan.added_folders, 1);
    let line = ResultLine::Loaded {
        unknown: false,
        omitted: false,
        folders: Some(Box::new(incoming)),
    };
    let _actions = s.transport.capture_actions();
    let mut next = s.settings.clone();
    next.mono = !next.mono;
    let edit = Edit::between(&s.settings, &next);
    submit(
        &mut s,
        Plan {
            edit,
            renderer: None,
        },
        line,
    );
    folders::rename(&mut s, &sunday, "Old").unwrap();
    applied(&mut s, true);
    assert_eq!(s.settings.mono, next.mono);
    assert_eq!(folders::list(&s).len(), 2);
    assert!(
        s.said()
            .unwrap()
            .contains("Playlist folders couldn't be added.")
    );
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_file_notice_and_undo_wait_for_the_renderer() {
    use crate::{messages, renderer};
    use Renderer::{Gpu, Software};
    use featherplay_controller::controller::UiEvent;

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-settings", true).unwrap();
    let _actions = s.transport.capture_actions();
    s.settings.renderer = Gpu;
    s.settings.mono = false;
    s.renderer.hold = true;
    let mut rt = crate::browse::tests::window(s, (1100., 800.));
    let load = |s: &mut State, to, edit| {
        let line = ResultLine::Loaded {
            unknown: false,
            omitted: false,
            folders: None,
        };
        let renderer = Some(RendererChange {
            from: s.settings.renderer,
            to,
        });
        submit(s, Plan { edit, renderer }, line);
    };
    rt.update(|s, _| load(s, Software, None));
    rt.frame(0.);
    assert_eq!(rt.state.renderer.pending(), Some(Software));
    assert_eq!(rt.state.said(), None);
    rt.update(|s, _| renderer::answer(s, Ok(())));
    rt.frame(0.);
    assert_eq!(rt.state.said().as_deref(), Some("Settings loaded"));
    rt.update(|s, tx| assert!(messages::undo(s, tx)));
    rt.frame(0.);
    assert_eq!(rt.state.renderer.pending(), Some(Gpu));
    assert_eq!(rt.state.said(), None);
    rt.update(|s, _| renderer::answer(s, Err("Unavailable")));
    rt.frame(0.);
    assert_eq!(rt.state.settings.renderer, Software);
    assert_eq!(rt.state.said().unwrap(), "The drawing choice wasn't saved.");
    rt.update(|s, tx| {
        assert!(!messages::undo(s, tx));
        s.dismiss_notice();
        s.settings.renderer = Gpu;
        let mut next = s.settings.clone();
        next.mono = true;
        let edit = Edit::between(&s.settings, &next);
        load(s, Software, edit);
        s.event(UiEvent::SettingsApplied(true));
    });
    rt.frame(0.);
    assert_eq!(rt.state.said(), None);
    rt.update(|s, _| renderer::answer(s, Err("Unavailable")));
    rt.frame(0.);
    assert_eq!(
        rt.state.said().unwrap(),
        "Other settings loaded. The drawing choice wasn't saved."
    );
    rt.update(|s, tx| {
        // The listener has since made the choice the file couldn't make.
        renderer::request(s, Software);
        renderer::answer(s, Ok(()));
        assert!(messages::undo(s, tx));
        s.event(UiEvent::SettingsApplied(true));
    });
    assert!(!rt.state.settings.mono);
    assert_eq!(rt.state.settings.renderer, Software);
    assert_eq!(rt.state.renderer.pending(), None);

    // A newer row choice settles the file once even if the host answers later.
    let before = rt.state.messages.last();
    rt.update(|s, _| {
        s.dismiss_notice();
        load(s, Gpu, None);
        renderer::request(s, Software);
    });
    rt.frame(0.);
    assert!(matches!(rt.state.preferences.file, Transfer::Idle));
    rt.update(|s, _| renderer::answer(s, Ok(())));
    rt.frame(0.);
    assert_eq!(rt.state.messages.last(), before + 1);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_rejected_file_cannot_save_its_settings_through_the_live_windows() {
    use featherplay_controller::controller::UiEvent;

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-settings", true).unwrap();
    s.settings.lyrics = true;
    s.settings.desktop_lyrics.on = false;
    s.settings.desktop_lyrics.locked = false;
    s.settings.desktop_lyrics.hinted = false;
    let mut actions = s.transport.capture_actions();
    let before = s.settings.clone();
    let mut next = before.clone();
    next.desktop_lyrics.on = true;
    try_file(&mut s, &next);
    assert!(matches!(
        actions.try_recv(),
        Ok(Action::Account(AccountAction::ApplySettings(_)))
    ));
    // A playback update can also refresh the strip while the reply is pending.
    crate::lyrics::tick(&mut s);
    let mut controller = before.clone();
    while let Ok(action) = actions.try_recv() {
        if let Action::Account(AccountAction::Set(change)) = action {
            change.apply(&mut controller);
        }
    }
    s.event(UiEvent::SettingsApplied(false));
    assert_eq!(controller.desktop_lyrics, before.desktop_lyrics);
    assert_eq!(s.settings, controller);
    assert_eq!(controller, before);
}

#[cfg(all(test, feature = "probe"))]
/// A merge that brings back one folder, and how many there are without it.
fn one_folder(s: &mut State) -> (ResultLine, usize) {
    folders::preview(s);
    s.folders.include_in_file = true;
    let file = folders::capture(s);
    let drives = folders::list(s)[0].id.clone();
    folders::delete(s, &drives).unwrap();
    let incoming = folders::plan_import(s, file.folders()).unwrap();
    let line = ResultLine::Loaded {
        unknown: false,
        omitted: false,
        folders: incoming.map(Box::new),
    };
    (line, folders::list(s).len())
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn what_cannot_be_undone_leaves_the_rest_of_the_undo_alone() {
    use crate::{messages, renderer};
    use Renderer::{Gpu, Software};
    use featherplay_controller::controller::UiEvent;

    // Whether the drawing mode's switch back fails, the settings are in the file and
    // whether saving them back fails, whether a folder was edited since.
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (drawing, settings, edited, said) in [
        (false, None, false, "Previous settings restored"),
        (
            true,
            None,
            false,
            "Other settings restored. The drawing choice wasn't saved.",
        ),
        (
            true,
            None,
            true,
            "More recent folder edits were kept. The drawing choice wasn't saved.",
        ),
        (
            true,
            Some(false),
            true,
            "Other settings restored. More recent folder edits were kept. The drawing choice wasn't saved.",
        ),
        (
            false,
            Some(true),
            false,
            "Other settings restored. Some settings couldn't be saved.",
        ),
        (
            true,
            Some(true),
            true,
            "Some settings couldn't be saved. More recent folder edits were kept. The drawing choice wasn't saved.",
        ),
    ] {
        let mut s = crate::probe::start("still-settings", true).unwrap();
        let _actions = s.transport.capture_actions();
        s.settings.renderer = Gpu;
        s.settings.mono = false;
        s.renderer.hold = true;
        let (line, before) = one_folder(&mut s);
        let mut next = s.settings.clone();
        next.mono = settings.is_some();
        let edit = Edit::between(&s.settings, &next);
        let renderer = Some(RendererChange {
            from: Gpu,
            to: Software,
        });
        submit(&mut s, Plan { edit, renderer }, line);
        if settings.is_some() {
            s.event(UiEvent::SettingsApplied(true));
        }
        let mut rt = crate::browse::tests::window(s, (1100., 800.));
        rt.update(|s, _| renderer::answer(s, Ok(())));
        rt.frame(0.);
        assert_eq!(rt.state.said().as_deref(), Some("Settings loaded"));
        assert_eq!(folders::list(&rt.state).len(), before + 1);

        rt.update(|s, tx| {
            if edited {
                let id = folders::list(s)[0].id.clone();
                folders::rename(s, &id, "Later").unwrap();
                // Only the Undo of the file is of interest here.
                folders::drop_quiet_undo(s);
            }
            assert!(messages::undo(s, tx));
            if let Some(refused) = settings {
                s.event(UiEvent::SettingsApplied(!refused));
            }
            assert_eq!(s.renderer.pending(), Some(Gpu), "{said}");
            let answer = if drawing { Err("Unavailable") } else { Ok(()) };
            renderer::answer(s, answer);
        });
        rt.frame(0.);
        let s = &rt.state;
        assert_eq!(
            folders::list(s).len(),
            before + usize::from(edited),
            "{said}"
        );
        assert_eq!(s.said().as_deref(), Some(said));
        assert_eq!(s.settings.mono, settings == Some(true), "{said}");
        assert_eq!(s.settings.renderer == Software, drawing, "{said}");
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_file_that_changed_nothing_says_all_of_it_and_offers_no_undo() {
    use crate::{messages, renderer};
    use Renderer::{Gpu, Software};

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-settings", true).unwrap();
    let _actions = s.transport.capture_actions();
    s.settings.renderer = Gpu;
    s.renderer.hold = true;
    let (line, before) = one_folder(&mut s);
    let renderer = Some(RendererChange {
        from: Gpu,
        to: Software,
    });
    submit(
        &mut s,
        Plan {
            edit: None,
            renderer,
        },
        line,
    );
    let first = folders::list(&s)[0].id.clone();
    folders::rename(&mut s, &first, "Later").unwrap();
    folders::drop_quiet_undo(&mut s);
    let mut rt = crate::browse::tests::window(s, (1100., 800.));
    rt.update(|s, _| renderer::answer(s, Err("Unavailable")));
    rt.frame(0.);
    assert_eq!(folders::list(&rt.state).len(), before);
    assert_eq!(
        rt.state.said().as_deref(),
        Some("Playlist folders couldn't be added. The drawing choice wasn't saved.")
    );
    rt.update(|s, tx| assert!(!messages::undo(s, tx)));
}
