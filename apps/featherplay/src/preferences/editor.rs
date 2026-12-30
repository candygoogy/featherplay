//! What is typed: values, codes, sign-ins and the keys of a shortcut. A value
//! is a draft until Save or Enter, and Escape puts back what was saved. What
//! is wrong with it stands under it.

use std::borrow::Cow;

use featherplay_controller::controller::{AccountAction, Action, ApiKeys, Change, Token};
use featherplay_core::tr;
use featherplay_integrations::{local_api::AMUSE_PORT, parse_hotkey, same_hotkey};
use featherplay_proxy::ProxyAuth;
use featherplay_store::{
    AccentColour, DiscordOptions, Hotkeys, Settings, settings::is_valid_discord_app_id,
};
use rune::{El, Key, KeyEvent, TextEdit, Tx};

use super::form::{Form, Row};
use super::table::{self, Entry};
use super::{Open, State, save};
use crate::desktop::Got;
use crate::ui::parts::{Say, choice, setting};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Colour,
    Port,
    DiscordId,
    LyricFormat,
    LyricOffset,
    Minutes,
    Proxy,
    Token,
    ApiKey,
    ApiSecret,
    ProxyUser,
    ProxyPassword,
}

pub(super) const FIELDS: usize = 12;

/// What the fields under a row are typed for. They close once it is another
/// one, and nothing in them is ever sent to that.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum For {
    #[default]
    Nothing,
    Keys {
        own: bool,
    },
    Token {
        connected: bool,
    },
    /// The address of a proxy.
    Login(String),
}

/// What was typed and is not saved, and what is the matter with one of them.
/// Only this knows what is being typed. The page, its search and its sections
/// ask here, and none of them takes a draft away.
#[derive(Default)]
pub(super) struct Drafts {
    edits: [Option<TextEdit>; FIELDS],
    /// What each of them was made from.
    was: [String; FIELDS],
    /// The one that has the focus. It is being typed even where it is as it
    /// was saved.
    at: Option<Field>,
    // A built-in hint follows the app language. The layout probe can supply
    // an arbitrary line of its own.
    wrong: Option<(Field, Cow<'static, str>)>,
    pub made_for: For,
}

impl Drafts {
    pub(super) fn text(&self, field: Field) -> &str {
        self.edits[field as usize]
            .as_ref()
            .map_or("", |edit| edit.text.trim())
    }

    pub(super) fn drop(&mut self, field: Field) -> bool {
        if self.wrong.as_ref().is_some_and(|(at, _)| *at == field) {
            self.wrong = None;
        }
        self.edits[field as usize].take().is_some()
    }

    pub(super) fn fail(&mut self, field: Field, why: impl Into<Cow<'static, str>>) {
        self.wrong = Some((field, why.into()));
    }

    pub(super) fn wrong(&self, field: Field) -> Option<&str> {
        self.wrong
            .as_ref()
            .filter(|(at, _)| *at == field)
            .map(|(_, why)| match why {
                Cow::Borrowed(id) => featherplay_core::i18n::text("", id),
                Cow::Owned(text) => text.as_str(),
            })
    }
}

/// Whether an address that is being typed holds a sign-in, or the start of one:
/// after the colon of an address come only the figures of its port.
fn holds_login(text: &str) -> bool {
    let rest = text.split_once("://").map_or(text, |(_, rest)| rest);
    let part = |port: &str| port.chars().any(|c| !c.is_ascii_digit() && c != '/');
    rest.contains('@')
        || (!rest.starts_with('[') && rest.split_once(':').is_some_and(|(_, port)| part(port)))
}

fn port(text: &str) -> Result<u16, &'static str> {
    let n = text
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|n| *n >= Settings::LOCAL_API_MIN_PORT)
        .ok_or("Pick a port from 1024 to 65535.")?;
    if n == AMUSE_PORT {
        return Err(
            /* tr */ "Port 9863 is reserved for Amuse. Pick another one.",
        );
    }
    Ok(n)
}

impl Field {
    /// Those that stand in a row. The others are secrets under one, and go
    /// when that closes.
    const ROWS: [Self; 7] = [
        Self::Colour,
        Self::Port,
        Self::DiscordId,
        Self::LyricFormat,
        Self::LyricOffset,
        Self::Minutes,
        Self::Proxy,
    ];

    pub(super) fn key(self) -> String {
        format!("pref-edit-{self:?}")
    }

    /// The setting that it belongs to.
    fn of(self) -> &'static str {
        match self {
            Self::Colour => "Accent",
            Self::Port => "Port",
            Self::DiscordId => "Custom app ID",
            Self::LyricFormat => "Lyric format",
            Self::LyricOffset => "Lyrics offset",
            Self::Minutes => "Minutes",
            Self::Proxy => "Proxy",
            Self::Token => Open::Token.of(),
            Self::ApiKey | Self::ApiSecret => Open::LastfmKeys.of(),
            Self::ProxyUser | Self::ProxyPassword => Open::ProxyLogin.of(),
        }
    }

    /// As it is saved. A proxy's sign-in is never part of it.
    pub(super) fn value(self, p: &Settings) -> String {
        match self {
            Self::Colour => p.custom_accent.to_string(),
            Self::Port => p.local_api_port.to_string(),
            Self::DiscordId => p.discord_options.custom_app_id.clone(),
            Self::LyricFormat => p.discord_options.lyric_format.clone(),
            Self::LyricOffset => p.discord_options.lyric_offset_ms.to_string(),
            Self::Minutes => p.discord_options.clear_after_minutes.to_string(),
            Self::Proxy => featherplay_proxy::split_credentials(&p.proxy)
                .ok()
                .flatten()
                .map(|(address, _)| address)
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn secure(self) -> bool {
        !matches!(
            self,
            Self::Colour
                | Self::Port
                | Self::Minutes
                | Self::Proxy
                | Self::LyricFormat
                | Self::LyricOffset
        )
    }

    /// Whether another value than the saved one stands in it.
    fn unsaved(self, s: &State) -> bool {
        let drafts = &s.preferences.drafts;
        let text = drafts.text(self);
        drafts.edits[self as usize].is_some()
            && text != drafts.was[self as usize]
            && text != self.value(&s.settings)
    }

    fn change(self, p: &Settings, v: &str) -> Result<Change, &'static str> {
        Ok(match self {
            Self::Colour => Change::CustomAccent(
                AccentColour::parse(v)
                    .ok_or("Type a colour as # and 6 letters or digits, like #4390EE.")?,
            ),
            Self::Port => Change::LocalApiPort(port(v)?),
            Self::LyricFormat => {
                if !DiscordOptions::valid_lyric_format(v) {
                    return Err(
                        /* tr */
                        "Include {lyrics} on one short line, or leave it blank.",
                    );
                }
                Change::DiscordOptions(DiscordOptions {
                    lyric_format: v.into(),
                    ..p.discord_options.clone()
                })
            }
            Self::LyricOffset => {
                let max = DiscordOptions::MAX_LYRIC_OFFSET_MS;
                let offset = v
                    .parse::<i32>()
                    .ok()
                    .filter(|n| (-max..=max).contains(n))
                    .ok_or(/* tr */ "Enter milliseconds from -10000 to 10000.")?;
                Change::DiscordOptions(DiscordOptions {
                    lyric_offset_ms: offset,
                    ..p.discord_options.clone()
                })
            }
            Self::DiscordId | Self::Minutes => {
                let mut o = p.discord_options.clone();
                if self == Self::DiscordId {
                    if !is_valid_discord_app_id(v) {
                        return Err("Enter a Discord application ID of 17 to 20 digits.");
                    }
                    o.custom_app_id = v.into();
                } else {
                    o.clear_after_minutes = v
                        .parse::<u32>()
                        .ok()
                        .filter(|m| *m <= DiscordOptions::MAX_MINUTES)
                        .ok_or("Enter a number from 0 to 1440.")?;
                }
                Change::DiscordOptions(o)
            }
            Self::Proxy => {
                featherplay_proxy::split_credentials(v).map_err(
                    |_| /* tr */ "That isn't a proxy address. Enter one like socks5://127.0.0.1:1080.",
                )?;
                Change::Proxy(v.into())
            }
            _ => return Err("Enter both the API key and the shared secret."),
        })
    }

    fn draft(self, s: &mut State) -> &mut TextEdit {
        let saved = self.value(&s.settings);
        let drafts = &mut s.preferences.drafts;
        drafts.edits[self as usize].get_or_insert_with(|| {
            drafts.was[self as usize].clone_from(&saved);
            let mut edit = TextEdit::new(saved);
            edit.set_secure(self.secure());
            edit
        })
    }

    fn commit(self, s: &mut State, tx: &mut Tx) {
        if s.page != crate::Page::Settings
            || s.preferences.drafts.edits[self as usize].is_none()
            || !table::usable(s, self.of())
        {
            return;
        }
        let text = s.preferences.drafts.text(self).to_owned();
        if text == self.value(&s.settings) {
            s.preferences.drafts.drop(self);
            return;
        }
        match self.change(&s.settings, &text) {
            Ok(change) => {
                if save(s, change) {
                    s.preferences.drafts.drop(self);
                }
            }
            Err(why) => {
                // The first rejection reveals itself on mount. A second
                // submit of the same draft already has a line to measure.
                if s.preferences.drafts.wrong(self).is_some() {
                    self.show_correction(s, tx);
                }
                s.preferences.drafts.fail(self, why);
            }
        }
    }

    fn correction_key(self) -> String {
        format!("pref-correction-{self:?}")
    }

    fn show_correction(self, s: &State, tx: &mut Tx) {
        super::frame::reveal(
            super::page::list_key(s),
            self.key(),
            Some(&self.correction_key()),
            tx,
        );
    }

    fn submit(self, s: &mut State, tx: &mut Tx) {
        match self {
            Self::ApiKey => tx.focus(Self::ApiSecret.key(), true),
            Self::ApiSecret => save_keys(s, tx),
            Self::Token => save_token(s, tx),
            Self::ProxyUser => tx.focus(Self::ProxyPassword.key(), true),
            Self::ProxyPassword => save_login(s, tx),
            _ => {
                self.commit(s, tx);
                if s.preferences.drafts.edits[self as usize].is_none() {
                    self.stay(tx);
                }
            }
        }
    }

    /// Rune takes the focus from a field that gets another text than its draft,
    /// unless it is asked for in the same step.
    fn stay(self, tx: &mut Tx) {
        tx.focus(self.key(), true);
    }
}

/// Notes which field is being typed in. One that nothing was typed in follows
/// what is saved. A field in the page always has its text here, so one that is
/// as it was made stays, or it would be made again for ever.
pub(super) fn tidy(s: &mut State, tx: &Tx) -> bool {
    let at = tx.focused().and_then(|key| {
        let mut rows = Field::ROWS.into_iter();
        rows.find(|field| field.key() == key)
    });
    let mut tidied = std::mem::replace(&mut s.preferences.drafts.at, at) != at;
    for field in Field::ROWS {
        let drafts = &s.preferences.drafts;
        // One that is typed for another accent than the chosen one is not shown.
        let gone = field == Field::Colour && !super::window::own_accent(s);
        let rests = drafts.wrong(field).is_none()
            && !field.unsaved(s)
            && drafts.was[field as usize] != field.value(&s.settings);
        if at != Some(field) && (gone || rests) {
            tidied |= s.preferences.drafts.drop(field);
        }
    }
    tidied
}

/// Whether this setting is being edited: something is typed for it, open under
/// it, or its keys are listened for.
pub(super) fn edits(s: &State, name: &str) -> bool {
    let p = &s.preferences;
    let typed = |field: Field| p.drafts.at == Some(field) || field.unsaved(s);
    Field::ROWS
        .into_iter()
        .any(|field| field.of() == name && typed(field))
        || p.open.is_some_and(|open| open.of() == name)
        || p.hearing.is_some_and(|keys| keys.name() == name)
}

/// The proxy's address as it stands in its field, saved or not.
fn address(s: &State) -> String {
    if !Field::Proxy.unsaved(s) {
        return Field::Proxy.value(&s.settings);
    }
    let text = s.preferences.drafts.text(Field::Proxy);
    match featherplay_proxy::split_credentials(text) {
        Ok(Some((address, _))) => address,
        _ => text.to_owned(),
    }
}

impl Open {
    fn made_for(self, s: &State) -> For {
        match self {
            Self::LastfmKeys => For::Keys {
                own: s.preferences.services.custom_keys,
            },
            Self::Token => For::Token {
                connected: super::services::has_token(s),
            },
            Self::ProxyLogin => For::Login(address(s)),
            _ => For::Nothing,
        }
    }

    /// Whether what its fields were opened for is still there. An address that
    /// is saved stays that until another one is.
    pub(super) fn same(self, s: &State) -> bool {
        let made_for = &s.preferences.drafts.made_for;
        *made_for == self.made_for(s)
            || matches!(made_for, For::Login(at) if *at == Field::Proxy.value(&s.settings))
    }
}

/// A sign-in goes to the address that is saved, so another one in the field
/// comes first.
pub(super) fn waits_for_address(s: &State) -> bool {
    Field::Proxy.unsaved(s)
}

/// Opens fields under a row, and leaves with what was typed in them.
pub(super) fn begin(s: &mut State, open: Open, first: Field, tx: &mut Tx) {
    end(s);
    s.preferences.open = Some(open);
    s.preferences.drafts.made_for = open.made_for(s);
    // The saved name is for the saved address.
    if open == Open::ProxyLogin && !waits_for_address(s) {
        s.preferences.drafts.edits[Field::ProxyUser as usize] = login_name().map(|name| {
            let mut edit = TextEdit::new(name);
            edit.set_secure(true);
            edit
        });
    }
    tx.focus_when_shown(first.key(), tx.focus_visible());
    super::page::interrupt(s);
    s.preferences.opening_fields = true;
}

/// Opens or closes what only has more to read or to choose from.
pub(super) fn turn(s: &mut State, open: Open) {
    let was = s.preferences.open == Some(open);
    end(s);
    s.preferences.open = (!was).then_some(open);
}

/// Closes what is open under a row, and what opened it has the focus again.
pub(super) fn shut(s: &mut State, tx: &mut Tx) {
    if let Some(open) = s.preferences.open {
        end(s);
        if open == Open::Blocked && s.filters.artists.is_empty() {
            if s.preferences.counts.get().is_some() {
                tx.focus_when_shown("preferences-search", tx.focus_visible());
            } else {
                super::frame::to_ways(s, tx, tx.focus_visible());
            }
            return;
        }
        let from = if open == Open::Token && super::services::has_token(s) {
            "pref-brainz-change".to_owned()
        } else {
            format!("pref-{}", open.of())
        };
        tx.focus_when_shown(from, tx.focus_visible());
    }
}

/// Closes this one, if it is open.
pub(super) fn close(s: &mut State, open: Open) {
    if s.preferences.open == Some(open) {
        end(s);
    }
}

/// Who signs in at the proxy, if a name is saved. A password can be alone.
fn login_name() -> Option<String> {
    featherplay_proxy::custom_username().filter(|user| !user.is_empty())
}

pub(super) fn end(s: &mut State) {
    s.preferences.opening_fields = false;
    s.preferences.open = None;
    s.preferences.drafts.made_for = For::Nothing;
    for field in [
        Field::Token,
        Field::ApiKey,
        Field::ApiSecret,
        Field::ProxyUser,
        Field::ProxyPassword,
    ] {
        s.preferences.drafts.drop(field);
    }
}

pub(super) fn save_keys(s: &mut State, tx: &mut Tx) {
    if !Open::LastfmKeys.shows(s) {
        return;
    }
    let drafts = &s.preferences.drafts;
    let [key, secret] = [Field::ApiKey, Field::ApiSecret].map(|f| drafts.text(f).to_owned());
    let valid = |text: &str| text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid(&key) || !valid(&secret) {
        let at = if valid(&key) {
            Field::ApiSecret
        } else {
            Field::ApiKey
        };
        let why = /* tr */ "The API key and shared secret each need 32 characters (0-9, a-f or A-F). Copy both again from last.fm/api/accounts.";
        s.preferences.drafts.fail(at, why);
        return;
    }
    let keys = ApiKeys { key, secret };
    if s.send(Action::Account(AccountAction::LastfmKeys(Some(keys)))) {
        shut(s, tx);
        s.settings.lastfm_enabled = false;
    }
}

pub(super) fn save_token(s: &mut State, tx: &mut Tx) {
    if !Open::Token.shows(s) {
        return;
    }
    let token = s.preferences.drafts.text(Field::Token).to_owned();
    if token.is_empty() {
        let why = /* tr */ "Paste your user token first.";
        s.preferences.drafts.fail(Field::Token, why);
    } else if s.send(Action::Account(AccountAction::ListenbrainzSave(Token(
        token,
    )))) {
        shut(s, tx);
    }
}

/// Only for the address that it was typed for, which goes along.
pub(super) fn save_login(s: &mut State, tx: &mut Tx) {
    if !Open::ProxyLogin.shows(s) || waits_for_address(s) {
        return;
    }
    let drafts = &s.preferences.drafts;
    let For::Login(address) = &drafts.made_for else {
        return;
    };
    let address = address.clone();
    let user = drafts.text(Field::ProxyUser);
    // A password may begin or end with a space.
    let password = drafts.edits[Field::ProxyPassword as usize]
        .as_ref()
        .map_or("", |edit| edit.text.as_str());
    if password.is_empty() && login_name().is_some_and(|saved| saved == user) {
        return shut(s, tx);
    }
    let Some(auth) = ProxyAuth::from_raw_pair(user, password) else {
        let why = /* tr */ "Enter a username or password, or click Remove to clear saved credentials.";
        s.preferences.drafts.fail(Field::ProxyUser, why);
        return;
    };
    let auth = Some(auth);
    if save(s, Change::ProxyAuth { address, auth }) {
        shut(s, tx);
    }
}

impl Form<'_> {
    /// A line to type in. `shown` stands in it until something is typed.
    pub(super) fn field(&self, field: Field, name: &str, shown: String, empty: &str) -> El {
        let drafts = &self.s.preferences.drafts;
        let fallback;
        let edit = match &drafts.edits[field as usize] {
            Some(edit) => edit,
            None => {
                fallback = TextEdit::new(shown);
                &fallback
            }
        };
        let key = field.key();
        let say = Say::new(&key, name).can(self.can());
        let line = choice::field(self.look, say, edit, empty, drafts.wrong(field))
            .on_edit(move |s: &mut State| field.draft(s))
            .on_input_change(move |s: &mut State, _| {
                let drafts = &mut s.preferences.drafts;
                if drafts.wrong(field).is_some() {
                    drafts.wrong = None;
                }
                if field == Field::Proxy
                    && let Some(edit) = &mut drafts.edits[field as usize]
                {
                    edit.set_secure(holds_login(&edit.text));
                }
            })
            .on_input_key(move |s: &mut State, event: &KeyEvent, tx| {
                if event.key != Key::Escape || !event.mods.is_empty() {
                    return false;
                }
                let open = s.preferences.open;
                if open.is_some_and(|open| open.fields().contains(&field)) {
                    shut(s, tx);
                    return true;
                }
                // The value goes back, and the focus as from any other control.
                // Among what a search found, that is only the next step.
                let typed = field.unsaved(s);
                let dropped = s.preferences.drafts.drop(field);
                if typed && s.preferences.counts.get().is_some() {
                    field.stay(tx);
                    return true;
                }
                super::frame::escape(s, tx) || dropped
            })
            .on_submit(move |s: &mut State, tx: &mut Tx| field.submit(s, tx));
        if edit.is_secure() || field.secure() {
            line.secure()
        } else {
            line
        }
    }

    /// The row of a value to type.
    pub(super) fn typed(&self, e: &Entry, field: Field, wide: f32, empty: &str) -> Row {
        let row = Row::new(self.value(e, field, wide, empty)).under(self.wrong_in(field));
        self.at_field(row, field)
    }

    /// A line that cannot be used does not take the focus.
    pub(super) fn at_field(&self, row: Row, field: Field) -> Row {
        if self.needs.is_some() {
            return row;
        }
        row.safe(field.key())
    }

    /// A value to type, with Save once it is another one.
    pub(super) fn value(&self, e: &Entry, field: Field, wide: f32, empty: &str) -> Vec<El> {
        let saved = field.value(&self.s.settings);
        let dirty = field.unsaved(self.s);
        let line = self
            .field(field, &e.label(self.s), saved, empty)
            .w(wide)
            .shrink();
        let mut all = vec![line];
        if dirty {
            all.push(self.save(field));
        }
        all
    }

    pub(super) fn save(&self, field: Field) -> El {
        let key = format!("pref-save-{field:?}");
        let save = self.tr("Save");
        let say = Say::new(&key, &save).can(self.can());
        self.acts(setting::act(self.look, say, true), move |s, tx| {
            field.commit(s, tx)
        })
    }

    pub(super) fn wrong_in(&self, field: Field) -> Option<El> {
        let note = self.wrong(self.s.preferences.drafts.wrong(field)?);
        if !Field::ROWS.contains(&field) {
            return Some(note);
        }
        Some(
            note.key(field.correction_key())
                .on_mount(move |s: &mut State, tx| {
                    if tx.focus_within(&super::page::row_key(field.of())) {
                        field.show_correction(s, tx);
                    }
                    tx.live_only();
                }),
        )
    }
}

/// The keys that work in any app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keys {
    PlayPause,
    Next,
    Previous,
    QuickSearch,
}

pub(super) fn default_keys() -> Hotkeys {
    Hotkeys {
        play_pause: "Ctrl+Alt+Space".into(),
        next: "Ctrl+Alt+Right".into(),
        previous: "Ctrl+Alt+Left".into(),
    }
}

const RESERVED: [&str; 6] = [
    "Ctrl+Alt+Delete",
    "Alt+Tab",
    "Alt+F4",
    "Alt+Space",
    "Super+L",
    "Super+D",
];

/// The keys of Quick search. A saved one that cannot be read is the first one
/// again.
pub(crate) fn quick_key(p: &Settings) -> &str {
    if parse_hotkey(&p.quick_search_key).is_ok() {
        &p.quick_search_key
    } else {
        Settings::QUICK_SEARCH_KEY
    }
}

/// Use the same key names and modifier order for saved aliases and new recordings.
fn drawn(keys: &str) -> String {
    use featherplay_integrations::HotkeyModifiers as M;
    let Ok(parsed) = parse_hotkey(keys) else {
        return keys.to_owned();
    };
    let code = parsed.key.to_string();
    let key = match code.as_str() {
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        "Minus" => "-",
        "Equal" => "=",
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Semicolon" => ";",
        "Quote" => "'",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Backslash" => "\\",
        "Backquote" => "`",
        _ => code
            .strip_prefix("Key")
            .or_else(|| code.strip_prefix("Digit"))
            .unwrap_or(&code),
    };
    chord(
        [M::CONTROL, M::ALT, M::SHIFT, M::META].map(|m| parsed.mods.contains(m)),
        key,
    )
}

/// The keys of one's own that work from other apps now, and what each does. One
/// that another app has already does nothing here.
pub(crate) fn outside(s: &State) -> Vec<(String, String)> {
    let p = &s.settings;
    if !super::table::hears_keys(s) {
        return Vec::new();
    }
    let keys = p.hotkeys.as_ref();
    let all = [
        ("Play or pause", keys.map(|k| k.play_pause.as_str())),
        ("Next", keys.map(|k| k.next.as_str())),
        ("Previous", keys.map(|k| k.previous.as_str())),
        ("Quick search", p.quick_search.then(|| quick_key(p))),
    ];
    let heard = crate::desktop::heard(s).map(|got| got == Got::Yes);
    all.into_iter()
        .zip(heard)
        .filter_map(|((does, keys), heard)| {
            let keys = keys.filter(|_| heard)?;
            Some((drawn(keys), s.tr(does)))
        })
        .collect()
}

/// Whether somebody could have keys for other apps, and has them off.
pub(crate) fn hotkeys_off(s: &State) -> bool {
    s.settings.hotkeys.is_none() && super::table::hears_keys(s)
}

pub(super) fn valid_keys(keys: Option<&Hotkeys>, quick: Option<&str>) -> bool {
    let mut list = Vec::new();
    if let Some(keys) = keys {
        list.extend([
            keys.play_pause.as_str(),
            keys.previous.as_str(),
            keys.next.as_str(),
        ]);
    }
    list.extend(quick);
    list.iter().enumerate().all(|(i, k)| {
        parse_hotkey(k).is_ok()
            && !RESERVED
                .iter()
                .chain(&list[..i])
                .any(|other| same_hotkey(k, other))
    })
}

/// A press with its modifiers, as the settings write it. `base` is what the key
/// types on its own, which Alt and Shift may turn into something else.
fn typed(
    event: &KeyEvent,
    base: Option<char>,
    physical: Option<rune::PhysicalKeyCode>,
) -> Option<String> {
    // Linux offers the recorder only in an X11 session.
    recorded(event, base, physical, cfg!(target_os = "linux"))
}

fn recorded(
    event: &KeyEvent,
    base: Option<char>,
    physical: Option<rune::PhysicalKeyCode>,
    x11: bool,
) -> Option<String> {
    let letter = |c: char| match c {
        ' ' => "Space".to_owned(),
        c => c.to_uppercase().collect(),
    };
    // Keep navigation without Num Lock. X11 can grab KP_Enter separately,
    // whereas Windows registers both Enter keys as VK_RETURN.
    let types =
        matches!(event.key, Key::Text(_) | Key::Command(_)) || x11 && event.key == Key::Enter;
    let keypad = physical
        .filter(|_| types)
        .and_then(rune::dom_code)
        .filter(|code| code.starts_with("Numpad"));
    let key = if let Some(key) = keypad {
        key.to_owned()
    } else {
        match &event.key {
            Key::Text(text) => letter(base.or_else(|| text.chars().next())?),
            Key::Command(c) => letter(base.unwrap_or(*c)),
            Key::Function(n) => format!("F{n}"),
            key @ (Key::Left
            | Key::Right
            | Key::Up
            | Key::Down
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::Insert
            | Key::Delete
            | Key::Enter
            | Key::Backspace
            | Key::Tab) => format!("{key:?}"),
            _ => return None,
        }
    };
    let m = event.mods;
    // Command has a flag of its own and comes with the logo key's.
    Some(chord(
        [m.ctrl || m.cmd && !m.logo, m.alt, m.shift, m.logo],
        &key,
    ))
}

fn chord(held: [bool; 4], key: &str) -> String {
    let mut all = String::new();
    for (held, name) in held.into_iter().zip(["Ctrl+", "Alt+", "Shift+", "Super+"]) {
        if held {
            all.push_str(name);
        }
    }
    all + key
}

/// Why the system did not give us these keys.
fn refused(keys: &str, taken: bool) -> String {
    let keys = drawn(keys);
    if taken {
        tr!("Another app already uses {}. Pick another key.", keys)
    } else {
        tr!("{} couldn't be set. Pick another key.", keys)
    }
}

impl Keys {
    fn name(self) -> &'static str {
        match self {
            Self::PlayPause => "Play or pause",
            Self::Next => "Next",
            Self::Previous => "Previous",
            Self::QuickSearch => "Quick search",
        }
    }

    fn of(self, keys: &Hotkeys) -> &str {
        match self {
            Self::PlayPause => &keys.play_pause,
            Self::Next => &keys.next,
            _ => &keys.previous,
        }
    }

    /// None while they are off.
    fn now(self, p: &Settings) -> Option<&str> {
        match self {
            Self::QuickSearch => p.quick_search.then(|| quick_key(p)),
            _ => p.hotkeys.as_ref().map(|keys| self.of(keys)),
        }
    }

    /// What its row shows: the keys that it has once they are on, and those
    /// that it had while the row goes away.
    fn shown(self, s: &State) -> String {
        if self == Self::QuickSearch {
            return quick_key(&s.settings).to_owned();
        }
        let keys = s.settings.hotkeys.as_ref();
        let keys = keys.or(s.preferences.keys_were.as_ref());
        keys.map_or_else(|| self.default(), |keys| self.of(keys).to_owned())
    }

    fn default(self) -> String {
        match self {
            Self::QuickSearch => Settings::QUICK_SEARCH_KEY.to_owned(),
            _ => self.of(&default_keys()).to_owned(),
        }
    }

    fn problem(self, s: &State, text: &str) -> Option<String> {
        if parse_hotkey(text).is_err() {
            return Some(s.tr(if cfg!(windows) {
                "A shortcut needs Ctrl, Alt, Shift or Win."
            } else {
                "A shortcut needs Ctrl, Alt, Shift or Super."
            }));
        }
        if RESERVED.iter().any(|other| same_hotkey(text, other)) {
            return Some(tr!(
                "{} belongs to the system. Pick another key.",
                drawn(text)
            ));
        }
        [
            Self::PlayPause,
            Self::Next,
            Self::Previous,
            Self::QuickSearch,
        ]
        .into_iter()
        .find(|&other| {
            other != self
                && other
                    .now(&s.settings)
                    .is_some_and(|keys| same_hotkey(text, keys))
        })
        .map(|other| {
            let name = s.tr(other.name());
            tr!("featherplay already uses {0} for {1}.", drawn(text), name)
        })
    }

    fn set(self, s: &mut State, text: String) {
        if let Some(why) = self.problem(s, &text) {
            s.preferences.misheard = Some((self, why));
            return;
        }
        let change = if self == Self::QuickSearch {
            Change::QuickSearchKey(text.clone())
        } else {
            let Some(mut keys) = s.settings.hotkeys.clone() else {
                return;
            };
            match self {
                Self::PlayPause => keys.play_pause.clone_from(&text),
                Self::Next => keys.next.clone_from(&text),
                _ => keys.previous.clone_from(&text),
            }
            Change::Hotkeys(Some(keys))
        };
        s.preferences.others = false;
        let saved = save(s, change);
        s.preferences.stop_hearing();
        if !saved {
            let why = refused(&text, s.preferences.others);
            s.preferences.misheard = Some((self, why));
        }
    }

    /// Why its keys are not heard, or are not the saved ones.
    fn trouble(self, s: &State) -> Option<String> {
        if s.preferences.hearing.is_some() {
            return None;
        }
        let key = self.now(&s.settings)?;
        let [play, next, previous, search] = crate::desktop::heard(s);
        let got = match self {
            Self::PlayPause => play,
            Self::Next => next,
            Self::Previous => previous,
            Self::QuickSearch => search,
        };
        if got != Got::Yes {
            return Some(refused(key, got == Got::Taken));
        }
        (self == Self::QuickSearch && key != s.settings.quick_search_key).then(|| {
            tr!(
                "The saved shortcut couldn't be used, so it's back to {}.",
                drawn(key)
            )
        })
    }

    fn hear(self, s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
        if s.preferences.hearing != Some(self) {
            return false;
        }
        let plain = event.mods.is_empty();
        match event.key {
            Key::Escape if plain => s.preferences.stop_hearing(),
            Key::Tab if plain || event.mods == rune::Mods::SHIFT => {
                s.preferences.stop_hearing();
                return false;
            }
            _ => {
                if let Some(text) = typed(event, tx.key_base(), tx.physical_key()) {
                    self.set(s, text);
                }
            }
        }
        true
    }
}

impl super::Preferences {
    pub(super) fn stop_hearing(&mut self) {
        self.hearing = None;
        self.misheard = None;
    }
}

impl Form<'_> {
    pub(super) fn keys(&self, e: &Entry, keys: Keys) -> Row {
        let s = self.s;
        let prefs = &s.preferences;
        let now = keys.shown(s);
        let first = keys.default();
        let hearing = prefs.hearing == Some(keys);
        let (key, label) = (format!("pref-{}", e.name), e.label(s));
        let ask = s.tr("Press the new keys");
        let recorder = setting::recorder(
            self.look,
            Say::new(&key, &label).can(self.can()),
            &drawn(&now),
            hearing.then_some(ask.as_str()),
        );
        if self.needs.is_some() {
            return Row::new([recorder]).safe(key);
        }
        let recorder = recorder
            .on_key_preview(move |s: &mut State, event, tx| keys.hear(s, event, tx))
            .on_focus_change(move |s: &mut State, on, tx| {
                if on || s.preferences.hearing != Some(keys) {
                    tx.live_only();
                } else {
                    s.preferences.stop_hearing();
                }
            });
        let recorder = self.does(recorder, move |s| {
            let hearing = s.preferences.hearing == Some(keys);
            s.preferences.stop_hearing();
            s.preferences.hearing = (!hearing).then_some(keys);
        });
        let mut row = Row::new([]).safe(key);
        if !hearing && !same_hotkey(&now, &first) {
            let key = format!("pref-reset-{}", e.name);
            let word = self
                .word(&key, &s.tr("Reset"), move |s: &mut State| {
                    keys.set(s, keys.default());
                })
                .label(format!("{} {label}", s.tr("Reset")));
            row.controls.push(word);
        }
        row.controls.push(recorder);
        if hearing {
            row = row.text(s.tr("Press the new keys. Esc cancels."));
        }
        let wrong = prefs
            .misheard
            .as_ref()
            .filter(|(at, _)| *at == keys)
            .map(|(_, why)| self.wrong(why))
            .or_else(|| Some(self.wrong(&keys.trouble(s)?)));
        row.under(wrong)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    #[test]
    fn proxy_label_uses_only_the_public_address() {
        let settings = Settings {
            proxy: "http://example:example@localhost:8080".into(),
            ..Settings::default()
        };
        assert_eq!(Field::Proxy.value(&settings), "http://localhost:8080");
    }

    #[test]
    fn port_roundtrips_only_in_the_assignable_range() {
        for p in u16::MIN..=u16::MAX {
            let actual = port(&format!(" {p} ")).ok();
            assert_eq!(
                actual,
                ((1024..=65535).contains(&p) && p != 9863).then_some(p)
            );
        }
        for bad in ["", "65536", "1e4", "-1", "１２３４"] {
            assert!(port(bad).is_err());
        }
    }

    #[test]
    fn shortcuts_distinguish_modifiers_and_reject_equivalent_bindings() {
        for (alias, canonical) in [
            ("control+alt+ArrowRight", "Ctrl+Alt+Right"),
            ("Shift + Option + KeyJ", "Alt+Shift+J"),
            ("cmd+digit1", "Super+1"),
            ("ctrl+Num1", "Ctrl+Numpad1"),
        ] {
            assert!(same_hotkey(alias, canonical));
            assert_eq!(drawn(alias), drawn(canonical));
            assert_eq!(refused(alias, true), refused(canonical, true));
        }
        assert_ne!(drawn("Ctrl+1"), drawn("Ctrl+Numpad1"));
        let keys = default_keys();
        assert!(valid_keys(Some(&keys), Some(Settings::QUICK_SEARCH_KEY)));
        for key in ["K", "Alt+F4", "ctrl+alt+space"] {
            assert!(!valid_keys(Some(&keys), Some(key)));
        }
        for digit in '0'..='9' {
            let key = format!("Numpad{digit}");
            let event = KeyEvent {
                key: Key::Command(digit),
                mods: Mods::CTRL,
            };
            let text = typed(&event, Some(digit), rune::physical_key_from_dom(&key)).unwrap();
            assert_eq!(text, format!("Ctrl+{key}"));
            assert_eq!(drawn(&text), text);
            assert!(parse_hotkey(&text).is_ok());
            assert!(!same_hotkey(&text, &format!("Ctrl+{digit}")));
        }
        let event = KeyEvent {
            key: Key::Home,
            mods: Mods::CTRL,
        };
        let text = typed(&event, None, rune::physical_key_from_dom("Numpad7")).unwrap();
        assert_eq!(text, "Ctrl+Home");
    }

    #[test]
    fn keypad_enter_is_distinct_on_x11_and_return_on_windows() {
        let event = KeyEvent {
            key: Key::Enter,
            mods: Mods::CTRL,
        };
        let record = |code: &str, x11| {
            recorded(&event, None, rune::physical_key_from_dom(code), x11).unwrap()
        };
        let main = record("Enter", true);
        assert_eq!(main, "Ctrl+Enter");
        assert_eq!(record("NumpadEnter", false), main);
        let keypad = record("NumpadEnter", true);
        assert_eq!(keypad, "Ctrl+NumpadEnter");
        let mut keys = default_keys();
        keys.previous = main;
        keys.next = keypad;
        assert!(valid_keys(Some(&keys), None));
    }

    #[test]
    fn a_press_is_written_the_way_shortcuts_are_read() {
        let ctrl_alt = Mods {
            ctrl: true,
            cmd: true,
            alt: true,
            ..Mods::default()
        };
        let shift = Mods {
            shift: true,
            ..ctrl_alt
        };
        for (key, base, mods, expected) in [
            (Key::Text("@".into()), Some('q'), ctrl_alt, "Ctrl+Alt+Q"),
            (Key::Command(' '), None, ctrl_alt, "Ctrl+Alt+Space"),
            (Key::Text("!".into()), Some('1'), shift, "Ctrl+Alt+Shift+1"),
            (Key::PageDown, None, ctrl_alt, "Ctrl+Alt+PageDown"),
            (Key::Function(9), None, ctrl_alt, "Ctrl+Alt+F9"),
            (Key::Left, None, ctrl_alt, "Ctrl+Alt+Left"),
        ] {
            let text = typed(&KeyEvent { key, mods }, base, None).unwrap();
            assert_eq!(text, expected);
            assert!(parse_hotkey(&text).is_ok(), "{text}");
        }
    }
}
