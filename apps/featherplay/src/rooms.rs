//! Listen together. The controller owns the connection, playback and reconnect timers.
//! An invitation is only a lookup until the user accepts the matching preview.

#[cfg(feature = "probe")]
mod moment;
mod page;
#[cfg(feature = "probe")]
pub(crate) use moment::moment;
pub(crate) use page::{asks, leave_question, question, restore_focus};
#[cfg(test)]
pub(crate) mod tests;

use std::time::Duration;

use featherplay_controller::controller::{
    Action, QueueAction, TogetherAction as RoomAction, TogetherNotice as Notice,
    TogetherPhase as Phase, TogetherView, UiEvent,
};
use featherplay_core::tr;
use featherplay_integrations::together::{
    Control, RoomCode, RoomSettings, clean_name, socket::Peek,
};
use rune::{SecretInput, TextEdit};

use crate::messages::{Message, Topic};
use crate::ui::parts::Glyph;
use crate::{Page, State};
pub(crate) use page::{button, label, sit_out_line, view};

#[derive(Default)]
enum Entry {
    #[default]
    Ready,
    Looking(RoomCode),
    Confirm(Peek),
    Starting,
    Joining,
}

#[derive(Default)]
pub(crate) struct Rooms {
    pub(crate) view: Option<Box<TogetherView>>,
    /// What the host last asked for, until the room has it.
    wanted: Option<RoomSettings>,
    entry: Entry,
    input: SecretInput,
    /// Which text was no code of a room: it is told until that changes.
    bad_code: Option<u64>,
    name: Option<TextEdit>,
    show_code: bool,
    /// Highest point reached while the current invitation unfolds.
    code_height: f32,
    /// The seat whose menu is open, of which people.
    seat: Option<(u64, usize)>,
    /// How wide the seats were laid out last.
    laid: std::cell::Cell<f32>,
    dropped_lookup: bool,
    // Queued clicks must not act on a different room or a different member.
    revision: u64,
    roster: u64,
}

#[derive(Clone, Copy)]
enum Intent {
    Start,
    Join,
    Leave,
    CatchUp,
    Rejoin,
    Lock,
    Control(Control),
    Skip,
    Remove(usize),
}

impl Rooms {
    fn advance(&mut self) {
        self.bad_code = None;
        self.seat = None;
        self.revision = self.revision.wrapping_add(1);
    }

    fn refuse(&mut self) {
        self.bad_code = Some(self.input.revision());
    }

    fn refused(&self) -> bool {
        self.bad_code == Some(self.input.revision())
    }

    fn dismiss(&mut self) {
        self.advance();
        self.name = None;
        self.show_code = false;
        self.input.clear();
        // Leaving the page after confirmation must not unlock the queue.
        if matches!(self.entry, Entry::Looking(_) | Entry::Confirm(_)) {
            self.dropped_lookup = matches!(self.entry, Entry::Looking(_));
            self.entry = Entry::Ready;
        }
    }

    /// The room's settings as they were last asked for, whether or not the room
    /// has answered.
    fn wanted(&self, v: &TogetherView) -> RoomSettings {
        self.wanted.unwrap_or(v.settings)
    }

    pub(crate) fn changed(&mut self, view: Option<Box<TogetherView>>) {
        // An answer to an earlier change does not end the wait for the last one.
        let same = self.view.as_deref().zip(view.as_deref());
        if !same.is_some_and(|(old, new)| {
            old.code == new.code
                && new.host
                && new.phase == Phase::Open
                && self.wanted != Some(new.settings)
        }) {
            self.wanted = None;
        }
        if self
            .view
            .as_ref()
            .zip(view.as_ref())
            .is_some_and(|(old, new)| old.code == new.code && new.phase == Phase::Open)
        {
            // News of the room leaves the menu of somebody who is still there open.
            let seat = self.seat;
            self.advance();
            self.seat = seat;
        } else {
            self.dismiss();
        }
        self.entry = Entry::Ready;
        if self.view.as_ref().map(|v| &v.members) != view.as_ref().map(|v| &v.members) {
            self.roster = self.roster.wrapping_add(1);
            self.seat = None;
        }
        self.view = view;
    }

    fn lookup(&mut self, code: RoomCode) -> Option<RoomAction> {
        if self.view.is_some() || !matches!(self.entry, Entry::Ready) {
            return None;
        }
        self.advance();
        self.dropped_lookup = false;
        self.input.clear();
        let action = RoomAction::Look(code.to_string());
        self.entry = Entry::Looking(code);
        Some(action)
    }

    fn preview(&mut self, peek: &Peek) -> Option<&'static str> {
        self.dropped_lookup = false;
        if !matches!(&self.entry, Entry::Looking(code) if code.as_str() == peek.code) {
            return None;
        }
        self.advance();
        if peek.locked {
            self.entry = Entry::Ready;
            return Some(tr!("That room is locked."));
        }
        self.name = None;
        self.entry = Entry::Confirm(peek.clone());
        None
    }

    fn action(&mut self, intent: Intent) -> Option<RoomAction> {
        if matches!(self.entry, Entry::Starting | Entry::Joining) {
            return None;
        }
        let Some(v) = self.view.as_deref() else {
            return match (intent, &self.entry) {
                (Intent::Start, Entry::Ready) => {
                    self.entry = Entry::Starting;
                    self.dropped_lookup = false;
                    self.input.clear();
                    Some(RoomAction::Start)
                }
                (Intent::Join, Entry::Confirm(peek)) => {
                    let code = peek.code.clone();
                    self.entry = Entry::Joining;
                    Some(RoomAction::Join(code))
                }
                _ => None,
            };
        };
        match intent {
            Intent::Leave => Some(RoomAction::Leave),
            Intent::Rejoin if v.phase == Phase::Lost && v.code.is_some() => {
                self.entry = if v.host {
                    Entry::Starting
                } else {
                    Entry::Joining
                };
                Some(RoomAction::Rejoin)
            }
            Intent::CatchUp if v.phase == Phase::Open && !v.host && !v.following => {
                Some(RoomAction::CatchUp)
            }
            _ if !v.host || v.phase != Phase::Open => None,
            Intent::Remove(index) => {
                let person = v.members.get(index)?;
                (!person.host && v.you.as_ref() != Some(&person.id))
                    .then(|| RoomAction::Remove(person.id.clone()))
            }
            _ => {
                let mut settings = self.wanted(v);
                match intent {
                    Intent::Lock => settings.locked = !settings.locked,
                    Intent::Control(control) => settings.control = control,
                    Intent::Skip => settings.skip_unplayable = !settings.skip_unplayable,
                    _ => return None,
                }
                Some(RoomAction::Settings(settings))
            }
        }
    }

    fn guest(&self) -> bool {
        matches!(self.entry, Entry::Joining)
            || self
                .view
                .as_deref()
                .is_some_and(|v| !v.host && v.phase != Phase::Lost)
    }

    fn route(&self, action: &Action) -> Route {
        if !self.guest() {
            return Route::Local;
        }
        match action {
            Action::Queue(edit) | Action::QueueFrom(edit, ..) => match edit {
                QueueAction::PanelOpen(_)
                | QueueAction::SidePanelOpen(_)
                | QueueAction::ForgetUndo(_)
                | QueueAction::ForgetPicks(_) => Route::Local,
                QueueAction::Extend { .. } => Route::Ignore,
                _ => Route::Details,
            },
            Action::Play { .. }
            | Action::Radio { .. }
            | Action::BackTo { .. }
            | Action::PlayNext(_)
            | Action::AddToQueue(_)
            | Action::SetShuffle(_)
            | Action::SetRepeat(_) => Route::Details,
            Action::Toggle | Action::Next | Action::Previous | Action::SeekTo(_)
                if matches!(self.entry, Entry::Joining) =>
            {
                Route::Ignore
            }
            Action::Toggle => Route::Toggle,
            Action::Next => Route::Next,
            Action::Previous => Route::Previous,
            Action::SeekTo(to) => Route::Seek(*to),
            _ => Route::Local,
        }
    }
}

#[derive(Debug, PartialEq)]
enum Route {
    Local,
    Details,
    Ignore,
    Toggle,
    Next,
    Previous,
    Seek(Duration),
}

/// A paused guest still shares the queue. Lost guests play alone until reconnect.
pub(crate) fn following(s: &State) -> bool {
    s.rooms.guest()
}

/// Why playback speed, crossfade and skip silence can't be changed now.
pub(crate) const PACED: &str = /* tr */ "Off while listening together";

/// Playback speed, crossfade and skip silence are off for the others in the room.
pub(crate) fn paced(s: &State) -> bool {
    following(s) || s.rooms.view.as_deref().is_some_and(|v| v.room_pace)
}

/// Why the playback speed can't be changed now.
pub(crate) fn speed_off(s: &State) -> Option<String> {
    paced(s).then(|| s.tr(PACED))
}

pub(crate) fn controls_hidden(s: &State) -> bool {
    following(s)
        && s.rooms
            .view
            .as_deref()
            .is_none_or(|v| v.settings.control == Control::Host)
}

pub(crate) fn dismiss(s: &mut State) {
    s.rooms.dismiss();
}

pub(crate) fn details(s: &mut State) {
    s.withdraw_of(Topic::Room);
    if s.page != Page::Room {
        s.navigate(Page::Room);
    }
}

/// Refusing a pick must leave the page, the room and the host's queue alone.
pub(crate) fn blocked_pick(s: &mut State) {
    if following(s) {
        let message = said(tr!("Leave the room to play your own music.")).topic(Topic::Room);
        let revision = s.rooms.revision;
        let open = move |s: &mut State| {
            if s.rooms.revision == revision && following(s) {
                details(s);
            }
        };
        s.tell(if s.page == Page::Room {
            message
        } else {
            message.button("room-details", s.tr("Room details"), false, open)
        });
    }
}

fn said(text: impl Into<String>) -> Message {
    Message::new(text).glyph(Glyph::People)
}

/// Return true only if the caller should send the original action and update its
/// local projection. Guest transports go straight to the controller's together_press.
pub(crate) fn permit(s: &mut State, action: &Action) -> bool {
    let press = match s.rooms.route(action) {
        Route::Local => return true,
        Route::Ignore => return false,
        Route::Details => {
            blocked_pick(s);
            return false;
        }
        Route::Toggle => Action::Toggle,
        Route::Next => Action::Next,
        Route::Previous => Action::Previous,
        Route::Seek(to) => Action::SeekTo(
            s.current()
                .and_then(|t| t.duration)
                .map_or(to, |d| to.min(d)),
        ),
    };
    if s.transport.actions.send(press).is_err() {
        s.notice(tr!("The player stopped working. Restart featherplay."));
    }
    false
}

fn available(s: &State) -> bool {
    !cfg!(any(test, feature = "probe")) && !s.settings.listen_together_relay.trim().is_empty()
}

fn lookup(s: &mut State, code: RoomCode) {
    if s.rooms.view.is_some() {
        s.tell(said(tr!("Leave this room before joining another.")));
    } else if !available(s) {
        s.tell(said(tr!("Listen together isn't available right now")));
    } else if let Some(action) = s.rooms.lookup(code)
        && !s.send(Action::Together(action))
    {
        s.rooms.entry = Entry::Ready;
    }
}

#[cfg(any(test, not(feature = "probe")))]
fn desktop_code(code: u64) -> Option<RoomCode> {
    RoomCode::from_number(u32::try_from(code).ok()?)
}

#[cfg(not(feature = "probe"))]
pub(crate) fn invite(s: &mut State, code: u64) {
    if let Some(code) = desktop_code(code) {
        // The question comes where one is. Nothing changes until it is answered.
        lookup(s, code);
    }
}

fn save_name(s: &mut State) -> bool {
    let Some(edit) = &s.rooms.name else {
        return true;
    };
    let name = clean_name(&edit.text);
    if name != s.settings.listen_together_name {
        if !s.send(Action::Together(RoomAction::Name(name.clone()))) {
            return false;
        }
        s.settings.listen_together_name = name;
    }
    s.rooms.name = None;
    true
}

/// What the rooms one starts begin with. It holds for the room that is open too,
/// if that is one's own.
pub(crate) fn set_defaults(s: &mut State, edit: impl FnOnce(&mut RoomSettings)) {
    let mine = s.rooms.view.as_deref().filter(|v| v.host);
    let mut value = match mine {
        Some(v) if v.phase == Phase::Open => s.rooms.wanted(v),
        _ => RoomSettings {
            control: if s.settings.listen_together_everyone {
                Control::Everyone
            } else {
                Control::Host
            },
            skip_unplayable: s.settings.listen_together_skip_unplayable,
            locked: mine.is_some_and(|v| v.settings.locked),
        },
    };
    edit(&mut value);
    if s.send(Action::Together(RoomAction::Settings(value))) {
        wants(s, value);
    }
}

/// This was sent, and the next change goes onto it.
fn wants(s: &mut State, value: RoomSettings) {
    s.settings.listen_together_everyone = value.control == Control::Everyone;
    s.settings.listen_together_skip_unplayable = value.skip_unplayable;
    let room = s.rooms.view.as_deref();
    s.rooms.wanted = room
        .is_some_and(|v| v.host && v.phase == Phase::Open)
        .then_some(value);
}

fn perform(s: &mut State, intent: Intent) {
    if matches!(intent, Intent::Start | Intent::Join | Intent::Rejoin) {
        if !available(s) {
            s.tell(said(tr!("Listen together isn't available right now")));
            return;
        }
        if !save_name(s) {
            return;
        }
    }
    let was_guest = following(s);
    let Some(action) = s.rooms.action(intent) else {
        return;
    };
    s.rooms.advance();
    let settings = match &action {
        RoomAction::Settings(value) => Some(*value),
        _ => None,
    };
    if !s.send(Action::Together(action)) {
        s.rooms.entry = Entry::Ready;
        return;
    }
    if !was_guest && following(s) {
        s.transport.catalog.replace_queue();
    }
    if let Some(value) = settings {
        wants(s, value);
    }
}

fn host(v: &TogetherView) -> &str {
    v.members
        .iter()
        .find(|m| m.host)
        .map_or_else(|| tr!("Host"), |m| m.name.as_str())
}

/// Who leads the room.
pub(crate) fn host_name(s: &State) -> String {
    s.rooms
        .view
        .as_deref()
        .map_or_else(|| s.tr("Host"), |v| host(v).to_owned())
}

pub(crate) fn event(s: &mut State, event: &UiEvent) {
    match event {
        UiEvent::Together(view) => {
            let was_guest = following(s);
            // Status and roster updates are harmless. Never show or activate a
            // previous room's action after leaving, rejoining or changing roles.
            if s.tells_of(Topic::Room)
                && !s
                    .rooms
                    .view
                    .as_ref()
                    .zip(view.as_ref())
                    .is_some_and(|(old, new)| {
                        old.code == new.code
                            && old.you == new.you
                            && !new.host
                            && new.phase != Phase::Lost
                    })
            {
                s.withdraw_of(Topic::Room);
            }
            if let Some(v) = view
                && v.host_away
                && s.rooms.view.as_ref().is_none_or(|old| !old.host_away)
            {
                s.tell(said(tr!("Waiting for {} to come back…", host(v))));
            }
            s.rooms.changed(view.clone());
            if !was_guest && following(s) {
                s.transport.catalog.replace_queue();
            }
        }
        UiEvent::TogetherNotice(n) => notice(s, n),
        UiEvent::Account { .. }
        | UiEvent::Identity(_)
        | UiEvent::AskIdentity
        | UiEvent::Unreachable => s.withdraw_of(Topic::Room),
        _ => {}
    }
}

fn music_continues(s: &State) -> bool {
    s.player
        .as_ref()
        .is_some_and(|p| p.audible && p.current.is_some())
}

fn lost(s: &State) -> String {
    if music_continues(s) {
        s.tr("Lost the room. Your music keeps playing.")
    } else {
        s.tr("Lost the room")
    }
}

fn notice(s: &mut State, n: &Notice) {
    use Notice::*;
    if matches!(
        n,
        Unavailable | NoRoom | Full | Locked | Removed | RateLimited | Update
    ) {
        if std::mem::take(&mut s.rooms.dropped_lookup) {
            return;
        }
        s.rooms.entry = Entry::Ready;
        s.rooms.advance();
    }
    // What the person has to do something about stays.
    let failed = matches!(
        n,
        NoRoom | Full | Locked | Removed | RateLimited | Update | Lost
    );
    let text = match n {
        Ask(peek) => {
            if let Some(error) = s.rooms.preview(peek) {
                s.notice(error);
            } else if matches!(s.rooms.entry, Entry::Confirm(_)) && s.rooms.name.is_none() {
                let name = s.settings.listen_together_name.clone();
                s.rooms.name = Some(TextEdit::new(name));
            }
            return;
        }
        Unavailable => tr!("Listen together isn't available right now").to_owned(),
        NoRoom if s.page == Page::Room && s.rooms.view.is_none() => {
            s.rooms.refuse();
            return;
        }
        NoRoom => tr!("No room with that code. Check it with your friend, or ask for the link.")
            .to_owned(),
        Full => tr!("That room is full.").to_owned(),
        Locked => tr!("That room is locked.").to_owned(),
        Removed => tr!("The host removed you from this room.").to_owned(),
        RateLimited => tr!("Too many tries. Wait a minute and try again.").to_owned(),
        Update => tr!("Listen together needs a newer featherplay.").to_owned(),
        Joined(name) => tr!("{} joined", name),
        HostPaused(name) => tr!("{} paused the room.", name),
        PausedForYou => tr!("Paused for you. The room plays on.").to_owned(),
        OtherCopy => tr!("Playing another copy of this song").to_owned(),
        Ended { reason, .. } if reason == "removed" => {
            tr!("The host removed you from this room.").to_owned()
        }
        Ended { reason, host } if reason != "idle" => {
            if music_continues(s) {
                tr!("{} ended the room. The music keeps playing here.", host)
            } else {
                tr!("{} ended the room.", host)
            }
        }
        Ended { .. } | Gone if music_continues(s) => {
            s.tr("The room ended. The music keeps playing here.")
        }
        Ended { .. } | Gone => s.tr("The room ended."),
        Lost => lost(s),
        HostControls => tr!(
            "Only {} can pause and skip",
            s.rooms.view.as_deref().map_or(tr!("Host"), host)
        ),
        RoomQueue => return blocked_pick(s),
    };
    let message = said(text);
    s.tell(if failed { message.failed() } else { message });
}

/// A room of three, for the probe and the tests.
#[cfg(any(test, feature = "probe"))]
pub(crate) fn preview(host: bool, phase: Phase) -> Box<TogetherView> {
    use featherplay_integrations::together::Member;
    let person = |id: &str, host| Member {
        id: id.into(),
        name: "Sam".into(),
        host,
    };
    Box::new(TogetherView {
        phase,
        host,
        code: Some("ABCD-2345".into()),
        link: None,
        you: Some(if host { "a" } else { "b" }.into()),
        members: vec![person("a", true), person("b", false), person("c", false)],
        settings: Default::default(),
        host_away: false,
        host_due: None,
        following: true,
        catching_up: false,
        sitting_out: None,
        other_copy: false,
        cant_hear: vec![],
        suggest_lock: false,
        rejoin_due: None,
        room_pace: false,
    })
}
