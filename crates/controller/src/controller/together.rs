//! Listen together: rooms through the relay (`featherplay_integrations::together`).
//!
//! Host-led: the host's featherplay sends its state when it changes (another song, play or
//! pause, a seek, its position drifting a second from what it last said, its Up next), never
//! as a tick. A guest's featherplay plays the room's song itself, with the host's next songs
//! queued behind it, and seeks when it drifts more than `DRIFT` from where the host is now
//! (`catching_up` until it's back within `SETTLED`). A guest's Pause pauses only them, as the
//! sleep timer's or a lost output's does (`pause_here`), and Catch up follows the host again;
//! Next, Previous and seeking go to the host when the room lets everyone control, and do
//! nothing otherwise, as does Play while the host is paused
//! (the guest keeps following). The guest leaves before picking their own music.
//!
//! In a room a guest's timing settings follow the room: speed, skip silence and crossfade
//! are off, autoplay doesn't run past the host's queue, and SponsorBlock doesn't skip (the
//! host's skips arrive as its position jumping). EQ, volume and the rest stay their own. The
//! room's songs are the host's pick, so a guest's listening filters (blocked artists, Skip
//! explicit songs, Skip songs marked Not for me) don't pass over them, as a song they pick
//! themselves still plays.
//!
//! The host's speed, crossfade and skip silence rest too while someone listens along
//! (`at_room_pace`): a guest can't follow another speed but by seeking, a fade cuts their
//! song's end, and skipped silence jumps the host ahead of them. The settings are never
//! written for it, so the host's own come back when the last guest goes or the room closes.
//! A guest who drops out looks to the host like one who leaves, so the room's pace outlasts
//! the last guest by a moment (`Room::alone_at`), in case they come back.
//!
//! A song a guest can't play (not available in their country) is looked for again: the
//! video's song or music video, then a search by title and artists, each copy within a few
//! seconds of its length. With none, the guest sits it out and rejoins at the next song. The
//! host hears of it, and skips the song when its room says so and more than half of the
//! guests can't play it (the relay counts one report per guest), so one guest can't skip
//! songs for everyone.
//!
//! The host removes someone by their member token: their featherplay can't come back to
//! the room with it, but a fresh join could, so the host's details then suggest the lock.
//!
//! The connection: lost, it's tried again quickly for `RECONNECT` (the music keeps playing),
//! then the room is "lost" (a guest plays alone) and it's still tried, further apart
//! (`retry_delay`), until it's back or the relay says the room is over; Rejoin tries at once.
//! When the host goes, the relay waits two minutes for it and says how long it still waits
//! (`TogetherView::host_due`, which the window counts down); when the room ends, guests keep
//! playing with the room's queue.

use std::time::{Duration, Instant};

use featherplay_core::model::{ArtistRef, RepeatMode, Track, TrackId, VideoType};
use featherplay_core::player::{Input, Status};
use featherplay_integrations::together::socket::{self, Event, Peek, Refusal, Target};
use featherplay_integrations::together::{
    ClientMsg, Command, Control, Member, PlayState, RelayMsg, RoomCode, RoomSettings, RoomTrack,
    UP_NEXT, Welcome, clean_name, is_cover, is_video_id,
};
use featherplay_ytm::SearchFilter;
use tokio::sync::mpsc;

use super::room_songs::Waiting;
use super::{Controller, Msg, UiEvent};

/// A guest this far from the host seeks to it.
pub const DRIFT: Duration = Duration::from_millis(1500);
/// Back within this, a guest isn't catching up any more.
const SETTLED: Duration = Duration::from_millis(500);
/// After a seek, a guest waits this long before it measures again (the stream restarts).
const SEEK_COOLDOWN: Duration = Duration::from_secs(3);
/// A guest loads another song at most this often: a host changing songs faster (or a bad
/// one) would otherwise make each guest ask YouTube for a stream, and maybe search for
/// copies, several times a second. The latest song loads when the gap is over.
const LOAD_GAP: Duration = Duration::from_secs(2);
/// The host's position this far from what it last said is sent again.
const HOST_DRIFT: Duration = Duration::from_secs(1);
/// The host sends at most one state this often (the relay takes four messages a second).
const HOST_GAP: Duration = Duration::from_millis(300);
/// How long a lost connection is tried again quickly before the room counts as lost (it's
/// still tried after, further apart: `retry_delay`).
pub const RECONNECT: Duration = Duration::from_secs(30);
/// How long a host's own speed, crossfade and skip silence wait after the last guest went.
/// The relay doesn't say whether a guest left or their connection dropped; within 10 s a
/// dropped one has tried three times to come back (1, 3 and 7 s after, `retry_delay`), so
/// the host's music doesn't change its speed back and forth.
const GUEST_BACK: Duration = Duration::from_secs(10);
/// A copy of a song this close in length counts as the same recording.
const SAME_LENGTH: Duration = Duration::from_secs(4);
/// The relay's largest state message (2048), with room to spare, in UTF-16 units: the relay
/// measures a message as JavaScript does, so an emoji or another character past U+FFFF
/// counts twice.
const MAX_STATE: usize = 2000;
/// Quitting, how long the room's leave may take to reach the relay (`together_left`).
pub(super) const LEAVE_WAIT: Duration = Duration::from_millis(1500);

/// What the window asks of rooms.
#[derive(Clone, Debug, PartialEq)]
pub enum TogetherAction {
    /// Start a room, this PC its host.
    Start,
    /// A code or a link typed, pasted or opened: ask the relay whose room it is, for the
    /// window to ask "Join Ana's room?" (`TogetherNotice::Ask`). Never joins by itself.
    Look(String),
    /// Join after the window asked.
    Join(String),
    /// Leave; the host ends the room.
    Leave,
    /// A guest who paused or picked other music follows the host again.
    CatchUp,
    /// After "Lost the room": try the same room again.
    Rejoin,
    /// The host removes someone (by member id).
    Remove(String),
    /// The host's room settings: who controls, skipping songs someone can't hear, the lock.
    Settings(RoomSettings),
    /// The name for rooms (cleaned, saved in the settings).
    Name(String),
}

/// Where a room's connection is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Connecting,
    Open,
    /// The connection dropped; tried again quickly for `RECONNECT`.
    Reconnecting,
    /// Tried for `RECONNECT`: a guest plays alone. Still tried now and then (`retry_delay`),
    /// and Rejoin tries at once.
    Lost,
}

/// A guest sitting a song out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SitOut {
    /// Not available here: another copy is being looked for.
    Looking,
    /// No copy found: back at the next song.
    NoCopy,
}

/// The room as the window shows it (the pill, the details, the share sheet).
#[derive(Clone, Debug, PartialEq)]
pub struct TogetherView {
    pub phase: Phase,
    pub code: Option<String>,
    /// The link to send (`JOIN_LINK` plus the code).
    pub link: Option<String>,
    pub host: bool,
    /// This person's member id.
    pub you: Option<String>,
    pub members: Vec<Member>,
    pub settings: RoomSettings,
    /// The host's connection dropped: "Waiting for Alex to come back… 1:52".
    pub host_away: bool,
    /// While the host is away: when the relay ends the room if it isn't back (as the relay
    /// said it, so the window counts down without asking).
    pub host_due: Option<Instant>,
    /// A guest: follows the host (false after their own Pause or picking other music: Catch
    /// up).
    pub following: bool,
    /// A guest seeking to where the host is.
    pub catching_up: bool,
    pub sitting_out: Option<SitOut>,
    /// A guest playing another copy of the room's song.
    pub other_copy: bool,
    /// The host: who can't hear the current song (member ids).
    pub cant_hear: Vec<String>,
    /// The host removed someone while the room was open: "Lock the room to keep them out".
    pub suggest_lock: bool,
    /// A guest sitting a song out: when the host's song ends, so they rejoin ("in 2:31"),
    /// while the host plays a song of known length (`None` otherwise). Filled as the view is
    /// sent, from what the host last said.
    pub rejoin_due: Option<Instant>,
    /// Speed, crossfade and skip silence are off here for the others in the room
    /// (`at_room_pace`). Filled as the view is sent.
    pub room_pace: bool,
}

/// A room's news, for toasts and dialogs.
#[derive(Clone, Debug, PartialEq)]
pub enum TogetherNotice {
    /// "Join Ana's room?": the answer to `Look`.
    Ask(Peek),
    /// "Listen together isn't available right now": the relay is down, out of its quota, or
    /// rooms are off (no relay set).
    Unavailable,
    NoRoom,
    Full,
    Locked,
    Removed,
    RateLimited,
    /// The relay or this featherplay needs an update.
    Update,
    Joined(String),
    /// The host paused the room, or a guest came into a room the host has paused: "Ana
    /// paused the room."
    HostPaused(String),
    /// A guest's own Pause, or one the room didn't ask for (`Controller::pause_here`):
    /// "Paused for you. The room plays on." + Catch up.
    PausedForYou,
    /// Playing another copy of the room's song.
    OtherCopy,
    /// The room ended (`host_left`, `host_gone`, `idle`), by this host's name.
    Ended {
        reason: String,
        host: String,
    },
    /// "Lost the room. Your music keeps playing." + Rejoin.
    Lost,
    /// Trying to get back, the relay said it has no such room any more: it ended while this
    /// featherplay couldn't reach it ("The room ended").
    Gone,
    /// A guest's press while only the host controls.
    HostControls,
    /// A guest tried to replace or edit the host's queue.
    RoomQueue,
}

/// The host's state as a guest last heard it, and when.
#[derive(Clone, Debug)]
pub(super) struct Follow {
    pub state: PlayState,
    pub at: Instant,
}

impl Follow {
    /// What's left of the host's song at `now`, while it plays and its length is known.
    pub fn song_left(&self, now: Instant) -> Option<Duration> {
        if !self.state.playing {
            return None;
        }
        let len = Duration::from_millis(self.state.track.as_ref()?.duration_ms?);
        Some(len.saturating_sub(self.expected(now)))
    }

    /// Where the host is at `now`.
    pub fn expected(&self, now: Instant) -> Duration {
        let at = Duration::from_millis(self.state.position_ms);
        if !self.state.playing {
            return at;
        }
        let p = at + now.saturating_duration_since(self.at);
        match self.state.track.as_ref().and_then(|t| t.duration_ms) {
            Some(len) => p.min(Duration::from_millis(len)),
            None => p,
        }
    }
}

/// A guest's player, as the plan needs it.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Local {
    pub current: Option<TrackId>,
    pub playing: bool,
    pub loading: bool,
    pub position: Duration,
}

/// What a guest does to follow.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Plan {
    Nothing,
    /// Load the room's song (`id`: it, or another copy) at `at`, playing or paused.
    Load {
        id: TrackId,
        at: Duration,
        playing: bool,
    },
    Seek(Duration),
    Play(bool),
    /// Another song, but one loaded less than `LOAD_GAP` ago: tried again when the gap ends
    /// (`load_due`).
    Wait,
}

/// How a guest follows `follow`, playing `wanted` for its song, at `now` (`cooled`: no seek
/// lately; `load_ok`: no song loaded within `LOAD_GAP`).
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn guest_plan(
    follow: &Follow,
    wanted: Option<&TrackId>,
    local: &Local,
    now: Instant,
    cooled: bool,
    load_ok: bool,
) -> Plan {
    guest_plan_ref(
        follow,
        wanted.map(|id| id.0.as_str()),
        local.current.as_ref().map(|id| id.0.as_str()),
        local.playing,
        local.loading,
        local.position,
        now,
        cooled,
        load_ok,
    )
}

#[allow(clippy::too_many_arguments)]
fn guest_plan_ref(
    follow: &Follow,
    wanted: Option<&str>,
    current: Option<&str>,
    playing: bool,
    loading: bool,
    position: Duration,
    now: Instant,
    cooled: bool,
    load_ok: bool,
) -> Plan {
    let Some(wanted) = wanted else {
        return if playing {
            Plan::Play(false)
        } else {
            Plan::Nothing
        };
    };
    let expected = follow.expected(now);
    if current != Some(wanted) {
        // Over by the host's clock (a host gone quiet): the guest's queue, the host's next
        // songs, plays on until the host says where it is, rather than the song's end
        // loading again each `LOAD_GAP`.
        let len = follow.state.track.as_ref().and_then(|t| t.duration_ms);
        if follow.state.playing && len.is_some_and(|l| expected >= Duration::from_millis(l)) {
            return Plan::Nothing;
        }
        if !load_ok {
            return Plan::Wait;
        }
        return Plan::Load {
            id: TrackId(wanted.to_owned()),
            at: expected,
            playing: follow.state.playing,
        };
    }
    if playing != follow.state.playing {
        return Plan::Play(follow.state.playing);
    }
    if loading || !cooled {
        return Plan::Nothing;
    }
    if position.abs_diff(expected) > DRIFT {
        return Plan::Seek(expected);
    }
    Plan::Nothing
}

/// Whether a guest requeues the host's changed Up next now (`changed`), and whether it waits
/// for `LOAD_GAP` to: a queue edit resolves the next song again, so it's paced as loads are.
/// A load (`plan`) queues it anyway.
pub(super) fn requeue_plan(changed: bool, load_ok: bool, plan: &Plan) -> (bool, bool) {
    let now = changed && load_ok;
    (now, changed && !now && !matches!(plan, Plan::Load { .. }))
}

/// When a guest's load or Up next held back by `LOAD_GAP` (after its last load, `loaded`)
/// is tried again.
pub(super) fn load_due(loaded: Option<Instant>) -> Option<Instant> {
    loaded.map(|t| t + LOAD_GAP)
}

/// How long a lost connection waits before its next try, lost for `lost_for` after `tries`
/// tries: 1, 2, 4, then 8 s apart within `window` (`RECONNECT`); after that, half the time
/// it's been lost, from half the window to twice it (15 s to a minute), so a relay that's
/// down costs a request a minute and one back is found within a minute.
pub(super) fn retry_delay(window: Duration, lost_for: Duration, tries: u32) -> Duration {
    if lost_for < window {
        Duration::from_secs(1 << tries.min(3))
    } else {
        (lost_for / 2).clamp(window / 2, window * 2)
    }
}

/// What the host last sent.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Sent {
    pub track: Option<String>,
    pub playing: bool,
    pub position: Duration,
    pub up_next: Vec<String>,
    /// Before cutting the message to size, so omitted artwork never causes a resend loop.
    covers: Vec<Option<String>>,
    pub at: Instant,
}

fn host_drifted(sent: &Sent, position: Duration, at: Instant) -> bool {
    let projected = if sent.playing {
        sent.position + at.saturating_duration_since(sent.at)
    } else {
        sent.position
    };
    position.abs_diff(projected) > HOST_DRIFT
}

/// While the host's last send (`sent_at`) is less than `HOST_GAP` before `now`: when the gap
/// ends, for a change to be sent then.
pub(super) fn host_gap_end(sent_at: Instant, now: Instant) -> Option<Instant> {
    let end = sent_at + HOST_GAP;
    (now < end).then_some(end)
}

/// Whether the host's state now (`now_state`) needs sending after `sent`.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn host_should_send(sent: Option<&Sent>, now_state: &Sent) -> bool {
    let Some(sent) = sent else {
        return true;
    };
    if sent.track != now_state.track
        || sent.playing != now_state.playing
        || sent.up_next != now_state.up_next
        || sent.covers != now_state.covers
    {
        return true;
    }
    host_drifted(sent, now_state.position, now_state.at)
}

/// The host skips a song guests can't play when its room says so and more than half of the
/// room's `guests` reported it (`reports`, one per guest): one guest can't skip for everyone,
/// and sits the song out instead.
pub(super) fn skip_unplayable(settings: RoomSettings, reports: u32, guests: u32) -> bool {
    settings.skip_unplayable && reports.saturating_mul(2) > guests
}

/// The room's song from a track: long text cut, covers only from YouTube's image hosts.
pub(super) fn room_track(t: &Track, full: bool) -> RoomTrack {
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    RoomTrack {
        id: t.id.0.clone(),
        title: cut(&t.title, if full { 200 } else { 100 }),
        artists: t
            .artists
            .iter()
            .take(if full { 4 } else { 2 })
            .map(|a| cut(&a.name, 100))
            .collect(),
        album: full
            .then(|| t.album.as_ref().map(|a| cut(&a.title, 200)))
            .flatten(),
        duration_ms: t.duration.map(|d| d.as_millis() as u64),
        thumbnail: t.thumbnail.as_ref().filter(|u| is_cover(u)).cloned(),
    }
}

/// Match by video id even across repeats, reorders and a natural advance.
fn with_cover<'a>(state: &'a PlayState, id: &str) -> Option<&'a RoomTrack> {
    state
        .track
        .iter()
        .chain(&state.up_next)
        .find(|t| t.id == id && t.thumbnail.is_some())
}

/// A cover can be omitted to fit the relay limit. Check repeats in this message
/// before carrying over older art, even when the missing copy is the current song.
fn fill_covers(state: &mut PlayState, previous: Option<&PlayState>) {
    let mut missing = [const { None }; UP_NEXT + 1];
    for (t, slot) in state.track.iter().chain(&state.up_next).zip(&mut missing) {
        if t.thumbnail.is_none() {
            *slot = with_cover(state, &t.id)
                .or_else(|| with_cover(previous?, &t.id))
                .and_then(|src| src.thumbnail.clone());
        }
    }
    let tracks = state.track.iter_mut().chain(&mut state.up_next);
    for (t, cover) in tracks.zip(missing) {
        if cover.is_some() {
            t.thumbnail = cover;
        }
    }
}

/// A track to play from the room's song, in the host's words (`VideoType::Room`).
pub(super) fn track_of(r: &RoomTrack) -> Track {
    Track {
        id: TrackId(r.id.clone()),
        title: r.title.clone(),
        artists: r
            .artists
            .iter()
            .map(|a| ArtistRef {
                id: None,
                name: a.clone(),
            })
            .collect(),
        album: None,
        duration: r.duration_ms.map(Duration::from_millis),
        video_type: VideoType::Room,
        thumbnail: r.thumbnail.clone(),
        like: featherplay_core::model::LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        explicit: false,
        library: None,
    }
}

/// Never lose a song to an optional Up next cover. Shed the furthest covers first.
pub(super) fn state_message(state: PlayState) -> ClientMsg {
    let mut msg = ClientMsg::State(state);
    loop {
        let len = serde_json::to_string(&msg).map_or(0, |s| s.encode_utf16().count());
        let ClientMsg::State(s) = &mut msg else {
            return msg;
        };
        if len <= MAX_STATE {
            return msg;
        }
        if let Some(t) = s.up_next.iter_mut().rfind(|t| t.thumbnail.is_some()) {
            t.thumbnail = None;
        } else if s.up_next.pop().is_none() {
            // Even the current song alone can overflow with escaped text or emoji.
            let Some(t) = s.track.as_mut() else {
                return msg;
            };
            if t.album.take().is_none() && t.artists.pop().is_none() {
                if t.title.is_empty() {
                    return msg;
                }
                t.title = t.title.chars().take(t.title.chars().count() / 2).collect();
            }
        }
    }
}

/// Copies of `song` other than those tried, in order: its counterpart first, then search
/// results within `SAME_LENGTH` of its length.
pub(super) fn copies(
    song: &RoomTrack,
    counterpart: Option<Track>,
    found: Vec<Track>,
    tried: &[TrackId],
) -> Vec<Track> {
    let len = song.duration_ms.map(Duration::from_millis);
    let close = |t: &Track| match (len, t.duration) {
        (Some(a), Some(b)) => a.abs_diff(b) <= SAME_LENGTH,
        _ => true,
    };
    let mut out: Vec<Track> = Vec::new();
    for mut t in counterpart.into_iter().chain(found) {
        if t.id.0 != song.id
            && !tried.contains(&t.id)
            && is_video_id(&t.id.0)
            && close(&t)
            && !out.iter().any(|o| o.id == t.id)
        {
            // Both the search and the room's spare copies can outlive a login.
            // Match the account-neutral tracks received directly from the host.
            t.clear_account_data();
            out.push(t);
            if out.len() == 4 {
                break;
            }
        }
    }
    out
}

/// A room this featherplay is in.
pub(super) struct Room {
    code: Option<RoomCode>,
    /// The host's token, or this guest's member token, sent again on a reconnect.
    token: Option<String>,
    out: mpsc::UnboundedSender<ClientMsg>,
    /// The task of the socket `out` goes to.
    socket: Option<tokio::task::JoinHandle<()>>,
    view: TogetherView,
    /// The host's last state sent.
    sent: Option<Sent>,
    /// A guest: the host's state.
    follow: Option<Follow>,
    /// A matching current song can still belong to a personal radio or playlist.
    owns_queue: bool,
    /// A guest: the up next last queued, by id.
    queued: Vec<String>,
    /// A guest: the copy played for the room's song (`None`: the song itself).
    copy: Option<(String, Track)>,
    /// A guest: the copies tried for the room's song, and those left to try.
    tried: Vec<TrackId>,
    left: Vec<Track>,
    seeked: Option<Instant>,
    /// A guest: when it last loaded the room's song. The host: when a guest's Next or Previous
    /// last changed its song.
    loaded: Option<Instant>,
    /// A check held back until then, which runs once without the tick (the tick stops while
    /// paused): the host's change within `HOST_GAP` of its last send, or a guest's load or
    /// Up next waiting for `LOAD_GAP`. Each check sets it again, or clears it, so nothing a
    /// guest does meanwhile (a pause, other music, sitting out, the room lost) leaves a
    /// timer running.
    due: Option<Instant>,
    /// The host, its last guest gone a moment ago: when its own speed and crossfade come back.
    alone_at: Option<Instant>,
    /// A guest paused while the room was paused or lost: they're told once it plays on.
    untold: bool,
    /// When the connection dropped, and how many tries since.
    lost: Option<(Instant, u32)>,
}

impl Room {
    /// Who is in the room now. The host's last guest gone, it keeps the room's pace for
    /// `wait` more: their connection may only have dropped, which the relay doesn't say.
    fn set_members(&mut self, members: Vec<Member>, wait: Duration) {
        let guests = |members: &[Member]| members.iter().any(|m| !m.host);
        if guests(&members) {
            self.alone_at = None;
        } else if guests(&self.view.members) {
            self.alone_at = Some(Instant::now() + wait);
        }
        self.view.members = members;
    }

    /// Someone listens along, or did a moment ago.
    fn has_guests(&self) -> bool {
        self.alone_at.is_some() || self.view.members.iter().any(|m| !m.host)
    }

    /// Sitting out: when the host's song ends (see `TogetherView::rejoin_due`).
    fn rejoin_due(&self, now: Instant) -> Option<Instant> {
        self.view.sitting_out.as_ref()?;
        Some(now + self.follow.as_ref()?.song_left(now)?)
    }

    /// The host's new state: a new song clears what was tried for the last.
    fn follow(&mut self, mut state: PlayState, age_ms: u64) {
        fill_covers(&mut state, self.follow.as_ref().map(|f| &f.state));
        let changed = self
            .follow
            .as_ref()
            .and_then(|f| f.state.track.as_ref())
            .map(|t| &t.id)
            != state.track.as_ref().map(|t| &t.id);
        let at = Instant::now()
            .checked_sub(Duration::from_millis(age_ms.min(60_000)))
            .unwrap_or_else(Instant::now);
        self.follow = Some(Follow { state, at });
        if changed {
            self.copy = None;
            self.tried.clear();
            self.left.clear();
            self.view.sitting_out = None;
            self.view.other_copy = false;
        }
    }

    /// What a guest plays for the room's song: a copy, or the song (borrowed id).
    fn wanted_id(&self) -> Option<&str> {
        let song = self.follow.as_ref()?.state.track.as_ref()?;
        Some(
            self.copy
                .as_ref()
                .map_or(song.id.as_str(), |(_, c)| c.id.0.as_str()),
        )
    }
}

/// The controller's rooms: at most one, and a number for each connection so a closed one's
/// late events are ignored.
pub(super) struct Together {
    room: Option<Room>,
    /// A guest suspends local shuffle and repeat while the host orders the queue.
    local_order: Option<(bool, RepeatMode)>,
    generation: u64,
    /// The member tokens of the rooms this featherplay was a guest in since it started (in
    /// memory only), so joining one of them again is the same person to its relay.
    tokens: Vec<(RoomCode, String)>,
    /// The latest code looked up (`TogetherAction::Look`), by number: only its answer is
    /// told, so a slower one asked before it (then cancelled in the window) can't take its
    /// place.
    look: u64,
    /// How long a lost connection is tried again quickly (`RECONNECT`; shorter in tests).
    reconnect: Duration,
    /// How long the last guest is waited for (`GUEST_BACK`; shorter in tests).
    guest_back: Duration,
    /// The socket telling the relay this featherplay left (`together_leave`), which quitting
    /// waits for.
    leaving: Option<tokio::task::JoinHandle<()>>,
}

impl Default for Together {
    fn default() -> Self {
        Together {
            room: None,
            local_order: None,
            generation: 0,
            tokens: Vec::new(),
            look: 0,
            reconnect: RECONNECT,
            guest_back: GUEST_BACK,
            leaving: None,
        }
    }
}

/// Rooms whose member tokens are kept at most.
const TOKENS: usize = 8;

impl Together {
    fn member_token(&self, code: &RoomCode) -> Option<String> {
        self.tokens
            .iter()
            .find(|(c, _)| c == code)
            .map(|(_, t)| t.clone())
    }

    fn keep_token(&mut self, code: RoomCode, token: String) {
        self.tokens.retain(|(c, _)| *c != code);
        self.tokens.push((code, token));
        if self.tokens.len() > TOKENS {
            self.tokens.remove(0);
        }
    }

    pub(super) fn in_room(&self) -> bool {
        self.room
            .as_ref()
            .is_some_and(|r| r.view.phase != Phase::Lost)
    }

    pub fn is_guest(&self) -> bool {
        self.room.as_ref().is_some_and(|r| !r.view.host)
    }

    pub(super) fn guest_in_room(&self) -> bool {
        self.is_guest() && self.in_room()
    }

    /// Speed, crossfade and skip silence are off here: a guest in a room, or a host someone
    /// listens along with.
    pub(super) fn at_room_pace(&self) -> bool {
        self.in_room() && (self.is_guest() || self.room.as_ref().is_some_and(Room::has_guests))
    }

    /// When a held-back check runs (`Room::due`), or a host's own pace comes back.
    pub fn due(&self) -> Option<Instant> {
        let room = self.room.as_ref()?;
        room.due.into_iter().chain(room.alone_at).min()
    }
}

/// A transport press, from the window or the integrations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Press {
    Toggle,
    Next,
    Previous,
    Seek(Duration),
    /// Other music picked (a list, a radio).
    Other,
}

impl Controller {
    /// How long a lost connection is tried again quickly (`RECONNECT`): shorter in tests, so
    /// a lost room comes within seconds. A host waits for its last guest (`GUEST_BACK`) as
    /// much shorter.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn set_together_reconnect(&mut self, window: Duration) {
        self.together.reconnect = window;
        self.together.guest_back = GUEST_BACK.mul_f64(window.div_duration_f64(RECONNECT));
    }

    /// The saved session first, as the app starts.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn restore_test_session(&mut self) {
        if let Some(saved) = featherplay_store::load_session(&self.paths) {
            self.initial.push(Input::Restore(saved.session));
        }
    }

    /// Last.fm on, at `url` (a test's stand-in), without the credential store.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn set_test_lastfm(&mut self, url: &str) {
        let tx = self.tx.clone();
        let reply = std::sync::Arc::new(move |sent| {
            let _ = tx.send(Msg::Scrobbled(sent));
        });
        self.scrobblers.connect_to(&self.paths, url, reply);
    }

    pub(super) fn together_action(&mut self, action: TogetherAction) {
        log!("listen together: {}", action_name(&action));
        if matches!(action, TogetherAction::Start | TogetherAction::Join(_)) {
            self.listened_enough();
        }
        match action {
            TogetherAction::Start => {
                self.together_leave(false);
                self.together_open(Target::Create, true);
            }
            TogetherAction::Look(input) => self.together_look(&input),
            TogetherAction::Join(input) => match RoomCode::parse(&input) {
                Some(code) => {
                    self.together_leave(false);
                    let token = self.together.member_token(&code);
                    let target = Target::Join { code, token };
                    self.together_open(target, false);
                }
                None => self.together_notice(TogetherNotice::NoRoom),
            },
            TogetherAction::Leave => self.together_leave(true),
            TogetherAction::CatchUp => {
                if let Some(room) = self.together.room.as_mut() {
                    if !room.view.host {
                        self.plays_asked += 1;
                    }
                    room.view.following = true;
                }
                self.together_order();
                self.together_follow(true, false);
                self.together_show();
            }
            TogetherAction::Rejoin => {
                let Some(room) = self.together.room.as_mut() else {
                    return;
                };
                let Some(code) = room.code.clone() else {
                    return;
                };
                // Tried quickly again, as a new loss is; a guest follows the host again.
                room.view.phase = Phase::Reconnecting;
                room.view.following = true;
                room.lost = Some((Instant::now(), 0));
                let host = room.view.host;
                let token = room.token.clone();
                // The room counts again (`at_room_pace`): what plays goes by it too.
                self.together_timing();
                self.together_open(Target::Join { code, token }, host);
            }
            TogetherAction::Remove(id) => {
                self.together_send(ClientMsg::Remove { id });
                if let Some(room) = self.together.room.as_mut().filter(|r| r.view.host) {
                    room.view.suggest_lock = !room.view.settings.locked;
                }
                self.together_show();
            }
            TogetherAction::Settings(s) => {
                self.settings.listen_together_everyone = s.control == Control::Everyone;
                self.settings.listen_together_skip_unplayable = s.skip_unplayable;
                self.save_settings();
                if self.together.room.as_ref().is_some_and(|r| r.view.host) {
                    self.together_send(ClientMsg::Settings(s));
                }
            }
            TogetherAction::Name(name) => {
                self.settings.listen_together_name = clean_name(&name);
                self.save_settings();
            }
        }
    }

    /// Applying a file changes the same two choices as Settings. The lock
    /// belongs to the current room and must stay as its host left it.
    pub(super) fn share_room_defaults(&mut self) {
        if let Some(room) = self.together.room.as_ref().filter(|r| r.view.host) {
            self.together_send(ClientMsg::Settings(RoomSettings {
                control: if self.settings.listen_together_everyone {
                    Control::Everyone
                } else {
                    Control::Host
                },
                skip_unplayable: self.settings.listen_together_skip_unplayable,
                locked: room.view.settings.locked,
            }));
        }
    }

    fn relay(&self) -> Option<String> {
        let relay = self.settings.listen_together_relay.trim();
        (!relay.is_empty()).then(|| relay.to_string())
    }

    fn together_look(&mut self, input: &str) {
        self.together.look += 1;
        let look = self.together.look;
        let (Some(relay), Some(code)) = (self.relay(), RoomCode::parse(input)) else {
            let notice = if self.relay().is_none() {
                TogetherNotice::Unavailable
            } else {
                TogetherNotice::NoRoom
            };
            return self.together_notice(notice);
        };
        let tx = self.tx.clone();
        crate::task::spawn_detached(async move {
            let result = socket::peek(&relay, &code).await;
            let _ = tx.send(Msg::TogetherPeek(look, result));
        });
    }

    /// Opening a room by hand retires an earlier invitation. An automatic
    /// reconnect to the current room leaves the latest lookup alone.
    fn together_open(&mut self, target: Target, host: bool) {
        self.together.look += 1;
        self.together_connect(target, Duration::ZERO, host);
    }

    /// Opens a socket for `target` after `delay` (a reconnect waits a little).
    fn together_connect(&mut self, target: Target, delay: Duration, host: bool) {
        let Some(relay) = self.relay() else {
            return self.together_notice(TogetherNotice::Unavailable);
        };
        // A radio requested before joining or while disconnected must not replace the
        // host's song, even if its answer arrives after the guest leaves again.
        if !host && self.together.room.as_ref().is_none_or(|r| r.view.following) {
            self.plays_asked += 1;
        }
        if !host {
            // The guest follows the room. A pending automatic retry of their
            // own song must not start it during or after the handshake.
            self.cancel_recovery();
            self.tune = None;
        }
        self.together.generation += 1;
        let generation = self.together.generation;
        let (out, outbox) = mpsc::unbounded_channel();
        let code = match &target {
            Target::Join { code, .. } => Some(code.clone()),
            Target::Create => None,
        };
        match self.together.room.as_mut() {
            // The last socket's outbox closes with its sender: if that one still waits to
            // connect, it doesn't.
            Some(room) => room.out = out,
            None => {
                self.together.room = Some(Room {
                    code: code.clone(),
                    token: code.as_ref().and_then(|c| self.together.member_token(c)),
                    out,
                    socket: None,
                    view: TogetherView {
                        phase: Phase::Connecting,
                        code: code.as_ref().map(|c| c.to_string()),
                        link: code.as_ref().map(RoomCode::link),
                        host,
                        you: None,
                        members: Vec::new(),
                        settings: RoomSettings::default(),
                        host_away: false,
                        host_due: None,
                        following: true,
                        catching_up: false,
                        sitting_out: None,
                        other_copy: false,
                        cant_hear: Vec::new(),
                        suggest_lock: false,
                        rejoin_due: None,
                        room_pace: false,
                    },
                    sent: None,
                    follow: None,
                    owns_queue: false,
                    queued: Vec::new(),
                    copy: None,
                    tried: Vec::new(),
                    left: Vec::new(),
                    seeked: None,
                    loaded: None,
                    due: None,
                    alone_at: None,
                    untold: false,
                    lost: None,
                });
            }
        }
        self.together_show();
        let name = self.settings.listen_together_name.clone();
        let tx = self.tx.clone();
        let task = crate::task::spawn_boxed(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            // Replaced or left while it waited (`room.out` dropped): nothing to open, so the
            // relay sees no join and leave.
            if outbox.is_closed() && outbox.is_empty() {
                return;
            }
            socket::run(relay, target, name, outbox, move |e| {
                let _ = tx.send(Msg::Together(generation, Box::new(e)));
            })
            .await;
        });
        if let Some(room) = self.together.room.as_mut() {
            room.socket = Some(task);
        }
    }

    fn together_send(&self, msg: ClientMsg) {
        if let Some(room) = &self.together.room {
            let _ = room.out.send(msg);
        }
    }

    /// Leaves the room (`told`: on purpose, so the relay hears it; the host's room ends).
    /// The music keeps playing, the room's queue staying the guest's.
    pub(super) fn together_leave(&mut self, told: bool) {
        let Some(room) = self.together.room.take() else {
            return;
        };
        if told {
            self.together.leaving = if room.view.phase == Phase::Open {
                // The open socket says it, then closes.
                let _ = room.out.send(ClientMsg::Leave);
                room.socket
            } else {
                self.together_leave_alone(&room)
            };
        }
        self.together.generation += 1;
        self.together_timing();
        (self.ui.events)(UiEvent::Together(None));
    }

    /// A host leaving a room it isn't connected to (reconnecting, lost): a socket of its own
    /// says so, so the guests' room ends now rather than after the relay's wait for the host.
    /// A guest's going was heard when its connection dropped.
    fn together_leave_alone(&self, room: &Room) -> Option<tokio::task::JoinHandle<()>> {
        let (Some(code), Some(token), Some(relay)) =
            (room.code.clone(), room.token.clone(), self.relay())
        else {
            return None;
        };
        if !room.view.host {
            return None;
        }
        let (out, outbox) = mpsc::unbounded_channel();
        let _ = out.send(ClientMsg::Leave);
        drop(out);
        let target = Target::Join {
            code,
            token: Some(token),
        };
        let name = self.settings.listen_together_name.clone();
        Some(crate::task::spawn_boxed(socket::run(
            relay,
            target,
            name,
            outbox,
            |_| {},
        )))
    }

    /// Quitting: waits until `by` at most for the room's leave to reach the relay
    /// (`together_leave`), so a host's room ends at once rather than after the relay's wait.
    pub(super) async fn together_left(&mut self, by: Instant) {
        let Some(task) = self.together.leaving.take() else {
            return;
        };
        if tokio::time::timeout_at(by.into(), task).await.is_err() {
            log!("listen together: leaving the room took too long; quitting anyway");
        }
    }

    pub(super) fn together_peeked(&mut self, look: u64, result: Result<Peek, Refusal>) {
        if look != self.together.look {
            log!("listen together: an earlier lookup's answer, dropped");
            return;
        }
        match result {
            Ok(peek) => self.together_notice(TogetherNotice::Ask(peek)),
            Err(r) => self.together_notice(refusal_notice(&r)),
        }
    }

    pub(super) fn together_event(&mut self, generation: u64, event: Event) {
        if generation != self.together.generation || self.together.room.is_none() {
            return;
        }
        match event {
            Event::Opened => log!("listen together: connected to the relay"),
            Event::Message(msg) => self.together_message(*msg),
            Event::Refused(r) => {
                log!("listen together: refused ({r:?})");
                let reconnecting = self
                    .together
                    .room
                    .as_ref()
                    .is_some_and(|room| room.lost.is_some());
                if reconnecting {
                    match r {
                        // Not an answer about the room: tried again.
                        Refusal::Unavailable | Refusal::RateLimited | Refusal::Other(_) => {
                            return self.together_lost("relay unavailable");
                        }
                        // It ended while this featherplay couldn't reach it.
                        Refusal::NoRoom => {
                            self.together_leave(false);
                            return self.together_notice(TogetherNotice::Gone);
                        }
                        _ => {}
                    }
                }
                self.together_leave(false);
                self.together_notice(refusal_notice(&r));
            }
            Event::Lost(why) => self.together_lost(&why),
            Event::Closed => log!("listen together: the connection closed"),
        }
    }

    /// The connection dropped: tried again quickly for `RECONNECT`, then the room is lost
    /// (said once) and tried again further apart (`retry_delay`) until it's back, the relay
    /// says it's over, or the user leaves.
    fn together_lost(&mut self, why: &str) {
        log!("listen together: connection lost ({why})");
        let Some(room) = self.together.room.as_mut() else {
            return;
        };
        let Some(code) = room.code.clone() else {
            // Never opened: nothing to go back to.
            self.together_leave(false);
            return self.together_notice(TogetherNotice::Unavailable);
        };
        let now = Instant::now();
        let (since, tries) = room.lost.unwrap_or((now, 0));
        let window = self.together.reconnect;
        let lost_for = now.saturating_duration_since(since);
        room.lost = Some((since, tries + 1));
        let was = room.view.phase;
        room.view.phase = if lost_for >= window {
            Phase::Lost
        } else {
            Phase::Reconnecting
        };
        let newly_lost = room.view.phase == Phase::Lost && was != Phase::Lost;
        let host = room.view.host;
        let target = Target::Join {
            code,
            token: room.token.clone(),
        };
        self.together_connect(target, retry_delay(window, lost_for, tries), host);
        if newly_lost {
            self.together_timing();
            self.together_notice(TogetherNotice::Lost);
        }
    }

    fn together_message(&mut self, msg: RelayMsg) {
        match msg {
            RelayMsg::Welcome(w) => self.together_welcome(w),
            RelayMsg::Members { members } => {
                let paced = self.together.at_room_pace();
                let wait = self.together.guest_back;
                let Some(room) = self.together.room.as_mut() else {
                    return;
                };
                let joined: Vec<String> = members
                    .iter()
                    .filter(|m| !room.view.members.iter().any(|o| o.id == m.id))
                    .map(|m| m.name.clone())
                    .collect();
                let left = room
                    .view
                    .members
                    .iter()
                    .filter(|o| !members.iter().any(|m| m.id == o.id))
                    .count();
                log!(
                    "listen together: {} in the room ({} joined, {left} left), the host {}",
                    members.len(),
                    joined.len(),
                    if members.iter().any(|m| m.host) {
                        "here"
                    } else {
                        "away"
                    }
                );
                room.view.host_away = room.view.host_away && !members.iter().any(|m| m.host);
                if !room.view.host_away {
                    room.view.host_due = None;
                }
                room.set_members(members, wait);
                if self.together.at_room_pace() != paced {
                    self.together_pace();
                }
                self.together_show();
                for name in joined {
                    self.together_notice(TogetherNotice::Joined(name));
                }
            }
            RelayMsg::State(s) => {
                let Some(room) = self.together.room.as_mut() else {
                    return;
                };
                if room.view.host {
                    log!("listen together: a state came to the host; ignored");
                    return;
                }
                let heard = state_line(&s.play, s.age_ms);
                let was_playing = room.follow.as_ref().is_some_and(|f| f.state.playing);
                // The room's first song may come just after the guest joined: paused, it's
                // told as a pause too (as at the join).
                let had_song = room
                    .follow
                    .as_ref()
                    .is_some_and(|f| f.state.track.is_some());
                room.follow(s.play, s.age_ms);
                // Sitting out, the line counts down to the host's song end: it moves with
                // the host's seeks and pauses.
                let sitting_out = room.view.sitting_out.is_some();
                let paused = (was_playing || !had_song)
                    && room
                        .follow
                        .as_ref()
                        .is_some_and(|f| !f.state.playing && f.state.track.is_some());
                let host = room
                    .view
                    .members
                    .iter()
                    .find(|m| m.host)
                    .map(|m| m.name.clone());
                let did = self.together_follow(false, true);
                log!("listen together: the host's state: {heard}; {did}");
                if sitting_out {
                    self.together_show();
                }
                if paused && let Some(host) = host {
                    self.together_notice(TogetherNotice::HostPaused(host));
                }
                self.together_tell_paused();
            }
            RelayMsg::Settings(s) => {
                log!(
                    "listen together: the room's settings: {} controls{}{}",
                    if s.control == Control::Everyone {
                        "everyone"
                    } else {
                        "the host"
                    },
                    if s.skip_unplayable {
                        ", skips songs most can't hear"
                    } else {
                        ""
                    },
                    if s.locked { ", locked" } else { "" }
                );
                if let Some(room) = self.together.room.as_mut() {
                    room.view.suggest_lock &= !s.locked;
                    room.view.settings = s;
                }
                self.together_show();
            }
            RelayMsg::Control {
                action,
                position_ms,
                ..
            } => {
                let Some(room) = self.together.room.as_mut().filter(|r| r.view.host) else {
                    return;
                };
                // Each loads another song, so the host paces the room's as a guest its loads.
                if matches!(action, Command::Next | Command::Previous) {
                    let now = Instant::now();
                    if load_due(room.loaded).is_some_and(|due| now < due) {
                        log!(
                            "listen together: a guest's press too soon after the last: {action:?}"
                        );
                        return;
                    }
                    room.loaded = Some(now);
                }
                log!("listen together: a guest's press: {action:?}");
                let length = self.player.queue().current().and_then(|t| t.duration);
                match action {
                    Command::Toggle => self.input(Input::Toggle),
                    Command::Next => self.input(Input::Next),
                    Command::Previous => self.input(Input::Previous),
                    Command::Seek => {
                        let to = Duration::from_millis(position_ms.unwrap_or(0));
                        self.input(Input::SeekTo(length.map_or(to, |l| to.min(l))));
                    }
                }
            }
            RelayMsg::CantPlay {
                from,
                track,
                reports,
                guests,
            } => {
                let current = self.player.queue().current().map(|t| t.id.0.clone());
                let Some(room) = self.together.room.as_mut() else {
                    return;
                };
                if !room.view.host || current.as_deref() != Some(track.as_str()) {
                    return;
                }
                log!("listen together: {reports} of {guests} guests can't play {track}");
                if !room.view.cant_hear.contains(&from) {
                    room.view.cant_hear.push(from);
                }
                let skip = skip_unplayable(room.view.settings, reports, guests);
                self.together_show();
                if skip && self.player.wants_play() {
                    log!("listen together: skipping a song most guests can't hear");
                    self.input(Input::SkipUnplayable);
                }
            }
            RelayMsg::HostAway { grace_ms } => {
                log!(
                    "listen together: the host's connection dropped; the relay waits {} s",
                    grace_ms.map_or_else(|| "?".to_string(), |ms| (ms / 1000).to_string())
                );
                if let Some(room) = self.together.room.as_mut() {
                    room.view.host_away = true;
                    room.view.host_due = grace_ms.map(due_in);
                }
                self.together_show();
            }
            RelayMsg::Ended { reason } => {
                let host = self
                    .together
                    .room
                    .as_ref()
                    .and_then(|r| r.view.members.iter().find(|m| m.host))
                    .map_or_else(String::new, |m| m.name.clone());
                log!("listen together: the room ended ({reason})");
                let notice = if reason == "removed" {
                    TogetherNotice::Removed
                } else {
                    TogetherNotice::Ended { reason, host }
                };
                self.together_leave(false);
                self.together_notice(notice);
            }
            RelayMsg::Error { code } => log!("listen together: the relay said {code}"),
            RelayMsg::Unknown => {}
        }
    }

    fn together_welcome(&mut self, w: Welcome) {
        let wait = self.together.guest_back;
        let Some(room) = self.together.room.as_mut() else {
            return;
        };
        let was_host = room.view.host;
        let host = w.members.iter().any(|m| m.id == w.you && m.host);
        let code = RoomCode::parse(&w.code);
        room.view.link = code.as_ref().map(RoomCode::link);
        room.view.code = code.as_ref().map(|c| c.to_string());
        room.code = code;
        let member_token = w.member_token.clone();
        if let Some(t) = w.host_token.or(w.member_token) {
            room.token = Some(t);
        }
        log!(
            "listen together: in the room as {}, {} in it, the host {}, its state: {}",
            if host { "the host" } else { "a guest" },
            w.members.len(),
            if w.members.iter().any(|m| m.host) {
                "here"
            } else {
                "away"
            },
            w.state
                .as_ref()
                .map_or_else(|| "none yet".to_string(), |s| state_line(&s.play, s.age_ms))
        );
        // Not when back after a dropped connection: the guest heard the pause then.
        let first = room.view.phase == Phase::Connecting;
        room.view.phase = Phase::Open;
        room.view.host = host;
        room.view.you = Some(w.you);
        room.view.host_away = !w.members.iter().any(|m| m.host);
        room.view.host_due = w.host_grace_ms.filter(|_| room.view.host_away).map(due_in);
        room.set_members(w.members, wait);
        room.view.settings = w.settings;
        room.lost = None;
        if let (Some(code), Some(t)) = (room.code.clone(), member_token) {
            self.together.keep_token(code, t);
        }
        let Some(room) = self.together.room.as_mut() else {
            return;
        };
        if host {
            room.follow = None;
            // Sent again in full: the relay may have restarted.
            room.sent = None;
            if !was_host || room.view.settings == RoomSettings::default() {
                let settings = RoomSettings {
                    control: if self.settings.listen_together_everyone {
                        Control::Everyone
                    } else {
                        Control::Host
                    },
                    skip_unplayable: self.settings.listen_together_skip_unplayable,
                    locked: false,
                };
                let _ = room.out.send(ClientMsg::Settings(settings));
            }
        } else if let Some(s) = w.state {
            room.follow(s.play, s.age_ms);
        }
        // Coming into a room whose host has paused, a guest hears nothing: say why, so Play
        // isn't the guess (it would be the room's Play, or only the host's).
        let paused_by = (first && !host).then(|| paused_host(room)).flatten();
        self.together_timing();
        self.together_show();
        if host {
            self.together_host_check();
        } else {
            // Back after a loss, a guest who paused or played their own music meanwhile
            // stays on it (Catch up follows again).
            let did = self.together_follow(false, false);
            log!("listen together: following the room: {did}");
            self.together_tell_paused();
        }
        if let Some(name) = paused_by {
            self.together_notice(TogetherNotice::HostPaused(name));
        }
    }

    /// The host: sends its state when it changed (`host_should_send`). Called after every
    /// change the window is shown and on each tick. A change within `HOST_GAP` of the last
    /// send is held until the gap ends (`Room::due`), so a pause right after a skip still
    /// reaches the room when no tick follows it.
    pub(super) fn together_host_check(&mut self) {
        let Some(room) = self.together.room.as_mut() else {
            return;
        };
        if !room.view.host {
            return;
        }
        room.due = None;
        if room.view.phase != Phase::Open {
            return;
        }
        let now = Instant::now();
        // Rooms synchronize a position. A live edge cannot be shared that
        // way. Guests wait in an idle room until the next finite track.
        let current = self.player.queue().current().filter(|t| !t.is_live());
        // What will really play of it: not the songs the host's player passes over.
        let up_next: Vec<&Track> = (self.player.queue().upcoming().iter())
            .take_while(|t| current.is_some() && !t.is_live())
            .filter(|t| !self.player.passes_over(t))
            .take(UP_NEXT)
            .collect();
        let covers = current
            .into_iter()
            .chain(up_next.iter().copied())
            .map(|t| &t.thumbnail);
        let playing = current.is_some() && self.player.wants_play();
        let position = self.player.position();
        if let Some(sent) = room.sent.as_ref()
            && sent.track.as_deref() == current.map(|t| t.id.0.as_str())
            && sent.playing == playing
            && sent.covers.iter().eq(covers.clone())
            && sent.up_next.len() == up_next.len()
            && sent.up_next.iter().zip(&up_next).all(|(a, b)| a == &b.id.0)
            && !host_drifted(sent, position, now)
        {
            return;
        }
        if let Some(end) = room.sent.as_ref().and_then(|s| host_gap_end(s.at, now)) {
            room.due = Some(end);
            return;
        }
        let snapshot = Sent {
            track: current.map(|t| t.id.0.clone()),
            playing,
            position,
            up_next: up_next.iter().map(|t| t.id.0.clone()).collect(),
            covers: covers.cloned().collect(),
            at: now,
        };
        let new_song = room.sent.as_ref().is_none_or(|s| s.track != snapshot.track);
        let state = PlayState {
            track: current.map(|t| room_track(t, true)),
            position_ms: snapshot.position.as_millis() as u64,
            playing: snapshot.playing,
            up_next: up_next.iter().map(|t| room_track(t, false)).collect(),
        };
        let msg = state_message(state);
        if let ClientMsg::State(s) = &msg {
            log!("listen together: sent the state: {}", state_line(s, 0));
        }
        let _ = room.out.send(msg);
        if let Some(room) = self.together.room.as_mut() {
            room.sent = Some(snapshot);
            if new_song && !room.view.cant_hear.is_empty() {
                room.view.cant_hear.clear();
                self.together_show();
            }
        }
    }

    /// A guest: does what following the host needs now (`now_too`: also when not following,
    /// e.g. Catch up; `show_always`: push `TogetherView` even when nothing in it changed,
    /// false on periodic ticks). Says what it did, or why nothing, for the log.
    pub(super) fn together_follow(&mut self, now_too: bool, show_always: bool) -> &'static str {
        let Some(room) = self.together.room.as_mut() else {
            return "ignored: no room";
        };
        if room.view.host {
            return "ignored: the host";
        }
        room.due = None;
        // A lost room plays alone: nothing to follow until Rejoin opens it again.
        if room.view.phase == Phase::Lost {
            return "ignored: the room is lost (playing alone)";
        }
        if !(room.view.following || now_too) {
            return "ignored: not following (their own pause or music; Catch up follows)";
        }
        if room.view.sitting_out.is_some() {
            return "ignored: sitting this song out";
        }
        let Some(follow) = room.follow.as_ref() else {
            return "ignored: no song in the room yet";
        };
        let current_id = self.player.queue().current().map(|t| t.id.0.as_str());
        let local_playing = self.player.wants_play();
        let local_loading = *self.player.status() == Status::Loading;
        let local_position = self.player.position();
        let wanted = room.wanted_id();
        let now = Instant::now();
        let cooled = room
            .seeked
            .is_none_or(|t| now.saturating_duration_since(t) >= SEEK_COOLDOWN);
        let load_ok = room
            .loaded
            .is_none_or(|t| now.saturating_duration_since(t) >= LOAD_GAP);
        let plan = guest_plan_ref(
            follow,
            wanted,
            if room.owns_queue { current_id } else { None },
            local_playing,
            local_loading,
            local_position,
            now,
            cooled,
            load_ok,
        );
        if plan == Plan::Wait {
            room.due = load_due(room.loaded);
            return "the song loads when the load gap ends";
        }
        // The sleep timer waits for the song's end. A guest is mostly a moment behind, so the
        // room going on to another song or clearing it for live radio is that end.
        // A pause on the same song or another copy of it isn't.
        let sleeps = room.owns_queue
            && room.copy.is_none()
            && current_id.is_some()
            && (wanted.is_none() || matches!(plan, Plan::Load { .. }))
            && self.player.pauses_at_end();
        let expected = follow.expected(now);
        let prev_catching_up = room.view.catching_up;
        let prev_following = room.view.following;
        // Catching up is to a playing host: a paused room's seek or load has nothing to catch,
        // and no tick would come to end it.
        room.view.catching_up = match plan {
            _ if !follow.state.playing => false,
            Plan::Seek(_) | Plan::Load { .. } => true,
            _ if local_position.abs_diff(expected) <= SETTLED => false,
            _ => room.view.catching_up,
        };
        let up_next_changed = room.queued.len() != follow.state.up_next.len()
            || room
                .queued
                .iter()
                .zip(&follow.state.up_next)
                .any(|(a, b)| a != &b.id);
        // A new Up next re-resolves the guest's next song too: it waits for `LOAD_GAP` as well.
        let (requeue, waiting) = requeue_plan(up_next_changed, load_ok, &plan);
        if waiting {
            room.due = load_due(room.loaded);
        }
        room.view.following = true;
        let view_changed =
            room.view.catching_up != prev_catching_up || room.view.following != prev_following;
        match plan {
            Plan::Nothing | Plan::Play(_) | Plan::Wait => {}
            Plan::Seek(_) => room.seeked = Some(now),
            Plan::Load { .. } => {
                room.owns_queue = true;
                self.playing_from = Default::default();
                room.seeked = Some(now);
                room.loaded = Some(now);
            }
        }
        if requeue {
            room.loaded = Some(now);
        }
        let is_load = matches!(plan, Plan::Load { .. });
        // A natural advance or late artwork can enrich tracks already queued, without
        // replacing the queue (which would resolve the next stream again).
        let mut details = Vec::new();
        if !is_load {
            let local = self.player.queue();
            for t in local
                .current()
                .into_iter()
                .chain(local.upcoming().iter().take(UP_NEXT))
            {
                if let Some(src) = with_cover(&follow.state, &t.id.0)
                    && t.thumbnail != src.thumbnail
                    // The catalog's cover stays.
                    && self.room_songs.said(&t.id).is_none()
                {
                    details.push(track_of(src));
                }
            }
        }
        let (first, queue) = if is_load || requeue {
            let follow = room.follow.as_ref().expect("checked above");
            room.queued = follow.state.up_next.iter().map(|t| t.id.clone()).collect();
            let queue: Vec<Track> = follow
                .state
                .up_next
                .iter()
                .map(|t| self.room_songs.dress(track_of(t)))
                .collect();
            let first = if is_load {
                room.copy.as_ref().map(|(_, t)| t.clone()).or_else(|| {
                    let song = follow.state.track.as_ref()?;
                    Some(self.room_songs.dress(track_of(song)))
                })
            } else {
                None
            };
            (first, queue)
        } else {
            (None, Vec::new())
        };
        let did = match plan {
            Plan::Nothing | Plan::Wait => "in step",
            Plan::Play(true) => "plays",
            Plan::Play(false) => "pauses",
            Plan::Seek(_) => "seeks to the host",
            Plan::Load { .. } if sleeps => "loads the song, paused by the sleep timer",
            Plan::Load { playing: true, .. } => "loads the song, playing",
            Plan::Load { playing: false, .. } => "loads the song, paused",
        };
        match plan {
            Plan::Nothing | Plan::Wait => {}
            Plan::Play(on) => {
                if on != self.player.wants_play() {
                    self.input(Input::Toggle);
                }
            }
            Plan::Seek(to) => self.input(Input::SeekTo(to)),
            Plan::Load { at, playing, .. } => {
                let Some(first) = first else {
                    return "ignored: no song to load";
                };
                let mut tracks = Vec::with_capacity(1 + queue.len());
                tracks.push(first);
                tracks.extend(queue);
                let mut inputs = vec![Input::PlayTracks {
                    tracks,
                    start: 0,
                    radio: false,
                }];
                if at > Duration::from_secs(1) {
                    inputs.push(Input::SeekTo(at));
                }
                if !playing || sleeps {
                    inputs.push(Input::Toggle);
                }
                if sleeps {
                    inputs.push(Input::PauseAtEnd(false));
                }
                self.inputs(inputs);
                self.together_show();
                return did;
            }
        }
        // An empty room leaves the current song paused. Consume its timer
        // now so sleep_check stops following before the next song arrives.
        if sleeps {
            self.input(Input::PauseAtEnd(false));
        }
        if !details.is_empty() {
            self.input(Input::FillDetails {
                tracks: details,
                from_host: true,
            });
        }
        // The host's Up next, also when it cleared it.
        if requeue {
            self.input(Input::FollowUpcoming(queue));
        }
        if show_always || view_changed {
            self.together_show();
        }
        if requeue && did == "in step" {
            "takes the host's Up next"
        } else {
            did
        }
    }

    /// Asks the catalog about the room's song playing (`RoomSongs`): what this PC says it
    /// played goes by the answer, as does what the window then shows. For a guest who plays on
    /// alone (the room lost, left or ended, or the guest not following it) the next song too;
    /// while they follow, the host's changes to Up next can't drive lookups. Once a song, one
    /// at a time, and again when the catalog couldn't be reached. Called after each state the
    /// window gets, and when a rest ends.
    pub(super) fn together_fill(&mut self) {
        let alone = self
            .together
            .room
            .as_ref()
            .is_none_or(|r| r.view.phase == Phase::Lost || (!r.view.host && !r.view.following));
        let queue = self.player.queue();
        let next = queue.upcoming().first().filter(|_| alone);
        let songs = queue.current().into_iter().chain(next);
        let Some(id) = self.room_songs.ask(songs, Instant::now()) else {
            return;
        };
        log!("listen together: details of {}: looking them up", id.0);
        let source = self.ui.catalog.source();
        let tx = self.tx.clone();
        crate::task::spawn_detached(async move {
            let result = source.track(&id).await;
            let _ = tx.send(Msg::TogetherFilled(id, result));
        });
    }

    /// The catalog may answer again: the session is connected.
    pub(super) fn together_fill_again(&mut self) {
        self.room_songs.reachable();
        self.together_fill();
    }

    /// Quitting: what waits for the catalog is asked about until `by` at most.
    pub(super) async fn together_fill_last(&mut self, by: Instant) {
        if !self.room_songs.waits() {
            return;
        }
        self.together_fill_again();
        while self.room_songs.waits() {
            match tokio::time::timeout_at(by.into(), self.rx.recv()).await {
                Ok(Some(Msg::TogetherFilled(id, result))) => {
                    let failed = result.is_err();
                    self.together_filled(id, result);
                    if failed {
                        break;
                    }
                }
                Ok(Some(_)) => {}
                _ => break,
            }
        }
    }

    /// A lookup of `together_fill`'s ended: what waited for it goes out, or is dropped when
    /// the catalog doesn't know the song. When it couldn't be reached, that goes on waiting.
    pub(super) fn together_filled(
        &mut self,
        id: TrackId,
        result: Result<Option<Track>, featherplay_ytm::ApiError>,
    ) {
        // Discord waited too, also when the words on screen stay the same.
        self.shown = None;
        let song = match result {
            Ok(song) => song.filter(|s| s.id == id),
            Err(e) => {
                log!(
                    "listen together: details of {}: {e}; asked again later",
                    id.0
                );
                self.room_songs.miss(&id, Instant::now());
                return self.push_now_playing();
            }
        };
        let found = if song.is_some() { "found" } else { "none" };
        log!("listen together: details of {}: {found}", id.0);
        let waiting = self.room_songs.learn(&id, song);
        if let Some(song) = self.room_songs.said(&id).cloned() {
            self.scrobblers.named(&song);
            self.input(Input::FillDetails {
                tracks: vec![song],
                from_host: false,
            });
        }
        for w in waiting {
            match w {
                Waiting::Scrobble(t, started, heard) => self.scrobble(t, started, heard),
                Waiting::Listened(l, who) => self.listened_by(who, l, false),
            }
        }
        self.push_now_playing();
    }

    /// A held-back check's time came (`Together::due`): the host's send, a guest's load, or
    /// the last guest didn't come back.
    pub(super) fn together_due(&mut self) {
        let now = Instant::now();
        if let Some(room) = self.together.room.as_mut() {
            room.due = None;
            if room.alone_at.is_some_and(|at| at <= now) {
                room.alone_at = None;
                log!("listen together: nobody listens along any more");
                self.together_pace();
                self.together_show();
            }
        }
        self.together_tick();
    }

    /// A guest's tick: corrects drift while following.
    pub(super) fn together_tick(&mut self) {
        if self.together.is_guest() {
            self.together_follow(false, false);
        } else {
            self.together_host_check();
        }
    }

    /// A transport press while in a room: `true` when the room took it (a guest's).
    pub(super) fn together_press(&mut self, press: Press) -> bool {
        if !self.together.is_guest() {
            return false;
        }
        let Some(room) = self.together.room.as_mut() else {
            return false;
        };
        // A lost room: the guest plays alone, their presses their own (the bar shows Shuffle,
        // Previous, Next and Repeat again), and they stay on their own music when the room is
        // back.
        if room.view.phase == Phase::Lost {
            room.owns_queue = false;
            room.view.following = false;
            return false;
        }
        let wants_play = self.player.wants_play();
        let room_plays = room.follow.as_ref().is_none_or(|f| f.state.playing);
        let room_paused = room.follow.as_ref().is_none_or(|f| !f.state.playing);
        match press {
            Press::Toggle if room.view.following && wants_play => {
                self.pause_here(Input::Toggle);
                true
            }
            // Following a paused room (or one with no song yet): Play is the room's. With
            // everyone in control it goes to the host, whose play the guest then follows;
            // otherwise only the host can, as the toast says, and the guest stays with the
            // room. Played here, it would leave the guest on the room's song alone,
            // following none of the host's next songs.
            Press::Toggle if room.view.following && room_paused => {
                if room.view.settings.control == Control::Everyone {
                    log!("listen together: a guest's play in a paused room: sent to the host");
                    let _ = room.out.send(ClientMsg::Control {
                        action: Command::Toggle,
                        position_ms: None,
                    });
                } else {
                    log!("listen together: a guest's play in a paused room: only the host plays");
                    self.together_notice(TogetherNotice::HostControls);
                }
                true
            }
            // Paused for themselves while the room plays: Play follows it again.
            Press::Toggle if !room.view.following && !wants_play && room_plays => {
                log!("listen together: a guest's play: following the room again");
                self.plays_asked += 1;
                room.view.following = true;
                self.together_order();
                self.together_follow(true, true);
                if !self.player.wants_play() {
                    self.input(Input::Toggle);
                }
                true
            }
            Press::Toggle => {
                // Playing or pausing music of their own: their own music now (Catch up
                // follows the room again).
                log!("listen together: a guest's play or pause: their own music");
                room.view.following = false;
                self.together_show();
                false
            }
            Press::Other => {
                self.together_notice(TogetherNotice::RoomQueue);
                true
            }
            Press::Next | Press::Previous | Press::Seek(_) => {
                if room.view.settings.control != Control::Everyone {
                    log!("listen together: a guest's skip or seek: only the host controls");
                    self.together_notice(TogetherNotice::HostControls);
                    return true;
                }
                log!("listen together: a guest's skip or seek: sent to the host");
                let (action, position_ms) = match press {
                    Press::Next => (Command::Next, None),
                    Press::Previous => (Command::Previous, None),
                    Press::Seek(to) => (Command::Seek, Some(to.as_millis() as u64)),
                    _ => return true,
                };
                let _ = room.out.send(ClientMsg::Control {
                    action,
                    position_ms,
                });
                true
            }
        }
    }

    /// Feeds `input`, a pause that is this PC's alone: a guest's own, the sleep timer's, an
    /// output's or a speaker's that went away.
    pub(super) fn pause_here(&mut self, input: Input) {
        self.input(input);
        self.together_paused_here();
    }

    /// The sound moved to another output while the one in use is still there: it pauses, as
    /// outside a room, but a guest in step never left the room and plays on with it. In a lost
    /// room the music was theirs alone, so its pause is too.
    pub(super) fn output_switched(&mut self) {
        let room = self.together.room.as_ref();
        if self.player.wants_play() && room.is_some_and(|r| r.view.phase == Phase::Lost) {
            self.pause_here(Input::DeviceLost);
            return;
        }
        self.input(Input::DeviceLost);
        self.together_follow(false, false);
    }

    /// This PC paused by itself: a guest stops following, or the host's next song would start
    /// the music again. So would the host's Play in a paused room, and a lost room that's back.
    /// Play and Catch up follow again.
    pub(super) fn together_paused_here(&mut self) {
        let Some(room) = self.together.room.as_mut() else {
            return;
        };
        if room.view.host || !room.view.following {
            return;
        }
        log!("listen together: paused for this guest, who follows no more");
        room.view.following = false;
        room.view.catching_up = false;
        let plays_on =
            room.view.phase != Phase::Lost && room.follow.as_ref().is_some_and(|f| f.state.playing);
        room.untold = !plays_on;
        self.together_fill();
        self.together_show();
        if plays_on {
            self.together_notice(TogetherNotice::PausedForYou);
        }
    }

    /// The room plays on without a guest who was paused while it was silent: said now.
    fn together_tell_paused(&mut self) {
        let Some(room) = self.together.room.as_mut() else {
            return;
        };
        if room.untold && room.follow.as_ref().is_some_and(|f| f.state.playing) {
            room.untold = false;
            if !room.view.following && !self.player.wants_play() {
                self.together_notice(TogetherNotice::PausedForYou);
            }
        }
    }

    /// A guest's song didn't resolve: not available here. Looks for another copy, or sits it
    /// out.
    pub(super) fn together_unplayable(&mut self, id: &TrackId) {
        let Some(room) = self.together.room.as_mut() else {
            return;
        };
        let Some(song) = room.follow.as_ref().and_then(|f| f.state.track.clone()) else {
            return;
        };
        if room.view.host || room.wanted_id() != Some(id.0.as_str()) {
            return;
        }
        if room.tried.is_empty() {
            room.tried.push(TrackId(song.id.clone()));
        }
        if !room.tried.contains(id) {
            room.tried.push(id.clone());
        }
        if let Some(next) = (!room.left.is_empty()).then(|| room.left.remove(0)) {
            log!("listen together: trying another copy, {}", next.id.0);
            room.tried.push(next.id.clone());
            room.copy = Some((song.id.clone(), next));
            room.view.sitting_out = None;
            room.view.other_copy = true;
            self.together_play_copy();
            return;
        }
        // Every copy failed too, or the search is still on its way.
        if room.copy.is_some() || room.view.sitting_out == Some(SitOut::Looking) {
            return self.together_sit_out(&song.id);
        }
        room.view.sitting_out = Some(SitOut::Looking);
        self.together_show();
        let source = self.ui.catalog.source();
        let tx = self.tx.clone();
        let query = format!("{} {}", song.title, song.artists.join(" "));
        crate::task::spawn_detached(async move {
            let id = TrackId(song.id.clone());
            let counterpart = source
                .radio(&id)
                .await
                .ok()
                .and_then(|tracks| tracks.into_iter().next())
                .and_then(|t| t.counterpart.map(|c| *c));
            let found = source
                .search(&query, SearchFilter::Songs)
                .await
                .map(|r| r.songs)
                .unwrap_or_default();
            let _ = tx.send(Msg::TogetherCopies(song, counterpart, found));
        });
    }

    pub(super) fn together_copies(
        &mut self,
        song: RoomTrack,
        counterpart: Option<Track>,
        found: Vec<Track>,
    ) {
        let Some(room) = self.together.room.as_mut() else {
            return;
        };
        let current = room.follow.as_ref().and_then(|f| f.state.track.as_ref());
        if current.map(|t| &t.id) != Some(&song.id) {
            return;
        }
        let mut left = copies(&song, counterpart, found, &room.tried);
        log!("listen together: {} other copies", left.len());
        if left.is_empty() {
            return self.together_sit_out(&song.id);
        }
        let first = left.remove(0);
        room.left = left;
        room.tried.push(first.id.clone());
        room.copy = Some((song.id.clone(), first));
        room.view.sitting_out = None;
        room.view.other_copy = true;
        self.together_play_copy();
    }

    /// Another copy of the room's song to play (`Room::copy`): now, or for a guest who paused
    /// once they follow again.
    fn together_play_copy(&mut self) {
        self.together_follow(false, true);
        if self
            .together
            .room
            .as_ref()
            .is_some_and(|r| r.view.following)
        {
            self.together_notice(TogetherNotice::OtherCopy);
        } else {
            self.together_show();
        }
    }

    fn together_sit_out(&mut self, song: &str) {
        let Some(room) = self.together.room.as_mut() else {
            return;
        };
        room.view.sitting_out = Some(SitOut::NoCopy);
        room.view.other_copy = false;
        room.copy = None;
        let _ = room.out.send(ClientMsg::CantPlay {
            track: song.to_string(),
        });
        if self.player.wants_play() {
            self.input(Input::Toggle);
        }
        self.together_show();
    }

    /// The host has already ordered the songs. Applying local shuffle again would
    /// change the next song, and repeat-one would preload the current one instead.
    fn together_order(&mut self) {
        let following = self.together.guest_in_room()
            && self
                .together
                .room
                .as_ref()
                .is_some_and(|r| r.view.following);
        let (shuffle, repeat) = if following {
            self.together
                .local_order
                .get_or_insert((self.player.shuffle(), self.player.repeat()));
            (false, RepeatMode::Off)
        } else if !self.together.guest_in_room()
            && let Some(local) = self.together.local_order.take()
        {
            local
        } else {
            return;
        };
        if self.player.shuffle() != shuffle {
            self.input(Input::SetShuffle(shuffle));
        }
        if self.player.repeat() != repeat {
            self.input(Input::SetRepeat(repeat));
        }
    }

    /// A guest's timing settings follow the room (speed, skip silence and crossfade off,
    /// no autoplay past the host's queue), and their filters skip none of its songs; back to
    /// their own after.
    fn together_timing(&mut self) {
        self.together_order();
        self.input(Input::SetFilters(self.player_filters()));
        self.together_pace();
    }

    /// Speed, crossfade and skip silence as the room has them (`Together::at_room_pace`), else
    /// the settings'. Heard at once; a fade that's on ends as it began.
    fn together_pace(&mut self) {
        self.preview_speed = None;
        self.audio.set_speed(self.effective_speed());
        self.audio.set_crossfade(self.crossfades());
        self.audio.set_skip_silences(self.effective_skip_silences());
        self.push_marks();
        self.input(Input::SetPrefs(self.playback_prefs()));
        self.push_now_playing();
    }

    pub(super) fn effective_skip_silences(&self) -> featherplay_audio::SkipSilence {
        if self.together.at_room_pace() {
            featherplay_audio::SkipSilence::Off
        } else {
            super::skip_silences(self.settings.skip_silence)
        }
    }

    pub(super) fn crossfades(&self) -> bool {
        self.settings.crossfade > 0 && !self.together.at_room_pace()
    }

    fn speed_percent(&self) -> u8 {
        if self.player.live().is_some() || self.together.at_room_pace() {
            100
        } else {
            self.preview_speed
                .or_else(|| self.player.show_speed())
                .unwrap_or(self.settings.playback_speed)
        }
    }

    pub(super) fn effective_speed(&self) -> f32 {
        f32::from(self.speed_percent()) / 100.
    }

    pub(super) fn sync_show_speed(&mut self) {
        let percent = self.speed_percent();
        if self.player.update_speed(percent) {
            self.audio.set_speed(self.effective_speed());
            self.push_now_playing();
        }
    }

    /// The playback preferences: the settings', with the timing of who shares a room following
    /// it.
    pub(super) fn playback_prefs(&self) -> featherplay_core::player::PlaybackPrefs {
        let mut p = super::prefs(&self.settings);
        p.speed_percent = u16::from(self.speed_percent());
        if self.together.at_room_pace() {
            p.crossfade = None;
        }
        if self.together.guest_in_room() {
            p.list_end = featherplay_core::model::ListEnd::Stop;
            p.skip_disliked = false;
        }
        p
    }

    fn together_show(&self) {
        let view = self.together.room.as_ref().map(|r| {
            let mut view = r.view.clone();
            view.rejoin_due = r.rejoin_due(Instant::now());
            view.room_pace = self.together.at_room_pace();
            Box::new(view)
        });
        (self.ui.events)(UiEvent::Together(view));
    }

    fn together_notice(&self, notice: TogetherNotice) {
        (self.ui.events)(UiEvent::TogetherNotice(notice));
    }
}

/// The moment `ms` from now.
fn due_in(ms: u64) -> Instant {
    Instant::now() + Duration::from_millis(ms)
}

/// The host's name when the room has a song and the host, here, has it paused.
fn paused_host(room: &Room) -> Option<String> {
    let follow = room.follow.as_ref()?;
    if follow.state.playing || follow.state.track.is_none() || room.view.host_away {
        return None;
    }
    room.view
        .members
        .iter()
        .find(|m| m.host)
        .map(|m| m.name.clone())
}

/// A room state for the log: the song's video id, where and whether it plays, how many songs
/// follow, and (from the relay) how old it is. No titles or names.
fn state_line(s: &PlayState, age_ms: u64) -> String {
    let song = s.track.as_ref().map_or("no song", |t| t.id.as_str());
    let age = if age_ms > 0 {
        format!(", {:.1} s old", age_ms as f64 / 1000.0)
    } else {
        String::new()
    };
    format!(
        "{song} at {:.1}s, {}, {} up next{age}",
        s.position_ms as f64 / 1000.0,
        if s.playing { "playing" } else { "paused" },
        s.up_next.len()
    )
}

fn refusal_notice(r: &Refusal) -> TogetherNotice {
    match r {
        Refusal::NoRoom => TogetherNotice::NoRoom,
        Refusal::Full => TogetherNotice::Full,
        Refusal::Locked => TogetherNotice::Locked,
        Refusal::Removed => TogetherNotice::Removed,
        Refusal::RateLimited => TogetherNotice::RateLimited,
        Refusal::Version => TogetherNotice::Update,
        Refusal::Unavailable | Refusal::Other(_) => TogetherNotice::Unavailable,
    }
}

/// For the log: no codes, no names.
fn action_name(a: &TogetherAction) -> &'static str {
    match a {
        TogetherAction::Start => "start",
        TogetherAction::Look(_) => "look up a room",
        TogetherAction::Join(_) => "join",
        TogetherAction::Leave => "leave",
        TogetherAction::CatchUp => "catch up",
        TogetherAction::Rejoin => "rejoin",
        TogetherAction::Remove(_) => "remove someone",
        TogetherAction::Settings(_) => "room settings",
        TogetherAction::Name(_) => "name",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, len: Option<u64>) -> RoomTrack {
        RoomTrack {
            id: id.into(),
            title: "Song".into(),
            artists: vec!["Band".into()],
            album: None,
            duration_ms: len,
            thumbnail: None,
        }
    }

    fn follow(pos: u64, playing: bool, at: Instant) -> Follow {
        Follow {
            state: PlayState {
                track: Some(song("aaaaaaaaaaa", Some(200_000))),
                position_ms: pos,
                playing,
                up_next: Vec::new(),
            },
            at,
        }
    }

    fn local(id: Option<&str>, playing: bool, pos: u64) -> Local {
        Local {
            current: id.map(|i| TrackId(i.into())),
            playing,
            loading: false,
            position: Duration::from_millis(pos),
        }
    }

    const ID: &str = "aaaaaaaaaaa";

    #[test]
    fn the_host_is_projected_on_a_frozen_clock() {
        let t0 = Instant::now();
        let f = follow(10_000, true, t0);
        assert_eq!(
            f.expected(t0 + Duration::from_secs(5)),
            Duration::from_secs(15)
        );
        // Never past the song's end.
        assert_eq!(
            f.expected(t0 + Duration::from_secs(900)),
            Duration::from_secs(200)
        );
        let paused = follow(10_000, false, t0);
        assert_eq!(
            paused.expected(t0 + Duration::from_secs(5)),
            Duration::from_secs(10)
        );
    }

    #[test]
    fn a_guest_loads_seeks_and_matches_play() {
        let t0 = Instant::now();
        let now = t0 + Duration::from_secs(2);
        let f = follow(10_000, true, t0);
        let wanted = TrackId(ID.into());
        assert_eq!(
            guest_plan(
                &f,
                Some(&wanted),
                &local(Some("bbbbbbbbbbb"), true, 0),
                now,
                true,
                true
            ),
            Plan::Load {
                id: wanted.clone(),
                at: Duration::from_secs(12),
                playing: true
            }
        );
        assert_eq!(
            guest_plan(
                &f,
                Some(&wanted),
                &local(Some(ID), false, 12_000),
                now,
                true,
                true
            ),
            Plan::Play(true)
        );
        // Within DRIFT: nothing; past it: a seek, unless a seek is cooling down.
        assert_eq!(
            guest_plan(
                &f,
                Some(&wanted),
                &local(Some(ID), true, 11_000),
                now,
                true,
                true
            ),
            Plan::Nothing
        );
        assert_eq!(
            guest_plan(
                &f,
                Some(&wanted),
                &local(Some(ID), true, 9_000),
                now,
                true,
                true
            ),
            Plan::Seek(Duration::from_secs(12))
        );
        assert_eq!(
            guest_plan(
                &f,
                Some(&wanted),
                &local(Some(ID), true, 9_000),
                now,
                false,
                true
            ),
            Plan::Nothing
        );
        // Another song within LOAD_GAP of the last load: it waits, then loads.
        assert_eq!(
            guest_plan(
                &f,
                Some(&wanted),
                &local(Some("bbbbbbbbbbb"), true, 0),
                now,
                true,
                false
            ),
            Plan::Wait
        );
        assert!(matches!(
            guest_plan(
                &f,
                Some(&wanted),
                &local(Some("bbbbbbbbbbb"), true, 0),
                now,
                false,
                true
            ),
            Plan::Load { .. }
        ));
        // The same song still follows (play, pause, seek) within it.
        assert_eq!(
            guest_plan(
                &f,
                Some(&wanted),
                &local(Some(ID), false, 12_000),
                now,
                true,
                false
            ),
            Plan::Play(true)
        );
        // Nothing playing in the room: the guest stops.
        assert_eq!(
            guest_plan(&f, None, &local(Some(ID), true, 0), now, true, true),
            Plan::Play(false)
        );
    }

    /// A host gone quiet near a song's end: the guest who moved on plays on, and one still
    /// on the song stays.
    #[test]
    fn a_song_over_by_the_hosts_clock_isnt_loaded_again() {
        let now = Instant::now();
        let f = follow(199_000, true, now);
        let id = TrackId(ID.into());
        let later = now + Duration::from_secs(5);
        let next = local(Some("bbbbbbbbbbb"), true, 1000);
        assert_eq!(
            guest_plan(&f, Some(&id), &next, later, true, true),
            Plan::Nothing
        );
        let paused = follow(199_000, false, now);
        assert!(matches!(
            guest_plan(&paused, Some(&id), &next, later, true, true),
            Plan::Load { .. }
        ));
    }

    #[test]
    fn a_changed_up_next_waits_for_the_load_gap() {
        assert_eq!(requeue_plan(true, true, &Plan::Nothing), (true, false));
        assert_eq!(requeue_plan(true, false, &Plan::Nothing), (false, true));
        assert_eq!(
            requeue_plan(true, false, &Plan::Seek(Duration::ZERO)),
            (false, true)
        );
        assert_eq!(requeue_plan(false, false, &Plan::Nothing), (false, false));
        let load = Plan::Load {
            id: TrackId(ID.into()),
            at: Duration::ZERO,
            playing: true,
        };
        assert_eq!(requeue_plan(true, true, &load), (true, false));
    }

    #[test]
    fn a_held_back_load_is_tried_again_when_the_gap_ends() {
        let t0 = Instant::now();
        assert_eq!(load_due(Some(t0)), Some(t0 + LOAD_GAP));
        assert_eq!(load_due(None), None);
    }

    #[test]
    fn the_host_sends_changes_not_ticks() {
        let t0 = Instant::now();
        let sent = Sent {
            track: Some(ID.into()),
            covers: vec![None],
            playing: true,
            position: Duration::from_secs(10),
            up_next: vec![],
            at: t0,
        };
        let later = |pos: u64, secs: u64| Sent {
            position: Duration::from_millis(pos),
            at: t0 + Duration::from_secs(secs),
            ..sent.clone()
        };
        assert!(host_should_send(None, &sent));
        // Playing on as projected: nothing to send, however long.
        assert!(!host_should_send(Some(&sent), &later(70_000, 60)));
        // A seek or a stall: sent.
        assert!(host_should_send(Some(&sent), &later(40_000, 5)));
        assert!(host_should_send(Some(&sent), &later(12_000, 5)));
        let paused = Sent {
            playing: false,
            ..later(15_000, 5)
        };
        assert!(host_should_send(Some(&sent), &paused));
        let next = Sent {
            track: Some("bbbbbbbbbbb".into()),
            ..later(15_000, 5)
        };
        assert!(host_should_send(Some(&sent), &next));
        let art = Sent {
            covers: vec![Some("https://i.ytimg.com/vi/x.jpg".into())],
            ..later(15_000, 5)
        };
        assert!(host_should_send(Some(&sent), &art));
    }

    #[test]
    fn a_change_within_the_hosts_gap_waits_for_its_end() {
        let t0 = Instant::now();
        let end = t0 + HOST_GAP;
        assert_eq!(host_gap_end(t0, t0 + Duration::from_millis(50)), Some(end));
        assert_eq!(host_gap_end(t0, end), None);
        assert_eq!(host_gap_end(t0, end + Duration::from_secs(1)), None);
    }

    #[test]
    fn copies_are_other_songs_of_about_the_same_length() {
        let s = song(ID, Some(200_000));
        let t = |id: &str, secs: u64| Track {
            duration: Some(Duration::from_secs(secs)),
            like: featherplay_core::model::LikeStatus::Like,
            library: Some(std::sync::Arc::new(
                featherplay_core::model::LibraryToggle {
                    saved: true,
                    add: "add".into(),
                    remove: "remove".into(),
                },
            )),
            ..track_of(&song(id, None))
        };
        let tried = vec![TrackId("ccccccccccc".into())];
        let got = copies(
            &s,
            Some(t("bbbbbbbbbbb", 201)),
            vec![
                t(ID, 200),
                t("ccccccccccc", 200),
                t("ddddddddddd", 260),
                t("eeeeeeeeeee", 198),
                t("bad", 200),
            ],
            &tried,
        );
        let ids: Vec<&str> = got.iter().map(|t| t.id.0.as_str()).collect();
        assert_eq!(ids, ["bbbbbbbbbbb", "eeeeeeeeeee"]);
        assert!(got.iter().all(|t| !t.has_account_data()));
    }

    #[test]
    fn a_radio_shares_all_five_upcoming_covers() {
        let tracks: Vec<_> = [
            "IRIS OUT",
            "Bling-Bang-Bang-Born",
            "Wild Side -Anime Ver.-",
            "AIZO",
            "Bang Bang Bang",
            "il vento d'oro",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, title)| Track {
            title: title.into(),
            thumbnail: Some(format!("https://lh3.googleusercontent.com/{i:072}=w120")),
            ..track_of(&song(&format!("{i:011}"), Some(170_000)))
        })
        .collect();
        let ClientMsg::State(state) = state_message(PlayState {
            track: Some(room_track(&tracks[0], true)),
            position_ms: 120_000,
            playing: true,
            up_next: tracks[1..].iter().map(|t| room_track(t, false)).collect(),
        }) else {
            panic!("a state");
        };
        assert_eq!(state.up_next.len(), UP_NEXT);
        for (t, next) in tracks[1..].iter().zip(&state.up_next) {
            assert_eq!(track_of(next).thumbnail, t.thumbnail);
        }
    }

    proptest::proptest! {
        #[test]
        fn optional_covers_never_cost_a_song(
            title in "[a-z🎵]{1,100}",
            sizes in proptest::collection::vec(1usize..360, UP_NEXT),
        ) {
            let mut state = PlayState {
                track: Some(song(ID, Some(1))),
                position_ms: 0,
                playing: true,
                up_next: (0..UP_NEXT).map(|i| RoomTrack {
                    title: title.clone(),
                    ..song(&format!("{i:011}"), Some(1))
                }).collect(),
            };
            let before = state.up_next.clone();
            for (next, size) in state.up_next.iter_mut().zip(sizes) {
                next.thumbnail = Some(format!("https://lh3.googleusercontent.com/{}", "a".repeat(size)));
            }
            let msg = state_message(state);
            proptest::prop_assert!(serde_json::to_string(&msg).unwrap().encode_utf16().count() <= MAX_STATE);
            let ClientMsg::State(mut after) = msg else { panic!("a state") };
            for t in &mut after.up_next {
                t.thumbnail = None;
            }
            proptest::prop_assert_eq!(after.up_next, before);
        }
    }

    #[test]
    fn a_repeated_song_can_supply_missing_art_by_id() {
        let mut state = follow(0, false, Instant::now()).state;
        state.up_next = vec![song("bbbbbbbbbbb", None), song(ID, None)];
        let art = Some("https://lh3.googleusercontent.com/album".to_string());
        state.up_next[1].thumbnail = art.clone();
        fill_covers(&mut state, None);
        assert_eq!(state.track.as_ref().unwrap().thumbnail, art);
        assert_eq!(state.up_next[0].thumbnail, None);

        let previous = state.clone();
        state.up_next.reverse();
        state.track.as_mut().unwrap().thumbnail = None;
        let fresh = Some("https://lh3.googleusercontent.com/new".to_string());
        state.up_next[0].thumbnail = fresh.clone();
        fill_covers(&mut state, Some(&previous));
        assert_eq!(state.track.as_ref().unwrap().thumbnail, fresh);
        assert_eq!(state.up_next[0].thumbnail, fresh);

        state.up_next[0].thumbnail = None;
        state.track = None;
        fill_covers(&mut state, Some(&previous));
        assert_eq!(state.up_next[0].thumbnail, art);
        assert_eq!(state.up_next[1].thumbnail, None);
    }

    #[test]
    fn an_oversized_current_track_still_reaches_the_room() {
        let mut state = follow(0, true, Instant::now()).state;
        let t = state.track.as_mut().unwrap();
        t.title = "🎵".repeat(200);
        t.album = Some(t.title.clone());
        t.artists = vec!["🎵".repeat(100); 4];
        t.thumbnail = Some(format!(
            "https://lh3.googleusercontent.com/{}",
            "a".repeat(360)
        ));
        let msg = state_message(state);
        assert!(serde_json::to_string(&msg).unwrap().encode_utf16().count() <= MAX_STATE);
        let ClientMsg::State(s) = msg else {
            panic!("a state")
        };
        let t = s.track.unwrap();
        assert_eq!(t.id, ID);
        assert!(t.thumbnail.is_some());
        assert_eq!(t.title, "🎵".repeat(200));
    }

    #[test]
    fn a_long_up_next_is_cut_to_fit_the_relay() {
        let long = RoomTrack {
            title: "名".repeat(300),
            ..song(ID, Some(1))
        };
        let state = PlayState {
            track: Some(long.clone()),
            position_ms: 0,
            playing: true,
            up_next: vec![long; UP_NEXT],
        };
        let ClientMsg::State(cut) = state_message(state) else {
            panic!("a state");
        };
        assert!(cut.up_next.len() < UP_NEXT);
        let text = serde_json::to_string(&ClientMsg::State(cut)).unwrap();
        assert!(text.chars().count() <= MAX_STATE);
    }

    /// The relay counts a message's length in UTF-16 units: songs whose titles and artists
    /// are emoji fit in 2000 characters yet not in its 2048 units, and their state would be
    /// refused (`bad_message`) and never reach the guests.
    #[test]
    fn an_up_next_of_emoji_is_cut_to_the_relays_count() {
        let wide = |n: usize| "\u{1F3B5}".repeat(n);
        let next = RoomTrack {
            title: wide(100),
            artists: vec![wide(100)],
            ..song(ID, Some(1))
        };
        let state = PlayState {
            track: Some(RoomTrack {
                title: wide(200),
                ..song(ID, Some(1))
            }),
            position_ms: 0,
            playing: true,
            up_next: vec![next; UP_NEXT],
        };
        let whole = serde_json::to_string(&ClientMsg::State(state.clone())).unwrap();
        assert!(whole.chars().count() <= MAX_STATE, "fits by characters");
        let ClientMsg::State(cut) = state_message(state) else {
            panic!("a state");
        };
        let text = serde_json::to_string(&ClientMsg::State(cut)).unwrap();
        assert!(text.encode_utf16().count() <= 2048, "the relay's MAX_STATE");
    }

    #[test]
    fn room_tracks_cut_text_and_keep_only_youtube_covers() {
        let mut t = track_of(&song(ID, Some(1000)));
        t.title = "x".repeat(500);
        t.thumbnail = Some("https://lh3.googleusercontent.com/abc=w120".into());
        let r = room_track(&t, true);
        assert_eq!(r.title.chars().count(), 200);
        assert!(r.thumbnail.is_some());
        t.thumbnail = Some("https://evil.example/ytimg.com/x".into());
        assert_eq!(room_track(&t, true).thumbnail, None);
        t.thumbnail = Some("https://evilytimg.com/x.jpg".into());
        assert_eq!(room_track(&t, true).thumbnail, None);
        assert_eq!(room_track(&t, false).title.chars().count(), 100);
    }

    #[test]
    fn a_sit_out_counts_down_to_the_hosts_song_end_only_while_it_plays() {
        let t0 = Instant::now();
        // 200 s long, at 30 s when heard 10 s ago: 160 s left.
        let f = follow(30_000, true, t0);
        assert_eq!(
            f.song_left(t0 + Duration::from_secs(10)),
            Some(Duration::from_secs(160))
        );
        // Past its end: none left, never below.
        assert_eq!(
            f.song_left(t0 + Duration::from_secs(400)),
            Some(Duration::ZERO)
        );
        // Paused, or of unknown length: no countdown.
        assert_eq!(follow(30_000, false, t0).song_left(t0), None);
        let mut unknown = follow(30_000, true, t0);
        unknown.state.track = Some(song(ID, None));
        assert_eq!(unknown.song_left(t0), None);
    }

    #[test]
    fn a_lost_connection_is_tried_quickly_then_further_apart() {
        let s = Duration::from_secs;
        let tries: Vec<Duration> = (0..6)
            .map(|n| retry_delay(RECONNECT, s(n), n as u32))
            .collect();
        assert_eq!(tries, [s(1), s(2), s(4), s(8), s(8), s(8)]);
        // Lost: never given up, about a minute apart at most.
        assert_eq!(retry_delay(RECONNECT, s(30), 5), s(15));
        assert_eq!(retry_delay(RECONNECT, s(70), 7), s(35));
        assert_eq!(retry_delay(RECONNECT, s(3600), 70), s(60));
    }

    #[test]
    fn one_guest_cant_skip_songs_for_the_room() {
        let on = RoomSettings {
            skip_unplayable: true,
            ..RoomSettings::default()
        };
        // A griefer alone among three guests, or half of the room: the song plays on.
        assert!(!skip_unplayable(on, 1, 3));
        assert!(!skip_unplayable(on, 2, 4));
        assert!(skip_unplayable(on, 2, 3));
        assert!(skip_unplayable(on, 1, 1));
        // A relay that didn't count (no numbers) never skips; nor does a room that's off.
        assert!(!skip_unplayable(on, 0, 0));
        assert!(!skip_unplayable(RoomSettings::default(), 3, 3));
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_broadcast_stays_local_and_a_late_answer_cannot_stop_a_new_play() {
        use crate::controller::tests::{offline, track};
        use crate::controller::{Action, Msg};
        use featherplay_audio::AudioEvent;
        use featherplay_core::live::LiveState;
        use featherplay_integrations::UiCommand;
        let home = crate::test_home("live-room");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        let mut station = track("station");
        station.video_type = VideoType::Live;
        station.duration = None;
        c.settings.playback_speed = 125;
        c.action(Action::Play {
            tracks: vec![station.clone(), track("b")],
            start: 0,
            radio: false,
        });
        c.action(Action::Prepare(vec![(
            station.id.clone(),
            Some(station.clone()),
        )]));
        c.hint_id(station.id.clone());
        assert!(c.streams.resolve_of(&station.id).is_none());
        c.api_command(UiCommand::Pause);
        assert_eq!(
            c.shown_state.as_ref().unwrap().live(),
            Some(LiveState::Paused)
        );
        c.api_command(UiCommand::Play);
        c.message(Msg::Audio(1, AudioEvent::Live(LiveState::Ended)));
        let position = Duration::from_secs(8);
        for cmd in [
            UiCommand::SeekTo(position),
            UiCommand::SeekBack(position),
            UiCommand::SeekForward(position),
        ] {
            c.api_command(cmd);
        }
        let state = c.shown_state.as_ref().unwrap();
        assert_eq!(state.live(), Some(LiveState::Connecting));
        assert_eq!((state.speed, state.position), (1., Duration::ZERO));
        let np = super::super::now_playing(&station, true, position);
        assert!(np.duration.is_none() && np.position.is_zero());
        assert_eq!(
            featherplay_integrations::discord::timeline(&np, std::time::SystemTime::now()),
            None
        );
        c.settings.listen_together_relay = "http://127.0.0.1:1".into();
        c.together_connect(Target::Create, Duration::from_secs(3600), true);
        c.together.room.as_mut().unwrap().view.phase = Phase::Open;
        c.together_host_check();
        let sent = c.together.room.as_ref().unwrap().sent.as_ref().unwrap();
        assert!(sent.track.is_none() && !sent.playing && sent.up_next.is_empty());
        c.api_command(UiCommand::Next);
        c.message(Msg::Audio(2, AudioEvent::Live(LiveState::Offline)));
        assert_eq!(c.player.live(), None);
        assert_eq!(c.player.resolving(), Some(&track("b").id));
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn tuning_stays_with_the_host_and_only_the_songs_reach_guests() {
        use crate::catalog::Source;
        use crate::controller::tests::{offline, track};
        use crate::fixtures::{FixtureSet, Fixtures};
        use std::sync::Arc;
        for host in [true, false] {
            let home = crate::test_home("tune-room");
            let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
            let fixtures = Arc::new(Fixtures::load_set(FixtureSet::Recorded).unwrap());
            let src = Arc::new(Source::Fixtures(fixtures.clone()));
            c.ui.catalog.set((*src).clone());
            c.input(Input::PlayRadio(fixtures.radio_page().unwrap(), 0));
            let station = c.player.queue().station();
            c.request_tune(station, 1, 1, src.clone());
            c.settings.listen_together_relay = "http://127.0.0.1:1".into();
            let target = if host {
                Target::Create
            } else {
                Target::Join {
                    code: RoomCode::parse("ABCD-2345").unwrap(),
                    token: None,
                }
            };
            c.together_connect(target, Duration::from_secs(3600), host);
            if !host {
                c.request_tune(station, 2, 2, src.clone());
                assert!(c.tune.is_none());
            }
            c.together.room.as_mut().unwrap().view.phase = Phase::Open;
            let songs: Vec<_> = (0..7).map(|i| track(&format!("tunedtrack{i}"))).collect();
            c.tuned(1, &src, Ok(songs.into()));
            assert_eq!(c.player.queue().tuning().unwrap().tuned(), host);
            if host {
                c.together_host_check();
                let sent = c.together.room.as_ref().unwrap().sent.as_ref().unwrap();
                assert_eq!(sent.up_next.len(), 5);
                assert_eq!(sent.up_next[0], "tunedtrack0");
            }
        }
    }

    /// A late report from the room must never start music after the host paused
    /// or the host's own stream failed. A user pause may arrive before the reply.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_rooms_automatic_skip_never_resumes_a_stopped_host() {
        use crate::controller::tests::{offline, track};
        use featherplay_core::failure::Failure;

        for paused in [true, false] {
            let home = crate::test_home("room-delay");
            let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
            c.settings.listen_together_relay = "http://127.0.0.1:1".into();
            c.together_connect(Target::Create, Duration::from_secs(3600), true);
            let room = c.together.room.as_mut().unwrap();
            room.view.phase = Phase::Open;
            room.view.settings.skip_unplayable = true;
            let a = track("aaaaaaaaaaa");
            let b = track("bbbbbbbbbbb");
            c.player.handle(Input::Enqueue(vec![a.clone(), b]));
            if paused {
                c.input(Input::Toggle);
            } else {
                c.input(Input::Resolved {
                    id: a.id.clone(),
                    result: Err(Failure::network("offline")),
                });
            }
            assert!(!c.player.wants_play());
            c.together_message(RelayMsg::CantPlay {
                from: "guest".into(),
                track: a.id.0.clone(),
                reports: 1,
                guests: 1,
            });
            assert!(!c.player.wants_play(), "report restarted a silent room");
            assert_eq!(c.player.queue().current().unwrap().id, a.id);
            c.session_file.flush();
        }
    }

    #[cfg(feature = "test-support")]
    #[tokio::test(start_paused = true)]
    async fn an_existing_automatic_retry_expires_even_while_joining_a_room() {
        use crate::controller::tests::{offline, track};
        use featherplay_core::failure::Failure;

        let home = crate::test_home("guest-pending");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        c.player.handle(Input::Enqueue(vec![track(ID)]));
        c.player.handle(Input::SeekTo(Duration::from_secs(37)));
        c.input(Input::Resolved {
            id: TrackId(ID.into()),
            result: Err(Failure::network("offline")),
        });
        c.connection_changed(true);
        assert!(c.player.wants_play());

        c.ui.catalog.set(crate::catalog::Source::Unreachable);
        c.settings.listen_together_relay = "http://127.0.0.1:1".into();
        let target = Target::Join {
            code: RoomCode::parse("ABCD-2345").unwrap(),
            token: None,
        };
        c.together_connect(target, Duration::from_secs(86_400), false);
        tokio::time::advance(Duration::from_secs(8 * 3600)).await;
        c.expire_recovery();
        assert!(!c.player.wants_play());
        assert_eq!(c.player.position(), Duration::from_secs(37));
        c.session_file.flush();
    }

    /// A guest's local connection stopped playback. Host updates must not keep
    /// pressing Play on their behalf while the player asks them to wait.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_guests_failed_stream_waits_for_play_before_following_again() {
        use crate::controller::tests::{offline, track};
        use featherplay_core::failure::Failure;

        let home = crate::test_home("guest-network");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        c.ui.catalog.set(crate::catalog::Source::Unreachable);
        c.settings.listen_together_relay = "http://127.0.0.1:1".into();
        let target = Target::Join {
            code: RoomCode::parse("ABCD-2345").unwrap(),
            token: None,
        };
        c.together_connect(target, Duration::from_secs(3600), false);
        let room = c.together.room.as_mut().unwrap();
        room.view.phase = Phase::Open;
        room.owns_queue = true;
        room.follow(follow(0, true, Instant::now()).state, 0);
        let id = TrackId("aaaaaaaaaaa".into());
        c.player.handle(Input::Enqueue(vec![track(&id.0)]));
        c.input(Input::Resolved {
            id,
            result: Err(Failure::network("offline")),
        });
        assert!(matches!(c.player.status(), Status::Stopped(_)));
        c.together_tick();
        assert!(!c.player.wants_play(), "the room restarted a failed stream");
        assert!(!c.together.room.as_ref().unwrap().view.following);
        c.action(crate::controller::Action::Toggle);
        assert!(c.player.wants_play());
        assert!(c.together.room.as_ref().unwrap().view.following);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_guests_song_timer_stops_after_a_pause_or_a_transition_to_live_radio() {
        use crate::controller::{sleep::SleepAction, tests::offline};

        for live in [true, false] {
            let home = crate::test_home("guest-song-end");
            let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
            c.ui.catalog.set(crate::catalog::Source::Unreachable);
            c.settings.listen_together_relay = "http://127.0.0.1:1".into();
            let target = Target::Join {
                code: RoomCode::parse("ABCD-2345").unwrap(),
                token: None,
            };
            c.together_connect(target, Duration::from_secs(3600), false);
            let update = |c: &mut Controller, id: Option<&str>, playing| {
                let room = c.together.room.as_mut().unwrap();
                room.view.phase = Phase::Open;
                room.loaded = None;
                let mut state = follow(0, playing, Instant::now()).state;
                state.track = id.map(|id| song(id, Some(200_000)));
                room.follow(state, 0);
                c.together_follow(false, true);
                c.sleep_check();
            };
            update(&mut c, Some(ID), true);
            assert!(c.player.wants_play());
            c.sleep_action(SleepAction::SongEnd);
            update(&mut c, Some(ID), false);
            assert!(c.player.pauses_at_end(), "a pause on A is not its end");
            if live {
                update(&mut c, Some(ID), true);
                update(&mut c, None, false);
                assert!(!c.player.wants_play());
                assert!(!c.player.pauses_at_end());
            }
            update(&mut c, Some("bbbbbbbbbbb"), true);
            assert!(!c.player.wants_play());
            assert!(!c.player.pauses_at_end());
            assert!(!c.together.room.as_ref().unwrap().view.following);
        }
    }

    /// Whatever stops the music on this PC alone (the sleep timer, an output that went away)
    /// leaves the guest out of what the room does next, also in a lost room, a paused one,
    /// or one whose song the guest sits out. "The room plays on" is said once, when it does.
    /// An output that was only switched keeps the guest with the room, unless its music was
    /// theirs alone (a lost room).
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_pause_of_this_pcs_own_always_ends_the_following() {
        use crate::controller::sleep::SleepAction;
        use crate::controller::tests::{offline, track};
        use featherplay_audio::AudioEvent;
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Room {
            Plays,
            Lost,
            Paused,
            SatOut,
        }
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Stop {
            Timer,
            /// The timer is on, and the music has paused as it fades.
            Fade,
            Output,
            Switched,
        }

        let mut wrong = Vec::new();
        for room in [Room::Plays, Room::Lost, Room::Paused, Room::SatOut] {
            for stop in [Stop::Timer, Stop::Fade, Stop::Output, Stop::Switched] {
                let home = crate::test_home("together-stops");
                let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
                let said = std::sync::Arc::new(AtomicUsize::new(0));
                let count = said.clone();
                c.ui.events = Box::new(move |e| {
                    if matches!(e, UiEvent::TogetherNotice(TogetherNotice::PausedForYou)) {
                        count.fetch_add(1, Ordering::Relaxed);
                    }
                });
                c.settings.listen_together_relay = "http://127.0.0.1:1".into();
                let target = Target::Join {
                    code: RoomCode::parse("ABCD-2345").unwrap(),
                    token: None,
                };
                // Tried in an hour: nothing connects.
                c.together_connect(target, Duration::from_secs(3600), false);
                c.input(Input::PlayTracks {
                    tracks: vec![track("aaaaaaaaaaa")],
                    start: 0,
                    radio: false,
                });
                let r = c.together.room.as_mut().unwrap();
                r.view.phase = if room == Room::Lost {
                    Phase::Lost
                } else {
                    Phase::Open
                };
                r.follow(follow(0, room != Room::Paused, Instant::now()).state, 0);
                if room == Room::SatOut {
                    r.view.sitting_out = Some(SitOut::NoCopy);
                }
                if stop == Stop::Fade {
                    c.settings.sleep_fade = 120;
                    c.sleep_action(SleepAction::Minutes(1));
                }
                let paused = matches!(room, Room::Paused | Room::SatOut) || stop == Stop::Fade;
                if paused {
                    c.input(Input::Toggle);
                }
                match stop {
                    Stop::Timer => c.sleep_action(SleepAction::Minutes(0)),
                    Stop::Fade => c.sleep_check(),
                    Stop::Output => c.message(Msg::Audio(0, AudioEvent::DeviceLost)),
                    Stop::Switched => c.message(Msg::Audio(0, AudioEvent::OutputSwitched)),
                }
                let now = |c: &Controller| {
                    let follows = c.together.room.as_ref().unwrap().view.following;
                    (follows, c.player.wants_play(), said.load(Ordering::Relaxed))
                };
                let stays = stop == Stop::Switched && room != Room::Lost;
                let tell = !stays && matches!(room, Room::Plays | Room::SatOut);
                let right = (stays, stays && room == Room::Plays, usize::from(tell));
                let at_once = now(&c);
                // The host plays on, and the room is back.
                c.together.room.as_mut().unwrap().view.phase = Phase::Open;
                for _ in 0..2 {
                    c.together_message(RelayMsg::State(
                        featherplay_integrations::together::RoomState {
                            play: follow(0, true, Instant::now()).state,
                            age_ms: 0,
                        },
                    ));
                }
                let later = now(&c);
                let right_later = (stays, stays && room != Room::SatOut, usize::from(!stays));
                if (at_once, later) != (right, right_later) {
                    wrong.push(format!("{room:?} {stop:?}: {at_once:?}, then {later:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
