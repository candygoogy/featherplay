//! The main window keeps navigation, overlays and keyboard routing in one place.
mod leaving;
mod rise;
mod sheet;
mod sidebar;
pub(crate) use leaving::{Leaving, poll as poll_leaving};
pub(crate) use rise::{Rise, poll as poll_rise};
pub(crate) use sidebar::{
    Fold, ROW, ShelfMotion, Sidebar, SidebarRows, TRAVEL, close as close_sidebar,
    leave as leave_sidebar, open as open_sidebar, poll as poll_sidebar, under,
};

use crate::ui::parts::{self, Say, dialog, pop::Entry, words};
use crate::ui::size::{self, Class, FADE};
use crate::ui::tokens::Type;
use crate::ui::{Icon, body, icon_button, title};
use crate::{
    Page, State, account, browse, chrome, controls, desktop, home, lyrics, menus, mini,
    preferences, rooms, search, stats, ui,
};
use featherplay_controller::controller::{AccountAction, Action, Change};
use featherplay_store::CloseAction;
use rune::{App, AppSpec, CloseResponse, Color, Cx, El, Key, KeyEvent, Mods, Tx, col, el, row};

pub(crate) fn app(state: State) -> App<State> {
    let spec = AppSpec::<State> {
        min_size: Some(size::least(state.settings.zoom)),
        fonts: ui::FONTS,
        families: ui::FAMILIES,
        setup: Some(|s, wake| {
            let _ = s.waker.set(wake);
            (s.wake())();
        }),
        poll: Some(|s, _, tx| s.poll(tx)),
        on_key: Some(key),
        ..AppSpec::without_init("featherplay", (1280., 800.), view)
    };
    #[cfg(target_os = "linux")]
    let integrated = !state.settings.system_title_bar;
    let app = crate::wheel::configure(App::new(spec), state)
        .on_key_capture(|s, _, tx| {
            s.scene.touched.set(true);
            preferences::announcement::input(s, tx);
            false
        })
        .on_close_request(close)
        .on_quit(|s, _| s.on_quit());
    #[cfg(target_os = "linux")]
    if integrated {
        return app.titlebar(chrome::title_bar());
    }
    app
}

impl State {
    // The question belongs to what was playing when the window was closed.
    pub(crate) fn ask_close(&mut self) {
        self.confirm_close = true;
        self.remember_close = true;
        self.close_song = self
            .player
            .as_ref()
            .filter(|p| p.audible && p.playing && !p.loading)
            .and_then(|p| p.current.clone())
            .map(Box::new);
    }

    fn dismiss_close(&mut self) {
        self.confirm_close = false;
        self.close_song = None;
    }
}

fn close(s: &mut State, tx: &mut Tx) -> CloseResponse {
    let leaves = s.leaving.take();
    if s.ready() && !s.quit && desktop::can_hide(s) {
        let action = s.settings.close_action;
        match action {
            CloseAction::Ask => {
                #[cfg(all(windows, not(feature = "probe")))]
                desktop::show_for_close(s);
                if !s.confirm_close {
                    s.ask_close();
                    // A window close comes through Rune as an external update.
                    if !s.wheel.reduced.get() {
                        tx.animated();
                    }
                    // Enter there loses nothing: the music goes on.
                    tx.focus_when_shown("hide", tx.focus_visible());
                }
                return CloseResponse::Defer;
            }
            // It is on its way there, once the question has gone.
            CloseAction::Tray if leaves.is_some() => {
                s.leaving = leaves;
                return CloseResponse::Defer;
            }
            CloseAction::Tray if desktop::to_tray(s) => return CloseResponse::Defer,
            _ => {}
        }
    }
    // The last move may not have been told yet, and a closed window has no place.
    #[cfg(not(feature = "probe"))]
    crate::placement::flush(s);
    CloseResponse::Close
}

// The panel gets Space before Rune presses the focused button. Leave it to
// Rune when the keyboard outline is on such a control, in either window.
pub(crate) fn space_plays(event: &KeyEvent, tx: &Tx) -> bool {
    matches!(&event.key, Key::Text(k) if k == " ")
        && event.mods.is_empty()
        && !tx.text_focused()
        && !(tx.focus_visible() && tx.has_key_context(crate::ui::SPACE_PRESSES))
}

fn playback_space(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !space_plays(event, tx)
        || s.info.is_some()
        || s.messages.inside()
        || tx.focused().is_some_and(|key| key.starts_with("picked-"))
        || s.asking()
        || menus::visible(s)
        || controls::busy(s)
        || account::pending(s)
    {
        return false;
    }
    if tx.key_repeat() {
    } else if crate::imports::bar(s).is_some() {
        crate::imports::listened(s);
    } else if s.current().is_some() {
        s.send(Action::Toggle);
    }
    true
}

pub(crate) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    s.scene.touched.set(true);
    // The focused list or card has had first refusal. A link or button
    // beside it must not page the window through a short popup.
    if matches!(
        event.key,
        Key::Home | Key::End | Key::PageUp | Key::PageDown
    ) && tx.has_key_context(parts::float::POPUP)
    {
        return true;
    }
    // Let the dialog take page keys and Space, even over Settings.
    if s.info.is_some() {
        return false;
    }
    if !tx.text_focused()
        && matches!(
            event.key,
            Key::Home | Key::End | Key::PageUp | Key::PageDown
        )
    {
        s.wheel.stop();
        if s.page == Page::Settings
            && !s.asking()
            && !menus::visible(s)
            && !controls::busy(s)
            && !s.sidebar.open
            && !s.queue_visible()
            && preferences::page_key(s, event, tx)
        {
            return true;
        }
        preferences::interrupt(s);
    }
    let handled = dispatch_key(s, event, tx);
    s.rise.keyboard(tx.key_repeat());
    crate::scene::key(s, tx);
    handled
}

// Rune reports the physical primary key alongside cmd. is_command also
// accepts chords with Alt or the other platform modifier held.
fn extra_modifiers(event: &KeyEvent) -> bool {
    event.mods.alt
        || if cfg!(target_os = "macos") {
            event.mods.ctrl
        } else {
            event.mods.logo
        }
}

/// Escape, or the keys that close any window. A small window gets those as they
/// are, and does the same for both.
pub(crate) fn leaves(event: &KeyEvent) -> bool {
    event.key == Key::Escape || event.key == Key::Function(4) && event.mods == Mods::ALT
}

/// The primary modifier alone. A letter can carry it in the key itself.
pub(crate) fn primary(event: &KeyEvent) -> bool {
    (event.mods.cmd || matches!(event.key, Key::Command(_)))
        && !event.mods.shift
        && !extra_modifiers(event)
}

pub(crate) fn mini_shortcut(event: &KeyEvent) -> bool {
    primary(event) && event.is_command('m')
}

fn dispatch_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.mods.cmd || event.mods.alt || event.key == Key::Escape {
        tx.instant();
    }
    // Shift can be part of typing '/' on some layouts.
    let shortcuts = !extra_modifiers(event)
        && (event.is_command('/') || (event.mods.shift && event.is_command('?')));
    if shortcuts && s.menus.shortcuts {
        if !tx.key_repeat() {
            menus::close(s);
        }
        return true;
    }
    if event.key == Key::Escape && controls::let_go(s, tx) {
        return true;
    }
    if !s.ready() || s.asking() || menus::visible(s) || controls::busy(s) {
        return false;
    }
    if event.key == Key::Escape && crate::queue::comments::compose::escape(s, tx) {
        return true;
    }
    if account::pending(s) {
        if event.key == Key::Escape {
            account::use_default(s);
            return true;
        }
        return false;
    }
    if lyrics::immersive_key(s, event, tx) || crate::appearance::zoom_key(s, event, tx) {
        return true;
    }
    let command = primary(event);
    let find = command && event.is_command('f');
    let search = find || command && event.is_command('k');
    if s.sidebar.open {
        if event.key == Key::Escape {
            sidebar::close(s);
            return true;
        }
        if search {
            sidebar::close(s);
        }
    }
    if find {
        // Either field is out from under the sheet.
        s.hide_compact_queue();
        if s.library_live() && browse::can_find(s) {
            search::dismiss(s);
            browse::open_find(s);
            tx.focus("browse-find", false);
            return true;
        }
    }
    if search {
        search::focus(s, tx);
        return true;
    }
    if preferences::numbered(s, event, tx) || crate::imports::key(s, event, tx) {
        return true;
    }
    if tx.text_focused() {
        return false;
    }
    if command
        && event.is_command('z')
        && ((!tx.key_repeat() && crate::folders::undo_key(s)) || crate::messages::undo(s, tx))
    {
        return true;
    }
    if shortcuts && !tx.key_repeat() {
        search::dismiss(s);
        s.menus.shortcuts = true;
        return true;
    }
    if event.mods.shift && event.is_command('l') && !extra_modifiers(event) {
        if !tx.key_repeat() && lyrics::desktop_offered(s) {
            lyrics::edit_desktop(s, |d| d.on = !d.on);
        }
        return true;
    }
    if event.mods.shift {
        return false;
    }
    if !tx.key_repeat()
        && (browse::pick_key(s, event, tx)
            || crate::playlists::selection_key(s, event)
            || crate::playlists::move_key(s, event, tx))
    {
        return true;
    }
    if command && event.is_command('b') {
        if !tx.key_repeat() && !s.page.is_stage() {
            sidebar::toggle(s);
        }
        return true;
    }
    if mini_shortcut(event) {
        if !tx.key_repeat() {
            mini::toggle(s);
        }
        return true;
    }
    #[cfg(target_os = "linux")]
    if command && event.is_command('q') {
        if !tx.key_repeat() {
            s.quit();
        }
        return true;
    }
    if command && event.is_command('l') && s.settings.lyrics {
        if !tx.key_repeat() {
            lyrics::from_bar(s);
        }
        return true;
    }
    if command
        && let Some(player) = &s.player
        && player.current.is_some()
    {
        let action = match event.key {
            Key::Command('r') => Some(Action::SetRepeat(
                player.repeat.next_for(player.live().is_some()),
            )),
            Key::Command('s') => Some(Action::SetShuffle(!player.shuffle)),
            Key::Left => Some(Action::Previous),
            Key::Right => Some(Action::Next),
            _ => None,
        };
        if let Some(action) = action {
            if !tx.key_repeat() {
                s.send(action);
            }
            return true;
        }
    }
    match &event.key {
        // Transport buttons keep focus after a click. Leave arrows on other
        // controls to their sliders, lists and menus.
        Key::Up | Key::Down
            if event.mods.is_empty()
                && matches!(
                    tx.focused(),
                    None | Some("shuffle" | "previous" | "play" | "next" | "repeat")
                ) =>
        {
            controls::step_volume(s, if event.key == Key::Up { 1 } else { -1 });
        }
        Key::Escape if event.mods.is_empty() && !tx.key_repeat() => {
            // Whichever has the focus takes it first.
            let picks = tx.focus_within("queue-panel");
            if menus::close(s)
                || search::dismiss(s)
                || lyrics::back_from_full_screen(s)
                || picks && crate::queue::let_go(s)
                || preferences::escape(s, tx)
                || crate::queue::let_go(s)
            {
                return true;
            }
            s.escape();
        }
        Key::Left if event.mods == Mods::ALT => s.back(),
        Key::Right if event.mods == Mods::ALT => s.forward(),
        Key::Text(k) if k.eq_ignore_ascii_case("u") && event.mods.is_empty() => {
            if !tx.key_repeat() {
                s.toggle_queue_by(tx);
            }
        }
        Key::Text(_) => return playback_space(s, event, tx),
        Key::Left | Key::Right
            if tx.focused().is_none() && event.mods.is_empty() && s.current().is_some() =>
        {
            let delta = if event.key == Key::Left { -5000 } else { 5000 };
            s.seek_by(delta);
        }
        _ => return false,
    }
    true
}

fn content(
    s: &State,
    cx: &mut Cx<State>,
    column: &mut crate::stage::Column,
    height: f32,
    gutter: f32,
    under: f32,
) -> El {
    let width = column.width;
    match s.library() {
        Page::Home | Page::Explore | Page::History => home::view(s, cx, column, under),
        Page::Library | Page::Search | Page::List => browse::view(s, cx, column, gutter),
        Page::NowPlaying | Page::Lyrics => unreachable!("the song is not a page of the library"),
        Page::Room => rooms::view(s, cx, width),
        Page::Settings => preferences::view(s, cx, (width, height), gutter),
        Page::Account => account::view(s, cx, width, gutter),
        Page::Stats => stats::view(s, cx, column),
        Page::Import => crate::imports::view(s, cx, column, gutter),
    }
}

// The caption buttons can be on either side. Use the same coordinates for
// the fields, their popovers and the Windows non-client hit test.
struct Header {
    /// What the window's own buttons take there.
    left: f32,
    /// Where the first of its buttons over the page begins.
    lead: f32,
    /// Width of each navigation button and the gap between them.
    button: f32,
    gap: f32,
    /// The sidebar's button stands over the sidebar's icons, which leave it the room.
    apart: bool,
    /// Its parts over the page go with the sidebar's edge.
    rides: bool,
    field: f32,
    field_width: f32,
    field_end: f32,
    logo: Option<f32>,
    /// The name beside it.
    named: bool,
}

/// What stands beside the logo.
const WORDMARK: f32 = parts::navigation::WORD - parts::navigation::ICON;

/// From a labelled sidebar to the field, including the buttons before it.
const SEARCH_INSET: f32 = 176.;

impl Header {
    /// The logo and the name stand over the sidebar and everything else over the page,
    /// so the sidebar's edge runs between them, open and folded.
    fn layout(width: f32, edge: f32, side: &sidebar::Layout, (left, right): (f32, f32)) -> Self {
        let integrated = left + right > 0.;
        let end = (width - right - if integrated { 48. } else { 16. }).min(edge - 16.);
        // Left-hand window buttons already occupy the logo's place on the rail.
        let logo = integrated && left == 0. && end >= 512.;
        let top = side.top();
        let over = top > 0.;
        let named = logo && 158. <= top;
        let apart = over && !logo && left == 0.;
        let lead = if !over && integrated {
            // Before the rail appears, make room for its logo gradually.
            // A wordmark here would push Search away, then pull it back.
            let room = (end - left - search::MAX_WIDTH).clamp(0., sidebar::RAIL);
            left + 12. + room
        } else {
            top.max(left) + 12.
        };
        // Clear of the approved room action.
        let field = lead + if apart { 124. } else { SEARCH_INSET - 12. };
        // At 480 wide and 150% zoom only 182 points remain before Minimise.
        // Keep the search editable and give the four buttons equal shares.
        let (lead, button, gap, field) = if field + 72. > width - right - 4. {
            let lead = left + 4.;
            let button = ((width - right - lead - 80.) / 4.).floor().clamp(24., 36.);
            (lead, button, 0., lead + 4. * button + 4.)
        } else {
            (lead, 36., 4., field)
        };
        let limit = if side.short { 440. } else { search::MAX_WIDTH };
        // In a narrow window let Search borrow some of the drag space
        // before the caption, so a short query still fits beside Clear.
        let room = edge.min(width - right) - field;
        let minimum = (room - 24.).clamp(72., 144.);
        let field_width = (end - field).clamp(minimum, limit);
        // Share the caption's spare inset with the navigation buttons. As the
        // window widens, return to the start of the Settings column.
        let spare = room - field_width;
        let shift = ((spare - 8.) * 0.5).clamp(0., (1200. - width).max(0.));
        Self {
            left,
            lead,
            button,
            gap,
            apart,
            rides: over && !side.over(),
            field: field + shift,
            field_width,
            // In a very narrow window Back and the field share the space before Minimise.
            field_end: if side.rail == 0. {
                (width - right).min(edge) - 4.
            } else {
                end
            },
            // Over the sidebar's icons.
            logo: logo.then_some(12. + parts::navigation::ICON),
            named,
        }
    }

    /// The head of Settings instead, over the page alone.
    fn settings(&self, s: &State, side: &sidebar::Layout, width: f32, gutter: f32) -> El {
        let left = side.rail;
        let start = if left > 0. { 0. } else { self.left };
        let (head, mut spans) =
            preferences::head(s, (left, width), gutter.max(start + 12.), self.field_end);
        if left > 0. {
            // The way back to the music, at the top of the sections.
            spans.push((12., left - 24.));
        }
        chrome::hits(s, &spans);
        row()
            .key("preferences-top")
            .absolute(left, 0.)
            .size(width, chrome::HEIGHT)
            .paint_order(1)
            .window_drag()
            .child(head)
    }

    fn view(&self, s: &State, fold: &sidebar::Fold, width: f32, below: f32) -> El {
        let t = &s.theme;
        let mut bar = row()
            .key("page-header")
            .absolute(0., 0.)
            .w_full()
            .h(chrome::HEIGHT)
            .window_drag();
        if let Some(x) = self.logo {
            let brand = ui::brand(20.).key("header-brand").a11y_hidden();
            bar = bar.child(fold.icon(brand, x, 14.));
            // It is still there as the sidebar folds, and there already as that opens.
            if fold.labelled() && (self.named || self.rides) {
                let name = title(t, "featherplay", 14.)
                    .key("wordmark")
                    .absolute(x + WORDMARK, 13.);
                bar = bar.child(fold.fade().on(name));
            }
        }
        let toggle = if s.sidebar.expandable(s) {
            s.tr("Expand sidebar")
        } else {
            s.tr("Collapse sidebar")
        };
        let toggle = home::opens_sidebar(
            s,
            icon_button(t, "sidebar", &toggle, Icon::Sidebar, false)
                .size(self.button, 36.)
                .radius(18.)
                .help(t.tooltip(&s.tr("Ctrl+B")))
                .children(
                    (self.logo.is_none() && preferences::announcement::later(s)).then(|| {
                        el().absolute(26., 4.)
                            .size(7., 7.)
                            .radius(4.)
                            .fill(s.look.accent)
                            .a11y_hidden()
                    }),
                )
                .on_press(sidebar::toggle),
        );
        let (over, first) = if self.apart {
            (Some(toggle.absolute(18., 6.)), None)
        } else {
            (None, Some(toggle))
        };
        let buttons = row()
            .key("navigation")
            .absolute(self.lead, 6.)
            .gap(self.gap)
            .center_y()
            .children(first)
            .child(
                icon_button(t, "back", &s.tr("Back"), Icon::Back, false)
                    .size(self.button, 36.)
                    .radius(18.)
                    .disabled(!s.can_back())
                    .layer_opacity(if s.can_back() { 1. } else { 0.35 })
                    .on_press(State::back),
            )
            .child(
                icon_button(t, "forward", &s.tr("Forward"), Icon::Forward, false)
                    .size(self.button, 36.)
                    .radius(18.)
                    .disabled(!s.can_forward())
                    .layer_opacity(if s.can_forward() { 1. } else { 0.35 })
                    .on_press(State::forward),
            )
            .child(rooms::button(s).size(self.button, 36.).radius(18.));
        // A short editor shares the top of the wider sheet with navigation.
        let (x, room) = if self.field_width < 360. {
            (self.lead - 4., (width - self.lead).min(540.))
        } else {
            (self.field, self.field_width)
        };
        let input = search::kept_field(s, self.field_width);
        let sheet = search::kept_overlay(s, room, below);
        let count = if self.apart { 3. } else { 4. };
        let mut spans = vec![
            (self.lead, count * (self.button + self.gap) - self.gap),
            (self.field, self.field_width),
        ];
        // Live offsets move the controls between layouts. Keep their whole
        // path out of the title bar's drag area until the fold ends.
        if self.rides && fold.moves {
            for (x, w) in &mut spans {
                *x -= (1. - fold.fold) * TRAVEL;
                *w += TRAVEL;
            }
        }
        spans.extend(self.apart.then_some((18., 36.)));
        chrome::hits(s, &spans);
        let rides = |el: El| if self.rides { fold.beside(el) } else { el };
        bar.child(rides(sheet.absolute(x, search::TOP)))
            .children(over)
            .child(rides(buttons))
            .child(rides(input.absolute(self.field, search::TOP)))
    }
}

fn choose_close(s: &mut State, action: CloseAction) {
    // A tray can disappear while the question is open. Do not remember
    // an unavailable action or close the window instead.
    if action == CloseAction::Tray && !desktop::can_hide(s) || s.quit {
        return;
    }
    if s.remember_close {
        preferences::save(s, Change::CloseAction(action));
    }
    if action == CloseAction::Quit {
        // It goes with the window, which leaves the screen before all else ends.
        s.quit();
    } else {
        s.dismiss_close();
        leaving::to_tray(s);
    }
}

fn close_dialog(s: &State, (width, height): (f32, f32)) -> El {
    let look = &s.look;
    let tray = desktop::can_hide(s);
    let remember = s.tr("Remember my choice");
    let mark = el().size(18., 18.).radius(5.).shrink_by(0.).center();
    let mark = if s.remember_close {
        mark.fill(look.solid)
            .child(parts::Glyph::Check.el(16., look.on_solid))
    } else {
        mark.border(1.5, s.theme.dim)
    };
    let note = if !tray {
        s.tr("The tray is unavailable.")
    } else if s.remember_close {
        s.tr("You can change this later in Settings > General.")
    } else {
        s.tr("featherplay will ask again next time.")
    };
    // What it says belongs to the tick, and so does a press on it. Its ground
    // reaches further out than its words, which keep the edge of the title.
    let tick = parts::target(look, Say::new("remember-close", &remember), false)
        .role("checkbox")
        .radius(10.)
        .hover_fill(look.hover)
        .checked(s.remember_close)
        .description(note.as_str())
        .items_start()
        .gap(12.)
        .padding(8.)
        .mx(-8.)
        .my(-8.)
        .child(mark)
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(2.)
                .child(words(&remember, Type::SecondLine, look.ink))
                .child(words(&note, Type::SecondLine, look.ink2)),
        )
        .on_entry(|s, _| s.remember_close = !s.remember_close);
    let song = s.close_song.as_deref();
    let heading = match (tray, song) {
        (false, _) => s.tr("Close featherplay?"),
        (true, Some(_)) => s.tr("Keep listening?"),
        (true, None) => s.tr("Keep featherplay running?"),
    };
    let room = dialog::wide(width) - 2. * dialog::PAD;
    let cover_gap = 14.;
    let wrap = parts::slots::wide(&heading, Type::Section.style(), 0.) > room - 52. - cover_gap;
    let size = if wrap { 36. } else { 52. };
    let (cover, detail) = if let Some(track) = song {
        let title = track.display_title();
        let artist = controls::artists(track);
        let line = if artist.is_empty() {
            title.into_owned()
        } else {
            format!("{title} · {artist}")
        };
        (s.cover(track, size), line)
    } else {
        let line = if tray {
            s.tr("You can reopen it from the tray.")
        } else {
            s.tr("This will quit featherplay.")
        };
        (ui::brand(size), line)
    };
    let title = row()
        .w_full()
        .center_y()
        // A second line can put the heading's focus ring against the scroll clip.
        .pt(if wrap { 4. } else { 0. })
        .gap(cover_gap)
        .child(cover.a11y_hidden().shrink_by(0.))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(3.)
                .child(
                    dialog::title(s, &heading)
                        .key("close-heading")
                        .focusable(true)
                        .tab_index(-1)
                        .keyboard_focus_only()
                        .max_lines(2)
                        .help_when_truncated(&heading),
                )
                .child(
                    parts::say(&detail, Type::SecondLine, look.ink2)
                        .w_full()
                        .help_when_truncated(&detail),
                ),
        );
    let quit = s.tr("Close featherplay");
    let quits = dialog::answer(s, "quit", &quit, !tray)
        .description(s.tr("Quit featherplay"))
        .on_entry(|s, _| choose_close(s, CloseAction::Quit));
    let answers = if tray {
        let hide = if song.is_some() {
            s.tr("Keep playing in the tray")
        } else {
            s.tr("Hide in tray")
        };
        // A lost tray must not put Quit under the next press of Enter.
        let hides = dialog::answer(s, "hide", &hide, true)
            .on_unmount(|s: &mut State, tx| {
                if s.confirm_close
                    && !desktop::can_hide(s)
                    && tx.focused() != Some("remember-close")
                {
                    tx.focus("close-heading", tx.focus_visible());
                }
                tx.live_only();
            })
            .description(s.tr("Hide the window without changing playback"))
            .on_entry(|s, _| choose_close(s, CloseAction::Tray));
        dialog::answers(room, [(&quit, quits), (&hide, hides)])
    } else {
        dialog::answers(room, [(&quit, quits)])
    };
    // At twice the usual size two stacked answers can otherwise leave
    // only half the heading above the scroll fade.
    let low = height < 340.;
    let gap = if low { 12. } else { 20. };
    let foot = col().w_full().gap(gap).child(answers.pt(0.)).child(tick);
    let panel = dialog::question(s, "confirm-quit", &heading, width, [title], foot);
    if low { panel.py(12.).gap(gap) } else { panel }
}

/// Whether the page is about to get its ground or to leave it to the window's material. Half
/// of a ground is dark where the material is gone already, so it does not fade.
pub(crate) fn ground_turns(s: &State) -> bool {
    s.sidebar.bare.get() != crate::appearance::bare(s)
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    cx.focus_ring(2., 2., s.look.ink);
    s.art.begin_view();
    let window = crate::frosted::one(s, window(s, cx));
    let page = crate::scene::keep(s, window);
    #[cfg(all(target_os = "linux", not(feature = "probe")))]
    let page = crate::renderer::keep_frame(page, cx);
    ui::motion::still(page)
}

/// From the upper edge of the page to the first thing on it, for every page.
fn lead(s: &State) -> f32 {
    let class = s.class();
    match s.library() {
        Page::Library
        | Page::Explore
        | Page::History
        | Page::Stats
        | Page::Room
        | Page::Account
        | Page::Settings => class.title_lead(),
        Page::Home if home::titled(s) => class.title_lead(),
        Page::List if browse::titled(s) => class.title_lead(),
        Page::Import if crate::imports::titled(s) => class.title_lead(),
        _ => class.lead(),
    }
}

/// The sidebar, page and space for the header. Without a header the page
/// has the window to itself.
fn library(
    s: &State,
    cx: &mut Cx<State>,
    side: &sidebar::Layout,
    scene: &crate::scene::Frame,
    header: Option<&Header>,
    handle: Option<El>,
    bare: bool,
) -> El {
    let (width, height) = scene.size;
    let rail = side.rail;
    let available = (width - rail - scene.clear()).max(1.);
    let class = scene.layout.class;
    let settings = header.filter(|_| s.library() == Page::Settings);
    let shelf = s.library() == Page::Library;
    let gutter = class.inset();
    let room = (available - 2. * gutter).max(1.);
    let mut column =
        crate::stage::Column::new(room, scene, side.retreat, side.shelf_motion(s, scene));
    // Measure tiles once, before Up next and the sidebar divide the window.
    let closed = match class {
        Class::Narrow => 0.,
        Class::Medium => sidebar::RAIL,
        _ if s.settings.sidebar_collapsed => sidebar::RAIL,
        _ => sidebar::FULL,
    };
    let under = (scene.clear() - (closed - rail)).max(0.);
    let top = chrome::HEIGHT;
    let main_height = (height - top - class.page_end()).max(1.);
    s.sidebar.inline.clear();
    s.queue.page.clear();
    let slides = |el| crate::stage::slide(s, scene, side.retreat, el);
    // Keep a disappearing list beside its sheet for the entire slide.
    let leaving =
        side.rail == 0. && side.retreat > 0. && (scene.side().moving() || scene.next().moving());
    let fold = side.within(s);
    let over = || {
        let top = sidebar::head(s, &fold, side.over());
        if side.edge > 0. && !side.over() {
            sidebar::to_edge(&fold, top)
        } else {
            top.w(side.top())
        }
    };
    if shelf {
        s.browse.shelf.room.set(browse::Room {
            window: scene.size,
            width: column.width,
            rail: match class {
                Class::Narrow => 0.,
                Class::Medium | Class::Wide => sidebar::RAIL,
                Class::ExtraWide => sidebar::FULL,
            },
            right: class.song(width),
        });
    }
    // What a search finds is counted by the page and told by the sections.
    let clear = main_height + class.page_end() - class.foot();
    let mut inside = content(s, cx, &mut column, clear, gutter, under);
    let mut view = col().w_full().h_full();
    if let Some(header) = settings {
        view = view
            .child(slides(sheet::view(s, rail, scene.size)))
            .children(side.ways(s, height, leaving).map(slides))
            .child(slides(header.settings(s, side, available, gutter)))
            .child(el().h(top));
    } else if header.is_some() {
        view = view
            .child(slides(side.rides(s, sheet::view(s, rail, scene.size))))
            .child(over())
            .child(el().h(top));
    } else {
        view = view.children(handle);
    }
    let mut body = row().key("page-body").w_full().grow(1.).min_h(0.);
    if settings.is_some() {
        // Under a key of its own, or it goes on from the sidebar's ground.
        body = body.child(el().key("settings-rail").w(rail));
    } else if rail > 0. || leaving {
        body = body.child(slides(side.inline(s, height - chrome::HEIGHT, leaving)));
    }
    if header.is_some() {
        let picks: f32 = if crate::playlists::has_picks(s) {
            64.
        } else {
            0.
        };
        let list = crate::scene::list(s);
        let more = picks.max(s.wheel.card_rise);
        ui::past_bar(s, &mut inside, &list, more, Some(lead(s)));
    }
    let tall = if header.is_none() {
        height - class.foot()
    } else {
        main_height
    };
    let page = col()
        .key("page-content")
        .live_offset(&s.rise.translation)
        .live_opacity(&s.rise.opacity)
        .w(available)
        .h(tall)
        .shrink_by(0.)
        .px(gutter)
        .child(inside);
    let mut page = col()
        .key("page-end")
        .w(available + column.extra)
        .mr(-column.extra)
        .child(page);
    let mut ends = Vec::new();
    if header.is_none() {
        page = page.h(tall);
    } else {
        // It runs on under the bar and is gone where the bar ends, or above the bar
        // where the window's material is behind it and no glass shows it there.
        let short = bare && !s.frosted.get();
        let (less, fade) = if short {
            controls::page_stop(scene.size.0)
        } else {
            (0., FADE)
        };
        page = page.h(tall - less).clip_fade(0., 0., 0., fade);
        if !short {
            // The sidebar has the left end, where there is one.
            // The sheet keeps its edge.
            let left = if settings.is_none() && rail > 0. {
                rail + 1.
            } else {
                rail
            };
            let ground = (!bare).then_some(s.look.ground);
            let rides = |el| slides(side.rides(s, el));
            ends = controls::page_end(scene.size, (left, top), ground, rides);
        }
    }
    let page = crate::stage::beside(s, scene, column, page);
    let page = side.beside_inline(s, crate::scene::watch(page, 0));
    let shown = crate::stage::page_ends(s, scene, top, body.child(page));
    let mut over = col().key("page-over").w_full().grow(1.).min_h(0.);
    if bare && !ends.is_empty() {
        // They cut what is on one surface with them. Rune draws this on its own for being
        // less than whole, by less than a step of any colour, and the sheet stays whole.
        over = over.layer_opacity(0.999);
    }
    let page = view.child(over.child(shown).children(ends));
    let page = s.rise.visit.inks(page);
    // A cover on its way between two pages keeps its full strength.
    page.children(browse::flight::overlay(s))
}

fn window(s: &State, cx: &mut Cx<State>) -> El {
    let background = crate::appearance::view(s, cx);
    s.sidebar.bare.set(background.a == 0.);
    crate::frosted::begin(s, cx);
    s.wheel.reduced.set(cx.is_reduced_motion());
    let (width, height) = cx.window_size();
    let dark = cx.system_dark();
    let contrast = cx.system_contrast();
    if s.system_dark != dark || s.system_contrast != contrast {
        s.post().send(move |s| {
            s.system_dark = dark;
            s.system_contrast = contrast;
        });
    }
    #[cfg(feature = "probe")]
    if let Some(overlay) = crate::probe::surface(s, cx, width) {
        return overlay;
    }
    if !s.ready() {
        chrome::hits(s, &[]);
        return col()
            .w_full()
            .h_full()
            .center()
            .gap(12.)
            .fill(background)
            .child(ui::brand(48.))
            .child(body(&s.theme, &s.tr("Loading…")))
            .children(chrome::buttons(s, cx));
    }
    let choosing = account::pending(s);
    lyrics::window_mode(s, cx);
    let lines = !choosing && lyrics::immersive(s);
    let immersive = choosing || lines;
    let class = Class::of(width);
    let compact = class <= Class::Medium;
    s.queue_layout(compact);
    let measure_song = crate::song::sees(s, cx);
    let scene = crate::scene::Frame::new(s, cx, class, immersive, !choosing);
    let margins = chrome::margins(s, cx);
    let side = sidebar::Layout::new(s, class, &scene, immersive, margins);
    let header = Header::layout(width, width - scene.clear(), &side, margins);
    // The caption buttons need something to drag the window by.
    let handle = (margins != (0., 0.) || cx.chrome_insets().height > 0.)
        .then(|| row().key("handle").w_full().h(chrome::HEIGHT).window_drag());
    let root = col()
        .key("featherplay")
        .w_full()
        .h_full()
        .fill(if immersive || scene.covered() {
            background
        } else {
            under(s)
        })
        .on_key(playback_space)
        .children(s.wheel.finish_on_mount())
        .children(measure_song);
    let Color { r, g, b, a, .. } = background;
    let look = [margins.0, margins.1, r, g, b, a];
    let library = scene.library(s, look, || {
        let header = (!immersive).then_some(&header);
        library(
            s,
            cx,
            &side,
            &scene,
            header,
            handle.clone(),
            background.a == 0.,
        )
    });
    // Build this first so the song can set the title bar's hit regions
    // from the first frame it opens.
    let mut head = (!immersive && !scene.covered() && s.library() != Page::Settings).then(|| {
        let bar = header.view(s, &side.within(s), width, height - class.foot() - 54.);
        scene.library_layer(s.rise.visit.inks(bar))
    });
    if choosing {
        chrome::hits(s, &[]);
    }
    let next = (!immersive)
        .then(|| crate::stage::next(s, cx, &scene))
        .flatten();
    let song = (!choosing && scene.song_shown()).then(|| crate::song::view(s, cx, &scene, margins));
    let bar = !choosing && lyrics::controls_visible(s);
    let place = controls::outer((width, height));
    let bar_top = place[1];
    s.wheel.bar_top.set(if bar { bar_top } else { height });
    let room = crate::messages::Room::new((width, height), bar.then_some(place), scene.push());
    let mut card = (!choosing)
        .then(|| crate::messages::view(s, room))
        .flatten();
    let layers = crate::scene::Layers {
        library,
        drawer: (!immersive && !scene.covered())
            .then(|| side.drawer(s, width, height, &mut card))
            .flatten(),
        song,
        next,
        foot: (lines && !bar).then(|| controls::foot(s, cx)).flatten(),
        card,
        tools: bar.then(|| controls::popup(s, cx)).flatten(),
        bar: bar.then(|| {
            let lit = scene.song_shown().then(|| crate::song::lit(s, &scene));
            lyrics::controls_ink(s, controls::bar(s, cx, lit))
        }),
    };
    // Keep the editor under the same parent as its sheet opens and closes.
    // They share the top row with navigation, so raise the whole header.
    let raised = search::visible(s) && s.library_live();
    let root = if raised {
        root
    } else {
        root.children(head.take())
    };
    let mut root = scene.draw(root, layers);
    if lyrics::immersive(s) {
        root = lyrics::immersive_surface(s, root, width, height);
    }
    if let Some(selection) = crate::playlists::selection_bar(s, width, bar_top) {
        root = root.child(selection);
    }
    root = root.children(head);
    root = root.child(
        el().key("popup-host")
            .absolute(0., 0.)
            .w_full()
            .h_full()
            .overlay_target("home-popup"),
    );
    root = root.children(lyrics::chooser(s, (width, height)));
    let (popup, modal) = if s.confirm_close {
        (None, Some(close_dialog(s, (width, height))))
    } else if account::asks_out(s) {
        (None, Some(account::question(s, width)))
    } else if rooms::asks(s) {
        (None, Some(rooms::question(s, width)))
    } else if let Some(question) = preferences::package::question(s, width) {
        (None, Some(question))
    } else {
        let popup = menus::popup(s, (width, height));
        (popup, menus::panel(s, (width, height)))
    };
    if menus::popup_open(s) && popup.is_some() {
        chrome::hits(s, &[(0., width)]);
    }
    root = root.children(popup);
    // A question takes its place, and lies over it as it goes.
    let bar_top = s.wheel.bar_top.get();
    let mut sheet = crate::playlists::sheet::view(s, (width, height), bar_top);
    if s.asking() {
        root = root.children(sheet.take());
    }
    if let Some(dialog) = modal {
        chrome::hits(s, &[(0., width)]);
        let dismiss = |s: &mut State| {
            if s.confirm_close {
                s.dismiss_close();
            } else if account::asks_out(s) {
                account::stay(s);
            } else if rooms::asks(s) {
                rooms::leave_question(s);
            } else if preferences::package::asks(s) {
                preferences::package::leave(s);
            } else {
                menus::close(s);
            }
        };
        let layer = col()
            .key("dialog-layer")
            .absolute(0., 0.)
            .size(width, height)
            .fill(s.look.scrim)
            .hit()
            .on_entry(move |s, _| dismiss(s));
        let dialog = dialog
            .modal(true, dismiss)
            .hit()
            .on_press(|_: &mut State| ());
        // In the middle of what the bar leaves, as the playlist forms are.
        let bar = height - s.wheel.bar_top.get();
        let layer = chrome::below(layer, dialog, bar);
        root = root.children(ui::motion::over(layer, s.wheel.reduced.get()));
    }
    if let Some(sheet) = sheet {
        if crate::playlists::sheet::asked(s) {
            chrome::hits(s, &[(0., width)]);
        }
        root = root.child(sheet);
    }
    let root = root
        .children(chrome::buttons(s, cx))
        .child(ui::parts::pop::watch())
        .children(crate::imports::drop_layer(s, (width, height)));
    let root = crate::imports::drops(root);
    crate::wheel::anchor::root(root, s, width)
}
