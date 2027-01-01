//! Settings are read from the window's live copy. Resolve edits on dispatch so
//! repeated key presses between frames always see the previous accepted value.
//!
//! `table` lists them, `rows` says what each holds, `form` and `editor` are what
//! they are made with, `page` puts them on the screen, and `frame` has the ways
//! to the sections and the search.
mod about;
pub(crate) mod announcement;
mod aside;
pub(crate) use aside::song_light;
mod editor;
mod equalizer;
mod file;
mod filter;
mod form;
mod frame;
mod headphones;
pub(crate) mod package;
mod page;
mod playback;
pub(crate) mod recovery;
mod rows;
mod services;
mod startup_apps;
mod system;
mod table;
#[cfg(all(test, feature = "probe"))]
mod tests;
#[cfg(not(feature = "probe"))]
mod update;
mod window;

pub(crate) use form::close_list as close_dropdown;
pub(crate) use frame::{LISTED, Room, beside, escape, head, numbered, sections, seek};
pub(crate) use headphones::quiet_sound_update;
pub(crate) use page::{interrupt, list_key, page_key, poll, view, wheel};
#[cfg(all(test, feature = "probe"))]
pub(crate) use services::take_opened_link;
pub(crate) use services::{has_discord, open as open_link};
#[cfg(all(feature = "perf-harness", not(feature = "probe")))]
pub(crate) use update::{perf_about, perf_check, perf_restart};
#[cfg(not(feature = "probe"))]
pub(crate) use update::{shown, startup};
use window::reload_themes;
pub(crate) use window::{match_contrast, refresh_themes};

use featherplay_controller::controller::{AccountAction, Action, Change, UiEvent};
use std::cell::{Cell, RefCell};

use rune::{TextEdit, Tx};

use crate::State;
use crate::desktop::Got;
use crate::ui::motion::{Arrival, Followers, Trail};
use crate::ui::tint::{self, Tint};
use filter::Query;
use page::Aim;
use table::Tab;

#[derive(Default)]
pub(crate) struct Preferences {
    tab: Tab,
    pub(crate) announcement: announcement::Announcement,
    /// Where each section was left.
    places: [f32; table::COUNT],
    position: rune::ScrollPos,
    /// The row somebody was sent to, until the next press.
    landed: Option<&'static str>,
    /// Where to scroll next, and for how many frames more.
    aim: Option<(Aim, u8)>,
    seen: [bool; table::COUNT],
    search: TextEdit,
    /// The field of the search has the focus.
    finding: bool,
    pub(crate) room: Cell<Room>,
    /// The colours of the list and the search, and what they were made from.
    tint: RefCell<Option<(tint::Of, Tint)>>,
    /// The section that was opened last, on its way in.
    arrival: Arrival,
    /// What had the focus before a search.
    before: Option<String>,
    /// What had it before the layout changed.
    last: Option<String>,
    /// Whether the list of sections was there, and the room there was.
    stood: Option<(bool, frame::Room)>,
    /// What the search found in each section, and the first of it.
    counts: Cell<Option<[usize; table::COUNT]>>,
    first: Cell<Option<&'static str>>,
    /// Either row that uses the current output is in the page or its results.
    output_shown: Cell<bool>,
    /// Keep a search result in place after forgetting the matching model.
    keep_model: bool,
    drafts: editor::Drafts,
    file: file::Transfer,
    open: Option<Open>,
    /// One request from the press that opened the editor, until its first layout.
    opening_fields: bool,
    hearing: Option<editor::Keys>,
    misheard: Option<(editor::Keys, String)>,
    /// Another app has the key that was asked for last.
    others: bool,
    /// The keys that work in any app are let go of, so that they can be pressed.
    pub(crate) hushed: bool,
    /// Keys that another app has, for a look at that.
    #[cfg(feature = "probe")]
    pub(crate) taken: Vec<String>,
    dropdown: Option<&'static str>,
    /// The keyboard opened it: it is there at once.
    by_keys: bool,
    keys: Fold,
    lyrics: Fold,
    /// The keys still shown while their rows close.
    keys_were: Option<featherplay_store::Hotkeys>,
    light: aside::Light,
    slides: playback::Slides,
    sound: headphones::Sound,
    devices: Vec<featherplay_audio::OutputDevice>,
    scanning: bool,
    themes: window::Reads,
    /// Settings as they are on Wayland, or where it isn't, for a look at them
    /// elsewhere.
    pub(crate) wayland: Option<bool>,
    services: services::Services,
    startup_apps: startup_apps::Entries,
    /// The curves of one's own that others took the place of, since the page is open.
    curves: Vec<[i8; 5]>,
    system: system::Answers,
    package: Option<package::Command>,
    #[cfg(not(feature = "probe"))]
    update: update::Update,
}

/// What is open under a row, one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    LastfmKeys,
    Token,
    ProxyLogin,
    LoadSettings,
    /// Questions before a step that cannot be taken back.
    ClearStats,
    Regenerate,
    Forget,
    ResetLyrics,
    Blocked,
    Licence(usize),
}

impl Open {
    /// The setting under whose name it opens.
    fn of(self) -> &'static str {
        match self {
            Self::LastfmKeys => "Last.fm API settings",
            Self::Token => "Scrobble to ListenBrainz",
            Self::ProxyLogin => "Proxy credentials",
            Self::LoadSettings => "Settings file",
            Self::ClearStats => "Clear listening stats",
            Self::Regenerate => "Regenerate access token",
            Self::Forget => "Forget suggestions",
            Self::ResetLyrics => "Reset lyrics settings",
            Self::Blocked => "Blocked artists",
            Self::Licence(_) => table::LICENCES,
        }
    }

    fn fields(self) -> &'static [editor::Field] {
        use editor::Field;

        match self {
            Self::LastfmKeys => &[Field::ApiKey, Field::ApiSecret],
            Self::Token => &[Field::Token],
            Self::ProxyLogin => &[Field::ProxyUser, Field::ProxyPassword],
            _ => &[],
        }
    }

    fn asks(self) -> bool {
        matches!(
            self,
            Self::ClearStats
                | Self::Regenerate
                | Self::Forget
                | Self::ResetLyrics
                | Self::LoadSettings
        )
    }

    /// Whether what it is for can be done now. All that such a step needs is here,
    /// for the page and for the press.
    fn stands(self, s: &State) -> bool {
        table::usable(s, self.of())
            && match self {
                Self::Token => services::takes_token(s) && self.same(s),
                Self::LastfmKeys | Self::ProxyLogin => self.same(s),
                Self::ClearStats => !crate::stats::busy(s),
                Self::Forget => crate::home::can_forget(s),
                Self::Blocked => !s.filters.artists.is_empty(),
                _ => true,
            }
    }

    fn shows(self, s: &State) -> bool {
        s.preferences.open == Some(self) && self.stands(s)
    }
}

#[derive(Default)]
struct Fold {
    open: Trail,
    ink: Followers<f32>,
}

#[cfg(all(test, feature = "probe"))]
pub(crate) use file::try_file;

/// A separate window must not save a hint or placement derived from a
/// tentative edit. The reply refreshes those windows even after a rollback.
pub(crate) fn applying_file(s: &State) -> bool {
    matches!(s.preferences.file, file::Transfer::Applying(_))
}

pub(crate) fn event(s: &mut State, event: &UiEvent) {
    headphones::event(s, event);
    if let UiEvent::SettingsApplied(ok) = event {
        file::applied(s, *ok);
    }
    services::event(s, event);
    if matches!(event, UiEvent::Discord(_)) && s.settings.discord_options.live_lyrics {
        crate::lyrics::sync(s);
    }
    #[cfg(not(feature = "probe"))]
    update::event(s, event);
}

pub(crate) fn scan_devices(s: &mut State) {
    playback::scan(s);
}

pub(crate) fn devices(s: &State) -> &[featherplay_audio::OutputDevice] {
    &s.preferences.devices
}

pub(crate) use editor::{hotkeys_off, outside, quick_key};

impl Preferences {
    /// Another part of the page. What is only open to be read or answered
    /// closes, and what is typed stays.
    fn look_away(&mut self) {
        self.keep_model = false;
        self.opening_fields = false;
        if self.open.is_some_and(|open| open.fields().is_empty()) {
            self.open = None;
        }
        self.dropdown = None;
        self.sound.picker = None;
        self.stop_hearing();
        // The line of colours may go from under the hand.
        self.slides.hue.let_go();
    }

    /// Without a search any more.
    fn stop_search(&mut self) {
        self.search = TextEdit::default();
        self.finding = false;
        self.before = None;
        self.look_away();
    }

    /// A colour that is being tried and not saved.
    pub(crate) fn tried(&self) -> Option<featherplay_store::AccentColour> {
        self.slides.tried
    }

    fn aim_at(&mut self, aim: Aim) {
        self.aim = Some((aim, 4));
    }

    /// Something is being typed or answered.
    fn editing(&self) -> bool {
        self.open.is_some() || self.hearing.is_some()
    }
}

/// Opens the list of a value, or of the sections.
fn open_dropdown(s: &mut State, name: &'static str, tx: &Tx) {
    s.preferences.dropdown = Some(name);
    s.preferences.by_keys = tx.focus_visible();
}

pub(crate) fn leave(s: &mut State) {
    s.scene.keep_find(&s.preferences.search.text);
    let p = &mut s.preferences;
    p.stop_search();
    p.sound.leave();
    p.open = None;
    p.drafts = editor::Drafts::default();
    p.landed = None;
    p.curves.clear();
    p.arrival.land();
    p.seen.fill(false);
    interrupt(s);
}

/// Back in the page, with the search it was left with.
pub(crate) fn find_again(s: &mut State, text: String) {
    s.preferences.search = TextEdit::new(text);
}

pub(crate) fn suggestions(s: &State, query: &str) -> Vec<String> {
    let query = Query::new(query, 3);
    if query.is_empty() || !s.settings.settings_in_suggestions {
        return Vec::new();
    }
    let found = |named: bool| {
        let query = &query;
        table::all()
            .filter(|(_, entry)| entry.offered(s))
            .filter_map(move |(_, entry)| {
                let label = entry.label(s);
                let by_name = query.matches(&[&label]);
                (by_name == named && query.matches(&[&label, entry.words])).then_some(label)
            })
    };
    // Those with the words in their names first.
    found(true).chain(found(false)).take(3).collect()
}

/// Show one setting by its name, or look for something. Nothing ends a search.
pub(crate) fn search(s: &mut State, title: String) {
    if title.is_empty() {
        return page::found_enough(s);
    }
    let named = table::all().find(|(_, entry)| entry.available(s) && entry.label(s) == title);
    if let Some((tab, entry)) = named {
        return page::land(s, tab, entry);
    }
    s.preferences.search = TextEdit::new(title);
    page::searched(s);
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn plugged(s: &mut State, names: &[&str]) {
    let device = |name: &&str| featherplay_audio::OutputDevice {
        id: (*name).into(),
        name: (*name).into(),
    };
    s.preferences.devices = names.iter().map(device).collect();
}

/// The row that somebody was sent to, as long as it is marked.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn marked(s: &State) -> Option<&'static str> {
    s.preferences.landed
}

pub(crate) fn save(s: &mut State, change: Change) -> bool {
    if matches!(
        change,
        Change::CloseAction(_) | Change::TrayClickOpensWindow(_)
    ) && !crate::desktop::can_hide(s)
    {
        return false;
    }
    if let Change::DesktopLyrics(prefs) = change {
        return crate::lyrics::set_desktop(s, prefs);
    }
    if matches!(change, Change::Theme(_) | Change::ColourTheme(_)) {
        return window::save_theme(s, change);
    }
    let p = &s.settings;
    let valid = match &change {
        Change::Hotkeys(Some(keys)) => {
            editor::valid_keys(Some(keys), p.quick_search.then(|| editor::quick_key(p)))
        }
        Change::QuickSearch(true) => {
            editor::valid_keys(p.hotkeys.as_ref(), Some(editor::quick_key(p)))
        }
        Change::QuickSearchKey(key) => editor::valid_keys(p.hotkeys.as_ref(), Some(key)),
        _ => true,
    };
    if !valid {
        s.tell(s.tr("That shortcut can't be used. Choose another."));
        return false;
    }
    // Turned on, they stay on also when another app has one of them. Their rows
    // are the only place to choose others.
    let turned_on = match &change {
        Change::Hotkeys(Some(_)) => p.hotkeys.is_none(),
        Change::QuickSearch(on) => *on,
        _ => false,
    };
    let got = crate::desktop::apply_shortcut(s, &change);
    s.preferences.others = got == Got::Taken;
    if got != Got::Yes && !turned_on {
        return false;
    }
    if !s.send(Action::Account(AccountAction::Set(change.clone()))) {
        // Desktop registers a changed key before the send. Restore the last
        // accepted binding if the controller closed the channel meanwhile.
        let previous = match change {
            Change::Hotkeys(_) => Change::Hotkeys(s.settings.hotkeys.clone()),
            Change::QuickSearch(_) => Change::QuickSearch(s.settings.quick_search),
            Change::QuickSearchKey(_) => {
                Change::QuickSearchKey(s.settings.quick_search_key.clone())
            }
            _ => return false,
        };
        crate::desktop::apply_shortcut(s, &previous);
        return false;
    }
    let lyrics_changed = matches!(change, Change::Discord(_) | Change::DiscordOptions(_))
        && (s.settings.discord_options.live_lyrics
            || matches!(&change, Change::DiscordOptions(o) if o.live_lyrics));
    change.apply(&mut s.settings);
    if matches!(change, Change::ContinueListening(_)) {
        crate::home::listening(s);
    }
    #[cfg(not(feature = "probe"))]
    if matches!(
        change,
        Change::CheckForUpdates(true) | Change::InstallUpdates(true)
    ) {
        update::resume(s);
    }
    match change {
        #[cfg(not(feature = "probe"))]
        Change::FrostedGlass(_) | Change::Backdrop(_) => {
            // These settings are local. A paused player need not publish
            // another snapshot to update its open overlay windows.
            crate::mini::tick(s);
            crate::quick::tick(s);
        }
        #[cfg(not(feature = "probe"))]
        Change::MiniCorner(_) => crate::mini::settle(s),
        #[cfg(all(target_os = "linux", not(feature = "probe")))]
        Change::SystemTitleBar(_) => crate::renderer::request_title_bar(s),
        Change::Language(_) => language_changed(s),
        Change::Accent(_)
        | Change::ThemeAccent(_)
        | Change::CustomAccent(_)
        | Change::Tooltips(_)
        | Change::CustomTheme(_) => s.update_theme(),
        Change::Lyrics(_)
        | Change::LyricsTranslation(_)
        | Change::LyricsTranslationTarget(_)
        | Change::LyricsRomanization(_)
        | Change::LyricsLrclib(_)
        | Change::LyricsWordTimed(_)
        | Change::MiniLyrics(_) => crate::lyrics::sync(s),
        _ if lyrics_changed => crate::lyrics::sync(s),
        _ => {}
    }
    true
}

fn language_changed(s: &mut State) {
    s.withdraw_of(crate::messages::Topic::Translation);
    s.withdraw_of(crate::messages::Topic::Romanization);
    crate::i18n::Language::new(&s.settings);
    if !s.preferences.search.text.is_empty() {
        page::found_enough(s);
    }
    crate::lyrics::sync(s);
}

/// Settings at a page that shows this text, however long it is.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn preview_text(s: &mut State, text: String) {
    preview_discord(s);
    s.settings.discord_options.clear_on_pause = true;
    s.preferences.drafts.fail(editor::Field::Minutes, text);
}

/// The accounts of the other services answer, or end by themselves.
#[cfg(feature = "probe")]
pub(crate) fn connected(s: &mut State, on: bool) {
    services::connected(&mut s.preferences.services, on);
}

/// Settings at the section of this name, or with something in one that takes
/// more than a press to get to.
#[cfg(feature = "probe")]
pub(crate) fn preview_section(s: &mut State, name: &str) -> bool {
    if let Some(plan) = name.strip_prefix("quality-") {
        s.account.unnamed = true;
        s.signed_in = plan != "out";
        s.account.premium = match plan {
            "premium" | "available" => Some(true),
            "ended" | "free" => Some(false),
            "out" | "unknown" => None,
            _ => return false,
        };
        if matches!(plan, "premium" | "ended") {
            s.settings.streaming_quality = featherplay_store::StreamingQuality::Premium;
        }
        let (tab, entry) = table::find("Streaming quality").unwrap();
        page::land(s, tab, entry);
        return true;
    }
    let p = &mut s.settings;
    let special = match name {
        "Proxy login" => {
            p.proxy = "http://localhost:8080".into();
            s.preferences.drafts.made_for = editor::For::Login(p.proxy.clone());
            s.preferences.open = Some(Open::ProxyLogin);
            Some(Tab::Network)
        }
        "Theme note" => {
            crate::ui::use_text("own", "extends = 'nord'\ntext2 = '#555555'");
            p.colour_theme = featherplay_store::ColourTheme::Custom;
            p.custom_theme = Some("own".into());
            s.info = Some("Theme");
            s.update_theme();
            Some(Tab::Look)
        }
        "Wayland" => {
            s.preferences.wayland = Some(true);
            s.info = Some("Quick search from anywhere");
            Some(Tab::Keyboard)
        }
        _ => None,
    };
    if let Some(tab) = special {
        s.preferences.tab = tab;
        return true;
    }
    let mut all = table::SECTIONS.iter();
    let Some(section) = all.find(|section| section.name.eq_ignore_ascii_case(name)) else {
        return false;
    };
    if section.tab == Tab::Discord {
        preview_discord(s);
    }
    s.preferences.tab = section.tab;
    true
}

#[cfg(feature = "probe")]
pub(crate) fn preview_discord(s: &mut State) {
    s.preferences.tab = Tab::Discord;
    s.settings.discord = true;
    s.preferences.services.discord = Some(featherplay_controller::presence::Status::Connected);
}
