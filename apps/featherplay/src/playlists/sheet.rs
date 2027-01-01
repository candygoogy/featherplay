//! The surface for a new playlist grows out of the button that asked for it
//! and goes back into it. What stands on it hangs on its corners, and each part
//! shows as soon as there is room for it.
use std::cell::{Cell, RefCell};

use featherplay_controller::playlist_write::{self, BadName};
use featherplay_core::{tr, trn};
use featherplay_ytm::PlaylistPrivacy;
use rune::{El, Tx, col, el, row};

use super::copy::{self, ORDERS, Order, Ready};
use super::{Mode, PlaylistId, State, browse, editor};
use crate::chrome;
use crate::ui::motion::{self, Followers};
use crate::ui::parts::opening::Opening;
use crate::ui::parts::{self, choice, dialog, pop, pop::Entry};
use crate::ui::parts::{Glyph, Say, say};
use crate::ui::tokens::Type;

use dialog::{CORNER, PAD};
const FIELD: f32 = 126.;
const CHOICE: f32 = 186.;
/// From one question to the next, and what a copy says under the last one.
const NEXT: f32 = 102.;
const NOTE: f32 = 82.;
/// Before what an import asks.
const ASKS: f32 = 22.;
/// How much of the air between them the parts can do without.
const AIR: f32 = 26.;
const FOOT: f32 = PAD + dialog::ANSWER;
/// Below this Rune gives an element no presses.
const LEAST: f32 = 0.002;

const WHO: [(PlaylistPrivacy, &str); 3] = [
    (PlaylistPrivacy::Private, "Private"),
    (PlaylistPrivacy::Unlisted, "Unlisted"),
    (PlaylistPrivacy::Public, "Public"),
];

/// What depends on what it asks for.
#[derive(Clone, Default)]
struct Said {
    art: Option<String>,
    /// The playlist it is about, which can show its songs' covers.
    list: Option<PlaylistId>,
    detail: Option<String>,
    action: String,
    /// Of a copy.
    order: Order,
    note: Option<(Glyph, String)>,
    status: Option<String>,
    /// Of an import, and its covers.
    making: Option<(crate::imports::Making, Vec<String>)>,
    /// Whether it leads to the import, too.
    leads: bool,
}

#[derive(Default)]
pub(crate) struct Sheet {
    open: bool,
    initial: String,
    edit: bool,
    pub(super) description: rune::TextEdit,
    copy: bool,
    /// What an import asks takes so much.
    asks: f32,
    count: usize,
    /// The cover of the first song it starts with.
    pub(super) art: Option<String>,
    opening: Opening,
    /// The press that closed it. The rest of a double click is not for the page.
    closed: Option<[f32; 2]>,
    /// What it came out of. Without one it fades.
    from: Option<Origin>,
    /// By keyboard it is there, and gone, at once.
    by_key: bool,
    /// What had the focus, which goes back there.
    back: Option<String>,
    /// The picker's number, and what had the focus when that opened.
    picker: Option<(u64, Option<String>)>,
    /// It came out of the picker, whose shade is still going.
    shaded: bool,
    /// It gave way to a question over the window, or is on its way back from that.
    aside: bool,
    /// What stood on it, while it leaves.
    left: (String, PlaylistPrivacy),
    said: RefCell<Said>,
    followers: Followers<[f32; 2]>,
    /// What the last view was built for: whether it is asked for, whether it
    /// moves, and whether any of it is there.
    built: Cell<[bool; 3]>,
}

#[derive(Clone, PartialEq)]
enum Origin {
    Button(String),
    /// Where a button of the picker was, which goes with that.
    Place([f32; 4]),
}

fn pressed(tx: &Tx) -> bool {
    tx.press_point().is_some() && !tx.focus_visible()
}

impl Sheet {
    pub(super) fn prepare(&mut self, mode: &Mode, draft: &str) {
        if !matches!(mode, Mode::Create(_) | Mode::Copy(_) | Mode::Import(_)) {
            self.from = None;
            self.back = None;
        }
        self.initial = draft.to_owned();
        self.art = None;
        self.edit = matches!(mode, Mode::Edit(_));
        self.copy = matches!(mode, Mode::Copy(_));
        self.asks = match mode {
            Mode::Import(of) => of.high() + ASKS,
            _ => 0.,
        };
        self.count = if let Mode::Create(ids) = mode {
            ids.len()
        } else {
            0
        };
    }

    /// Remember the button before its press opens the form.
    pub(super) fn grow_from(&mut self, tx: &Tx) {
        self.shaded = false;
        self.back = tx.focused().map(str::to_owned);
        self.from = self
            .back
            .clone()
            .filter(|_| pressed(tx))
            .map(Origin::Button);
    }

    /// Songs were let go on this button.
    pub(super) fn grow_out_of(&mut self, button: &str) {
        self.shaded = false;
        self.back = Some(button.to_owned());
        self.from = Some(Origin::Button(button.to_owned()));
    }

    /// Out of the picker's button at `place`. The focus goes back to what the
    /// picker was opened from, or to the button of the `menu` it came from.
    pub(super) fn grow_from_picker(
        &mut self,
        place: Option<[f32; 4]>,
        menu: Option<String>,
        tx: &Tx,
    ) {
        let opener = self.picker.take().and_then(|(_, key)| key);
        self.back = menu.or(opener);
        self.shaded = true;
        self.from = place.filter(|_| pressed(tx)).map(Origin::Place);
    }

    /// Out of the row of a menu, which goes with it.
    pub(super) fn grow_from_row(&mut self, place: [f32; 4], back: Option<String>, tx: &Tx) {
        self.shaded = false;
        self.back = back;
        self.from = pressed(tx).then_some(Origin::Place(place));
    }

    /// Out of the pressed entry of a menu that goes now. `back` is the button of that
    /// menu, and `shaded` whether it dimmed the window.
    pub(super) fn grow_from_menu(&mut self, back: Option<String>, shaded: bool, tx: &Tx) {
        let press = tx.press_point().filter(|_| pressed(tx));
        self.from =
            press.map(|at| Origin::Place([at.window_x - at.x, at.window_y - at.y, at.w, at.h]));
        (self.back, self.shaded) = (back, shaded);
    }

    #[cfg(all(test, feature = "probe"))]
    pub(super) fn has_place(&self) -> bool {
        matches!(self.from, Some(Origin::Place([_, _, w, h])) if w > 0. && h > 0.)
    }

    /// Before what a press on it does.
    fn pressed(&mut self, tx: &Tx) {
        self.closed = tx.press_point().map(|at| [at.window_x, at.window_y]);
    }

    pub(super) fn leave(&mut self, name: &str, privacy: PlaylistPrivacy) {
        self.left = (name.to_owned(), privacy);
    }

    fn marks(&self) -> [bool; 3] {
        let there = self.opening.at() != [0.; 2];
        [self.open, self.opening.moving(), there]
    }
}

pub(crate) fn asked(s: &State) -> bool {
    let dialog = s.playlists.dialog.as_ref();
    dialog.is_some_and(|d| {
        matches!(
            d.mode,
            Mode::Create(_) | Mode::Copy(_) | Mode::Import(_) | Mode::SaveQueue | Mode::Edit(_)
        ) && crate::menus::current(s, &d.source)
    })
}

/// Whether it is to be seen. A question over the window takes its place.
fn stands(s: &State) -> bool {
    asked(s) && !s.asking()
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let (open, waits) = (stands(s), asked(s) && s.asking());
    // A window on its way to the tray has no time for it.
    let still = s.hidden || s.wheel.reduced.get() || s.leaving.is_some();
    let picks = s
        .playlists
        .dialog
        .as_ref()
        .filter(|d| matches!(d.mode, Mode::Add(_)));
    let picker = picks.map(|_| s.playlists.revision);
    if let Some(d) = picks {
        super::dialog::keep_focus(s, d, tx);
    }
    let sheet = &mut s.playlists.sheet;
    let changed = picker != sheet.picker.as_ref().map(|(id, _)| *id);
    if changed {
        // Try again makes another one of it.
        let first = sheet.picker.take().map(|(_, key)| key);
        let key = || tx.focused().map(str::to_owned);
        sheet.picker = picker.map(|id| (id, first.unwrap_or_else(key)));
    }
    if waits && sheet.open {
        sheet.aside = true;
    } else if sheet.aside && !waits && !sheet.opening.moving() {
        sheet.aside = open && !sheet.opening.open();
    }
    if sheet.open && !open && !waits && sheet.opening.at()[0] >= 1. {
        // The picker is gone. What that was opened from may still be there.
        if let Some(Origin::Place(_)) = sheet.from {
            sheet.from = sheet.back.clone().map(Origin::Button);
        }
    }
    if open || sheet.open || sheet.opening.moving() {
        sheet.open = open;
        if open {
            sheet.closed = None;
        }
        if open && !sheet.opening.open() && !sheet.aside {
            sheet.by_key = tx.focus_visible();
            if sheet.by_key {
                sheet.opening.jump(true);
            }
        }
        let tick = (&*tx).into();
        let still = still || sheet.by_key && !sheet.aside;
        if sheet.aside && !still {
            sheet.opening.aside(open, tick);
        } else if still || sheet.from.is_some() {
            sheet.opening.step(open, tick, still);
        } else {
            sheet.opening.fade(open, tick);
        }
        sheet.followers.at(&sheet.opening.at());
        if sheet.opening.moving() {
            tx.wake_after(std::time::Duration::ZERO);
        } else if !open && !waits {
            sheet.from = None;
        }
    }
    sheet.marks() != sheet.built.get()
}

/// How much of a part there is room for, between two sizes of the surface.
fn room(now: f32, from: f32, to: f32) -> f32 {
    ((now - from) / (to - from)).clamp(0., 1.)
}

fn heading(s: &State, mode: Option<&Mode>, action: String, import_wait: Option<&str>) -> Said {
    let sheet = &s.playlists.sheet;
    let (art, detail) = match mode {
        Some(Mode::Edit(edit)) => {
            let target = &edit.target;
            let (art, _) = super::dialog::edit_head(s, target);
            (art, Some(target.title.clone()))
        }
        Some(Mode::Copy(copy)) => {
            let (art, line) = copy.head();
            (art, Some(line))
        }
        Some(Mode::Import(_)) if import_wait.is_some() => (None, import_wait.map(str::to_owned)),
        Some(Mode::Import(of)) => {
            let n = of.starts();
            let said = featherplay_core::trn!(
                "Starts with {} song" | "Starts with {} songs" % n,
                crate::stats::count(n as u64)
            );
            (None, Some(said))
        }
        _ => {
            let saving = matches!(mode, Some(Mode::SaveQueue));
            let detail = match mode {
                Some(Mode::SaveQueue) => {
                    s.player.as_deref().filter(|p| p.queue_savable()).map(|p| {
                        crate::queue::track_count(p.current.iter().chain(p.upcoming.iter()), true)
                    })
                }
                Some(Mode::Create(songs)) if !songs.is_empty() => {
                    Some(crate::queue::track_count(songs.iter(), true))
                }
                _ => (sheet.count > 0)
                    .then(|| trn!("Starts with {n} song" | "Starts with {n} songs" % sheet.count)),
            };
            let playing = s.current().filter(|_| saving);
            let art = playing.and_then(crate::art::track_url);
            let art = art.map(|url| url.into_owned());
            (art.or_else(|| sheet.art.clone()), detail)
        }
    };
    Said {
        art,
        list: match mode {
            Some(Mode::Edit(edit)) => Some(edit.target.id.clone()),
            _ => None,
        },
        detail,
        action,
        order: copy::asked(s).map(|copy| copy.order).unwrap_or_default(),
        status: editor::asked(s).and_then(|e| e.status(s)),
        note: copy::asked(s).map(copy::Copy::note),
        making: match mode {
            Some(Mode::Import(of)) => Some((of.clone(), of.covers(s))),
            _ => None,
        },
        leads: matches!(mode, Some(Mode::Create(songs)) if songs.is_empty()),
    }
}

fn description(
    s: &State,
    inside: f32,
    locked: bool,
    status: Option<El>,
    submit: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let label = s.tr("Description");
    let draft = if asked(s) {
        &s.playlists.description
    } else {
        &s.playlists.sheet.description
    };
    let revision = s.playlists.revision;
    const KEY: &str = "playlist-description";
    let field = rune::text_input(draft, Type::SecondLine.style())
        .key(KEY)
        .label(label.as_str())
        .w_full()
        .min_h(72.)
        .px(10.)
        .color(s.look.ink)
        .selection_style(s.look.selection())
        .reveal_caret_on_focus(true)
        .read_only(locked)
        .wrap_anywhere()
        .return_inserts_newline(true)
        .on_edit_opt(move |s: &mut State| {
            (revision == s.playlists.revision
                && editor::asked(s).is_some_and(|e| e.locked() == locked))
            .then_some(&mut s.playlists.description)
        })
        .on_submit(submit);
    // Keep the frame still while the lines follow the caret.
    let frame = col()
        .w(inside)
        .py(9.)
        .radius(crate::ui::tokens::radius::FIELD)
        .fill(s.look.field)
        .border(1., s.look.edge.unwrap_or(s.look.field_edge))
        .focus_ring_for(KEY, 2., 2., s.look.ink)
        .focus_ring_always()
        .child(rune::auto_grow(field, 4, 4).key("playlist-description-scroll"));
    col()
        .w(inside)
        .gap(8.)
        .child(say(&label, Type::Button, s.look.ink))
        .child(frame)
        .children(status)
}

// A failed read or save needs an explanation even when the fields scroll.
fn scrolled(
    asks: impl Iterator<Item = El>,
    (w, h): (f32, f32),
    long: f32,
    footer: f32,
    status: Option<El>,
) -> Vec<El> {
    let extra = if status.is_some() { 60. } else { 0. };
    let inside = el().size(w, long - footer).shrink_by(0.).children(asks);
    let list = crate::ui::scroll("playlist-questions")
        .scroll_fade(rune::ScrollFade::strength(24.))
        .absolute(0., 0.)
        .size(w, (h - footer - 12. - extra).max(1.))
        .child(inside);
    let mut parts = vec![crate::ui::parts::menu::guarded(list)];
    if let Some(status) = status {
        parts.push(status.absolute(PAD, h - footer - extra).w(w - 2. * PAD));
    }
    parts
}

fn privacy_question(s: &State, inside: f32) -> El {
    let revision = s.playlists.revision;
    let names = WHO.map(|(_, name)| s.tr(name));
    let privacy = if asked(s) {
        s.playlists.privacy
    } else {
        s.playlists.sheet.left.1
    };
    let question = Question {
        key: "playlist-privacy",
        prompt: s.tr("Who can see it"),
        detail: match privacy {
            PlaylistPrivacy::Private => s.tr("Only you."),
            PlaylistPrivacy::Unlisted => s.tr("Anyone with the link."),
            PlaylistPrivacy::Public => s.tr("Everyone."),
        },
        chosen: WHO.iter().position(|(who, _)| *who == privacy),
    };
    let pick = move |s: &mut State, i: usize| {
        if s.playlists.revision == revision {
            s.playlists.privacy = WHO[i].0;
        }
    };
    question.view(s, &names, inside, pick)
}

/// Over the whole window, which it dims.
pub(crate) fn view(s: &State, window: (f32, f32), bar_top: f32) -> Option<El> {
    let look = &s.look;
    let sheet = &s.playlists.sheet;
    let open = stands(s);
    let there = sheet.opening.at() != [0.; 2];
    sheet.built.set([open, sheet.opening.moving(), there]);
    sheet.followers.clear();
    if !open && !there {
        return None;
    }
    let w = dialog::wide(window.0);
    let inside = w - 2. * PAD;
    let mode = s.playlists.dialog.as_ref().map(|d| &d.mode);
    let action = match mode {
        Some(Mode::SaveQueue) => s.tr("Save"),
        Some(Mode::Copy(copy)) if copy.ready() == Ready::Again => s.tr("Try again"),
        Some(Mode::Copy(_)) => s.tr("Copy"),
        None => sheet.said.borrow().action.clone(),
        Some(Mode::Edit(edit)) => edit.action(s),
        _ => s.tr("Create"),
    };
    let cancel = s.tr("Cancel");
    // A translated answer can put Cancel on a second row. Both rows stay
    // outside the scrolling questions, including while the form closes.
    let extra = if dialog::answer_width(inside, [&cancel, &action]).is_none() {
        dialog::ANSWER + dialog::APART
    } else {
        0.
    };
    let footer = FOOT + extra;
    let copies = if sheet.copy { NEXT + NOTE } else { sheet.asks };
    let whole = if sheet.edit { 418. } else { 358. } + copies + extra;
    // Less air between its parts where the window is too low for all of it.
    let room_for = window.1 - chrome::BELOW - 8.;
    let less = (whole - room_for).clamp(0., AIR);
    // The questions scroll once that is not enough.
    let long = whole - less;
    let scrolls = long > room_for + 0.5;
    let h = if scrolls { room_for.max(200.) } else { long };
    let x = ((window.0 - w) * 0.5).round();
    // In the middle of what the bar leaves.
    let y = ((bar_top - h) * 0.5).round().max(chrome::BELOW);
    // For a question it only fades, where it is.
    let aside = sheet.aside || asked(s) && !open;
    let button = match &sheet.from {
        _ if aside => None,
        Some(Origin::Button(key)) => rune::memo::window_layout(key),
        Some(Origin::Place(place)) => Some(*place),
        None => None,
    };
    let reduced = s.wheel.reduced.get();
    let still = button.is_none() || reduced;
    // Turned round on its way out of the picker it has no button to end in.
    let lost = !open && matches!(sheet.from, Some(Origin::Place(_)));
    let from = button.map_or([0., 0., w, h], |[a, b, c, d]| [a - x, b - y, c, d]);
    let to = [0., 0., w, h];
    let shape =
        move |k: f32| -> [f32; 4] { std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k) };
    let now = sheet.opening.at();
    let rect = sheet.followers.live(&now, move |at| shape(at[0]));
    // At rest it is a button, which it lies over. Without one it dissolves, and
    // with reduced motion it is there or gone at once.
    let there = move |at: &[f32; 2]| match () {
        () if reduced => at[0],
        () if still => at[1],
        () if lost => at[1].min(20. * at[0]),
        () => 20. * at[0],
    };
    let there = sheet
        .followers
        .live(&now, move |at| there(at).clamp(LEAST, 1.));
    let shown = |part: El, ink: fn(f32, f32) -> f32| {
        let live = sheet.followers.live(&now, move |at| {
            let [_, _, w, h] = shape(at[0]);
            ink(w, h).clamp(LEAST, 1.)
        });
        part.live_opacity(&live)
    };
    let hung = |part: El, place: fn(f32, f32) -> [f32; 2]| {
        let end = place(w, h);
        let live = sheet.followers.live(&now, move |at| {
            let [_, _, w, h] = shape(at[0]);
            let now = place(w, h);
            [now[0] - end[0], now[1] - end[1]]
        });
        part.live_offset(&live)
    };

    let import_wait = super::dialog::import_wait(s);
    let name = if sheet.edit {
        s.tr("Edit playlist")
    } else if sheet.copy {
        s.tr("Copy to a new playlist")
    } else {
        s.tr("New playlist")
    };
    if mode.is_some() {
        sheet
            .said
            .replace(heading(s, mode, action, import_wait.as_deref()));
    }
    let Said {
        art,
        list,
        detail,
        action,
        order,
        note,
        status,
        making,
        leads,
    } = sheet.said.borrow().clone();
    let said_note = note.as_ref().map(|(_, line)| line.clone());
    let picture = match &making {
        Some((_, covers)) => crate::imports::mosaic(s, covers, 56., 5.),
        None => match &list {
            Some(list) => browse::sleeve(s, list, art.as_deref(), 56.),
            None => dialog::sleeve(s, art.as_deref(), 56.),
        },
    };
    let title = dialog::head(s, picture, &name, detail.as_deref())
        .absolute(PAD, PAD)
        .w(inside)
        .h(56.);
    // A translated heading must fit before any part of it is visible.
    let measure = |text: &str, style: Type| parts::slots::wide(text, style.style(), 0.);
    let letters = measure(&name, Type::Section).max(
        detail
            .as_deref()
            .map_or(0., |text| measure(text, Type::SecondLine)),
    );
    let fits = (PAD + 56. + 16. + letters + 4.).min(w - PAD + 4.);
    let visible = sheet.followers.live(&now, move |at| {
        let [_, _, width, height] = shape(at[0]);
        (room(width, fits, (fits + 40.).min(w)) * room(height, 80., 100.)).max(LEAST)
    });
    let title = title.live_opacity(&visible);

    let label = s.tr("Name");
    let empty = s.tr("Playlist name");
    let leaving = rune::TextEdit::new(sheet.left.0.as_str());
    let draft = if asked(s) {
        &s.playlists.draft
    } else {
        &leaving
    };
    let revision = s.playlists.revision;
    let submit = move |s: &mut State, tx: &mut Tx| {
        if s.playlists.revision == revision && !tx.key_repeat() && tx.press_clicks() <= 1 {
            s.playlists.sheet.pressed(tx);
            super::dialog::submit(s);
        }
    };
    let editor = editor::asked(s);
    let locked = editor.is_some_and(editor::Editor::locked);
    let bad = playlist_write::bad_name(&draft.text).map(|bad| match bad {
        BadName::Long => tr!("At most {} characters", playlist_write::NAME).to_owned(),
        BadName::Brackets => s.tr("Don't put > after <"),
    });
    let (wrong, wrong_name) = (bad.as_deref(), bad.is_some());
    let field = choice::field(
        look,
        Say::new("playlist-name", &label),
        draft,
        &empty,
        wrong,
    )
    .w(inside)
    .h(40.)
    .py(11.)
    .autofocus()
    .select_all_on_focus(true)
    // Also after a press: it is where the letters go.
    .focus_ring_always()
    .read_only(locked)
    .on_edit_opt(move |s: &mut State| {
        (revision == s.playlists.revision
            && asked(s)
            && locked == editor::asked(s).is_some_and(editor::Editor::locked))
        .then_some(&mut s.playlists.draft)
    })
    .on_submit(submit);
    let across = sheet
        .followers
        .live(&now, move |at| (shape(at[0])[2] - 2. * PAD).max(1.));
    let field = col()
        .absolute(PAD, FIELD - 26. - less * 0.4)
        .gap(8.)
        .w(inside)
        .child(
            row()
                .w_full()
                .gap(12.)
                .child(say(&label, Type::Button, look.ink))
                .children(wrong.map(|what| {
                    let what = say(what, Type::SecondLine, look.ink).role("status");
                    what.min_w(0.).shrink()
                })),
        )
        .child(field.live_width(&across));
    let text = if draft.text.is_empty() {
        &empty
    } else {
        &draft.text
    };
    let need = (measure(&label, Type::Button).max(measure(text, Type::SecondLine) + 24.)
        + PAD * 2.)
        .min(w - 12.);
    let field_ink = sheet.followers.live(&now, move |at| {
        let [_, _, width, height] = shape(at[0]);
        (room(width, need, (need + 28.).min(w))
            * room(height, 168., 188.)
            * room(width, fits, (fits + 40.).min(w)))
        .max(LEAST)
    });
    let field = field.live_opacity(&field_ink);

    let reduced = s.wheel.reduced.get();
    // A question shows once there is room for it above the buttons.
    let shows = |part: El, foot: f32| {
        let foot = (foot + footer).min(h - 24.);
        let full = w.min(320.);
        let fade = sheet.followers.live(&now, move |at| {
            let [_, _, width, height] = shape(at[0]);
            (room(height, foot, foot + 24.) * room(width, full - 60., full)).max(LEAST)
        });
        part.live_opacity(&fade)
    };
    let in_order = sheet.copy.then(|| {
        let names = ORDERS.map(|(_, name, _)| s.tr(name));
        let chosen = ORDERS.iter().position(|(one, ..)| *one == order);
        let question = Question {
            key: "playlist-order",
            prompt: s.tr("Order"),
            detail: s.tr(ORDERS[chosen.unwrap_or(0)].2),
            chosen,
        };
        let pick = move |s: &mut State, i: usize| {
            if s.playlists.revision == revision {
                copy::put_in_order(s, ORDERS[i].0);
            }
        };
        let top = CHOICE - less * 0.7;
        let order = question.view(s, &names, inside, pick);
        shows(order.absolute(PAD, top).w(inside), top + 84.)
    });
    let mut status_line = status.as_ref().map(|line| {
        parts::words(line, Type::SecondLine, look.ink2)
            .role("status")
            .max_lines(3)
            .help_when_truncated(line)
    });
    let details = if sheet.edit {
        let top = CHOICE - less * 0.7;
        let inline = if scrolls && locked {
            None
        } else {
            status_line.take()
        };
        let part = description(s, inside, locked, inline, submit);
        shows(part.absolute(PAD, top), top + 110.)
    } else {
        let next = if sheet.copy { NEXT } else { 0. };
        let top = CHOICE + next - less * 0.7;
        let who = privacy_question(s, inside);
        shows(who.absolute(PAD, top).w(inside), top + 84.)
    };
    let note = note.filter(|_| sheet.copy).map(|(glyph, line)| {
        let top = long - footer - NOTE - 10. + less * 0.3;
        let line = say(&line, Type::SecondLine, look.ink)
            .role("status")
            .min_w(0.)
            .help_when_truncated(&line);
        let line = row()
            .h(18.)
            .gap(10.)
            .center_y()
            .child(glyph.el(18., look.ink2))
            .child(line);
        let about = copy::asked(s)
            .and_then(|copy| copy.help(s))
            .unwrap_or_else(|| {
                let about = s.tr(
                    "Makes a new playlist of your own. It won't follow changes to the original.",
                );
                parts::words(&about, Type::SecondLine, look.ink2).max_lines(2)
            });
        let note = col().absolute(PAD, top).w(inside).gap(10.);
        shows(note.child(line).child(about), top + 64.)
    });

    let import = making.filter(|_| sheet.asks > ASKS).map(|(of, _)| {
        let top = long - footer - sheet.asks + ASKS - 16. + less * 0.3;
        let asks = of.view(s, inside).absolute(PAD, top);
        shows(asks, top + of.high() - 24.)
    });

    let empty = draft.text.trim().is_empty();
    let mut submit_label = Say::new("playlist-submit", &action);
    let waits =
        import_wait.is_some() || copy::asked(s).is_some_and(|copy| copy.ready() == Ready::Waits);
    let why = match (bad, &said_note) {
        _ if empty => s.tr("Enter a playlist name."),
        (Some(bad), _) => bad,
        (None, Some(note)) => note.clone(),
        _ if editor.is_some() => status.unwrap_or_else(|| s.tr("No changes to save.")),
        _ => import_wait.unwrap_or_default(),
    };
    let stuck =
        editor.is_some_and(|e| e.disabled(s)) || (!locked && (empty || wrong_name || waits));
    if stuck {
        submit_label = submit_label.can(if editor.is_some_and(editor::Editor::busy) {
            parts::Can::Busy
        } else {
            parts::Can::No(&why)
        });
    }
    let back = dialog::answer(s, "playlist-cancel", &cancel, false)
        .disabled(editor.is_some_and(editor::Editor::saving))
        .on_entry(move |s, tx| {
            if s.playlists.revision == revision {
                s.playlists.sheet.pressed(tx);
                crate::menus::close(s);
            }
        });
    let main = dialog::submit(s, submit_label, true)
        .disabled(stuck)
        .on_entry(submit);
    // Whoever looks for it finds it in Library as well, where there is no room for it here.
    let elsewhere = s.tr("Import playlists…");
    let wide = |name: &str| (measure(name, Type::Button) + 32.).max(84.);
    let room_left = inside - wide(&cancel) - wide(&action) - 10. - wide(&elsewhere);
    let leads = leads && room_left >= 0.;
    let buttons = if leads {
        row().justify_end().gap(10.).child(back).child(main)
    } else {
        dialog::answers(inside, [(&cancel, back), (&action, main)]).pt(0.)
    };
    let buttons = hung(buttons.absolute(PAD, h - footer).w(inside), |w, h| [w, h]);
    let buttons = shown(buttons, |_, h| room(h, 224., 250.));
    let leads = leads.then(|| {
        let button = dialog::leave(s, "playlist-import", &elsewhere)
            .ml(-14.)
            .on_entry(move |s, _| {
                if s.playlists.revision == revision {
                    crate::menus::close(s);
                    crate::imports::open(s);
                }
            });
        let button = row().absolute(PAD, h - footer).child(button);
        shown(hung(button, |_, h| [0., h]), |_, h| room(h, 224., 250.))
    });

    let plus = (!still).then(|| {
        // The sign of the button it came out of.
        let sign = if sheet.copy { Glyph::More } else { Glyph::Plus };
        let plus = sign.el(20., look.ink2);
        let plus = el().absolute(w * 0.5 - 10., h * 0.5 - 10.).child(plus);
        let plus_ink = sheet.followers.live(&now, move |at| {
            let width = shape(at[0])[2];
            (1. - room(width, fits - 24., fits + 12.)).max(LEAST)
        });
        hung(plus, |w, h| [w * 0.5, h * 0.5])
            .live_opacity(&plus_ink)
            .inert()
            .a11y_hidden()
    });
    let all = |el: El| el.absolute(0., 0.).size(w, h);
    let asks = [
        Some(title),
        Some(field),
        in_order,
        Some(details),
        note,
        import,
    ];
    let asks = asks.into_iter().flatten();
    let asks = if scrolls {
        scrolled(asks, (w, h), long, footer, status_line)
    } else {
        asks.collect()
    };
    let ground = all(dialog::ground(s, "playlist-ground"));
    let surface = el()
        .key("playlist-sheet")
        .role("dialog")
        .label(name.as_str())
        .absolute(x, y)
        .size(w, h)
        // Each by itself, or the glass finds nothing behind it.
        .child(ground.live_rect(&rect).live_opacity(&there))
        .child(
            all(el())
                .clip_rounded(CORNER)
                .live_rect(&rect)
                .live_opacity(&there)
                .children(plus)
                .children(asks)
                .child(buttons)
                .children(leads),
        );
    let (scrim, shaded) = (look.scrim, sheet.shaded);
    let dim = sheet.followers.live(&now, move |at| {
        let ink = at[usize::from(!reduced)];
        // The page would light up between the picker's shade and this one.
        let part = match (shaded, open) {
            (true, true) => 0.6 + 0.4 * ink,
            (true, false) => (0.6 + 0.4 * ink).min(3. * ink),
            _ => ink,
        };
        scrim.alpha(scrim.a * part)
    });
    // Another one once it leaves, so that the focus goes back at once.
    let over = |el: El| el.absolute(0., 0.).size(window.0, window.1);
    let shade = motion::filled(over(el()), &dim);
    if !open {
        // The page has the presses again, but for a second one in the same place.
        let again = sheet.closed.map(|[x, y]| {
            let near = 2. * pop::APART;
            el().key("playlist-again")
                .absolute(x - pop::APART, y - pop::APART)
                .size(near, near)
                .a11y_hidden()
                .on_press(|_: &mut State| ())
        });
        let layer = over(col()).key("playlist-leaving");
        return Some(
            layer
                .child(shade.inert())
                .child(surface.inert())
                .children(again),
        );
    }
    let layer = over(col())
        .key("playlist-layer")
        // Not with the second click on the button it came out of.
        .child(shade.hit().on_entry(move |s, tx| {
            if s.playlists.revision == revision
                && editor::asked(s).map_or_else(
                    || s.playlists.draft.text == s.playlists.sheet.initial,
                    |e| !e.dirty(&s.playlists) && !e.saving(),
                )
            {
                s.playlists.sheet.pressed(tx);
                crate::menus::close(s);
            }
        }))
        // Or a press beside its buttons would reach the scrim.
        .on_mount(|s: &mut State, _| s.presses.opened())
        .child(surface.hit().on_press(|_: &mut State| ()))
        .modal(true, |s: &mut State| {
            if !editor::asked(s).is_some_and(editor::Editor::saving) {
                crate::menus::close(s);
            }
        });
    Some(match &sheet.back {
        Some(back) => layer.focus_return(back),
        None => layer,
    })
}

/// One question with a few answers, and what the chosen one means.
struct Question {
    key: &'static str,
    prompt: String,
    detail: String,
    chosen: Option<usize>,
}

impl Question {
    fn view(
        &self,
        s: &State,
        names: &[String],
        inside: f32,
        pick: impl Fn(&mut State, usize) + Copy + 'static,
    ) -> El {
        let look = &s.look;
        let words: Vec<_> = names.iter().map(String::as_str).collect();
        let of = choice::Answers {
            label: &self.prompt,
            key: self.key,
            names: &words,
            keys: &|i| format!("{}-{i}", self.key),
            chosen: self.chosen,
            room: choice::Room::All(inside),
            can: parts::Can::Yes,
        };
        let answers = choice::answers(s, &of, move |s, tx, i| {
            if parts::pop::meant(s, tx) {
                pick(s, i);
            }
        });
        col()
            .gap(8.)
            .child(say(&self.prompt, Type::Button, look.ink))
            .child(answers)
            .child(parts::words(&self.detail, Type::SecondLine, look.ink2))
    }
}

/// Without the frames that a click plays.
#[cfg(all(test, feature = "probe"))]
fn press(rt: &mut rune::Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn it_grows_out_of_its_button_and_turns_round_where_it_is() {
    use crate::ui::tokens::width::DIALOG as WIDE;
    use featherplay_store::ReduceMotion;
    use rune::{Env, Key, Runtime, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("library", true).unwrap();
    s.settings.reduce_motion = ReduceMotion::Off;
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    for _ in 0..12 {
        rt.frame(1. / 60.);
    }
    let wide = |rt: &Runtime<State>| rt.presented("playlist-ground").map_or(0., |(r, _)| r[2]);
    let button = rt.presented("sidebar-create").unwrap().0;
    press(&mut rt, "sidebar-create");
    let mut last = 0.;
    for n in 0..5 {
        rt.frame(1. / 60.);
        let now = wide(&rt);
        assert!(now >= last && now < WIDE, "{now} after {last}");
        assert!(n > 0 || now < 3. * button[2], "it began {now} wide");
        last = now;
    }
    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
    rt.frame(1. / 240.);
    let turned = wide(&rt);
    assert!((turned - last).abs() < 60., "from {last} to {turned}");
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    assert!(rt.find("playlist-ground").is_none(), "it stays");

    // By keyboard the focus goes back to the button.
    rt.update(|_, tx| tx.focus("sidebar-create", true));
    for key in [Key::Enter, Key::Escape] {
        rt.key(key.clone().into());
        rt.key_up(key.into());
        rt.frame(0.5);
        rt.frame(0.5);
    }
    let on = rt.elements().into_iter().find(|e| e.focused);
    assert_eq!(on.and_then(|e| e.key).as_deref(), Some("sidebar-create"));

    assert!(rt.find("playlist-sheet").is_none(), "it stays, unseen");

    // The name and who can see it are asked for, and nothing goes without one.
    // The second click of two does not close it again.
    let (x, y) = rt.find("sidebar-create").unwrap();
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
    }
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    assert_eq!(wide(&rt), WIDE);
    let [x, y, w, _] = rt.presented("playlist-ground").unwrap().0;
    rt.pointer_down(x + w - 60., y + 30.);
    rt.pointer_up(x + w - 60., y + 30.);
    rt.frame(1.);
    assert!(asked(&rt.state), "a press on the surface closed it");
    rt.click("playlist-privacy-1");
    assert_eq!(rt.state.playlists.privacy, PlaylistPrivacy::Unlisted);
    rt.click("playlist-submit");
    assert!(asked(&rt.state), "it went without a name");
    rt.update(|s, _| s.playlists.draft = rune::TextEdit::new("Keep this draft"));
    rt.frame(0.);
    rt.pointer_down(60., 250.);
    rt.pointer_up(60., 250.);
    rt.frame(0.);
    assert!(asked(&rt.state), "a press outside lost the draft");

    // It leaves, and the page has the presses again at once.
    press(&mut rt, "playlist-cancel");
    rt.frame(1. / 60.);
    assert!(!asked(&rt.state) && rt.find("playlist-ground").is_some());
    press(&mut rt, "home");
    rt.frame(0.);
    assert_eq!(rt.state.page, crate::Page::Home, "the page lost a press");
}

/// The button of the picker goes with that, so it ends in what the picker was
/// opened from, and the focus goes there too.
#[cfg(all(test, feature = "probe"))]
#[test]
fn out_of_the_picker_it_goes_back_to_what_opened_that() {
    use featherplay_store::ReduceMotion;
    use rune::{Env, Key, Runtime, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("long-playlist", true).unwrap();
    s.settings.reduce_motion = ReduceMotion::Off;
    let mut rt = crate::shell::app(s).headless_runtime((1100., 800.), Env::new(true, 1.));
    let play = |rt: &mut Runtime<State>, n: usize| {
        for _ in 0..n {
            rt.frame(1. / 60.);
        }
    };
    let ground = |rt: &Runtime<State>| rt.presented("playlist-ground").map(|(r, _)| r);
    let near = |a: [f32; 4], b: [f32; 4]| {
        let middle = |r: [f32; 4]| [r[0] + r[2] * 0.5, r[1] + r[3] * 0.5];
        let (a, b) = (middle(a), middle(b));
        (a[0] - b[0]).hypot(a[1] - b[1])
    };
    let escape = |rt: &mut Runtime<State>| {
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
    };
    play(&mut rt, 12);
    // An earlier one, from another button.
    press(&mut rt, "sidebar-create");
    play(&mut rt, 40);
    escape(&mut rt);
    play(&mut rt, 40);

    const OPENER: &str = "browse-add-0-1";
    let opener = rt.presented(OPENER).unwrap().0;
    press(&mut rt, OPENER);
    play(&mut rt, 20);
    let button = rt.presented("destination-new").unwrap().0;
    press(&mut rt, "destination-new");
    play(&mut rt, 1);
    let first = ground(&rt).unwrap();
    assert!(near(first, button) < 60., "{first:?} came from {button:?}");
    play(&mut rt, 60);
    let open = ground(&rt).unwrap();
    escape(&mut rt);
    let mut last = open;
    for _ in 0..60 {
        play(&mut rt, 1);
        let Some(now) = ground(&rt) else { break };
        last = now;
    }
    assert!(near(last, opener) < 40., "{last:?} went to {opener:?}");
    assert!(ground(&rt).is_none(), "it stays");
    let on = rt.elements().into_iter().find(|e| e.focused);
    assert_eq!(on.and_then(|e| e.key).as_deref(), Some(OPENER));

    // The second click on Cancel does not pick the song below it.
    press(&mut rt, "sidebar-create");
    play(&mut rt, 40);
    let (x, y) = rt.find("playlist-cancel").unwrap();
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
    }
    assert!(!asked(&rt.state) && ground(&rt).is_some());
    let picked = |rt: &Runtime<State>| (0..12).find(|i| super::selected(&rt.state, *i));
    assert_eq!(picked(&rt), None);
    play(&mut rt, 60);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    play(&mut rt, 1);
    assert!(picked(&rt).is_some(), "there is no song below it");
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn retrying_a_copy_keeps_both_answers_inside_the_sheet_at_full_zoom() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-playlist", true).unwrap();
    assert!(featherplay_core::i18n::select("pt-BR"));
    super::preview(&mut s, "copy", "failed").unwrap();
    let mut rt = crate::probe::reduced(s, (320., 400.));
    rt.step_headless(0.1);
    let [_, y, _, h] = rt.presented("playlist-sheet").unwrap().0;
    for key in ["playlist-submit", "playlist-cancel"] {
        let [_, top, _, high] = rt.presented(key).unwrap().0;
        assert!(
            top >= y && top + high <= y + h,
            "{key} at {top} in {y} + {h}"
        );
    }
    rt.click("playlist-cancel");
    assert!(rt.state.playlists.dialog.is_none());
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_narrow_form_finishes_fading_in_the_privacy_choices() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-library", true).unwrap();
    super::preview(&mut s, "make", "").unwrap();
    let mut rt = crate::probe::reduced(s, (320., 400.));
    rt.step_headless(0.1);
    let ink = rt.presented("playlist-privacy-0").unwrap().1;
    assert!(ink > 0.99, "{ink}");
}

/// The page never shows alone while a question takes its place or gives it back.
#[cfg(all(test, feature = "probe"))]
#[test]
fn a_question_takes_its_place_without_a_gap() {
    use featherplay_store::{ReduceMotion, Renderer};
    use rune::{Env, Key, RenderTier, RendererKind, Runtime, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let seen = |rt: &Runtime<State>, key: &str| {
        let all = rt.elements().into_iter();
        // What leaves is a picture of its own.
        let of = all.filter(|e| {
            let name = e.key.as_deref();
            name.is_some_and(|name| name.strip_suffix("-leaves").unwrap_or(name) == key)
        });
        of.map(|e| e.opacity * e.layer_opacity).fold(0., f32::max)
    };
    for glass in [true, false] {
        let mut s = crate::probe::start("library", true).unwrap();
        s.settings.reduce_motion = ReduceMotion::Off;
        s.settings.renderer = Renderer::Gpu;
        s.settings.frosted_glass = glass;
        let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
        rt.set_renderer_kind(RendererKind::Gpu);
        rt.set_render_tier(Some(RenderTier::HardwareGpu));
        rt.frame(0.);
        crate::probe::ceilings::settle(&mut rt);
        rt.click("sidebar-create");
        (0..40).for_each(|_| _ = rt.frame(1. / 60.));
        rt.click("playlist-privacy-1");
        rt.update(|s, _| s.playlists.draft = rune::TextEdit::new("Keep this draft"));
        rt.frame(0.);
        let covers = |rt: &mut Runtime<State>| -> Vec<[f32; 2]> {
            let of = |rt: &Runtime<State>| ["playlist-ground", "confirm-quit"].map(|k| seen(rt, k));
            (0..30)
                .map(|_| {
                    rt.frame(1. / 60.);
                    of(rt)
                })
                .collect()
        };
        rt.update(|s, _| s.confirm_close = true);
        let comes = covers(&mut rt);
        assert_eq!(comes.last(), Some(&[0., 1.]), "{glass}");
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
        let goes = covers(&mut rt);
        assert_eq!(goes.last(), Some(&[1., 0.]), "{glass}");
        // The way back is over in three frames.
        for (way, most) in [(&comes, 0.25), (&goes, 0.5)] {
            for [sheet, question] in way {
                let page = (1. - sheet) * (1. - question);
                assert!(page < most, "{glass}: {way:.2?}");
            }
        }
        assert_eq!(rt.state.playlists.draft.text, "Keep this draft");
        assert_eq!(rt.presented_focus_key(), Some("playlist-name"));
        assert_eq!(rt.state.playlists.privacy, PlaylistPrivacy::Unlisted);
    }
}
