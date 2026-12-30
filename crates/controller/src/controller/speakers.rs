//! Play on speakers (`featherplay_speakers`): the window's Play on menu finds DLNA speakers
//! on the network and moves playback to one and back.
//!
//! - **Finding them:** only while the menu is open (`SpeakerAction::StartDiscovery` to
//!   `StopDiscovery`): a search at once, then one every `RESEARCH` while it stays open. No
//!   search otherwise, and no traffic between searches.
//! - **Playing on one:** the engine's output becomes the speaker's (`AudioEngine::play_to`),
//!   so the PC goes quiet, and the speaker is given the stream's URL. The mix stands still
//!   until the speaker connects, then reaches it a few seconds late (its own buffer). Seeks,
//!   skips, the equalizer and SponsorBlock all act on the mix, so they reach it too.
//! - **Pause:** the speaker is paused too (AVTransport `Pause`) and the mix stops being
//!   sent; nothing is asked of it while paused, so no timer runs. The play sends `Play`, or
//!   sets the stream again first if the local address changed, the speaker disconnected or stopped
//!   (`Renderer::resume`). One request at a time, the latest wish last.
//! - **Volume:** each output keeps its own. While on a speaker the engine plays at full
//!   level and the volume slider (`Action::SetVolume`, `PlayerState::volume`) is the
//!   speaker's own (RenderingControl), not saved in the settings; back on This PC the
//!   slider is the PC's again. A volume set while connecting wins over the speaker's own,
//!   read as it takes the stream.
//! - **Again on the same speaker:** the last session's `Stop` is awaited before the new
//!   session sets its stream (`Speakers::stopping`), so it can't land after the new `Play`.
//! - **The speaker going away:** while playing on one its transport's state is asked every
//!   `POLL`.
//!   Two unanswered asks in a row, or a stop the app didn't send, and playback pauses and
//!   moves back to This PC (`SpeakerOutput::Lost`, for a toast with Resume). A speaker that
//!   says it plays but hasn't fetched the stream `FETCH_WITHIN` after taking it (Windows
//!   Firewall's prompt declined, most likely) hands back to This PC too, without the pause;
//!   `LostWhy::message` says why and `LostWhy::help_page` where to allow featherplay. That
//!   deadline is a timer of its own (`Session::fetch_by`), dropped on a pause: the play sets
//!   the stream again unless the speaker still holds it.
//!
//! Everything that talks to a speaker runs in a task and answers as `Msg::Speakers`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use featherplay_audio::RemoteOut;
use featherplay_speakers::{Format, Renderer, StreamServer};
use tokio::task::JoinHandle;

use super::{Controller, Msg, UiEvent};

/// How often the search runs again while the menu stays open.
const RESEARCH: Duration = Duration::from_secs(10);
/// How often the transport's state is asked while playing on a speaker.
const POLL: Duration = Duration::from_secs(5);
/// Unanswered asks in a row that mean the speaker is gone.
const MISSES: u8 = 2;
/// How long a speaker that took the stream has to fetch it.
const FETCH_WITHIN: Duration = Duration::from_secs(10);
/// How long the speaker has to take the stop at quit.
const STOP_AT_QUIT: Duration = Duration::from_millis(1500);

/// What the Play on menu asks for.
#[derive(Debug)]
pub enum SpeakerAction {
    /// The menu opened: search now, and again every few seconds while it stays open.
    StartDiscovery,
    /// The menu closed: no more searches.
    StopDiscovery,
    /// Play on this speaker (`Speaker::id`).
    Connect(String),
    /// Back to This PC.
    Disconnect,
}

/// A speaker the menu lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Speaker {
    /// Stays the same across searches and restarts.
    pub id: String,
    pub name: String,
}

/// Where playback goes, for the menu and the bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpeakerOutput {
    /// This PC's output device.
    ThisPc,
    /// Being handed to this speaker (`id` is `Speaker::id`, `name` for display); the PC is
    /// quiet meanwhile.
    Connecting { id: String, name: String },
    /// On this speaker. `volume` (0 to 100) is its own, `None` when it has no volume control.
    Playing {
        id: String,
        name: String,
        volume: Option<u8>,
    },
    /// Back on This PC after this speaker went away or wouldn't play; see `LostWhy`.
    Lost { name: String, why: LostWhy },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LostWhy {
    /// It stopped answering, or stopped playing, while on it: playback paused (the window
    /// offers Resume).
    Gone,
    /// It wouldn't take the stream, or couldn't be reached to start: playback carries on on
    /// This PC as before.
    Refused,
    /// It took the stream but never fetched it: most likely Windows Firewall keeps it off
    /// this PC (its prompt declined). Playback carries on on This PC; nothing was heard.
    Unfetched,
}

/// Windows Security's firewall page, where "Allow an app through firewall" is.
#[cfg(windows)]
const FIREWALL_PAGE: &str = "windowsdefender://network/";

impl LostWhy {
    /// Why the speaker was lost, as the window says it.
    pub fn message(self) -> &'static str {
        match self {
            LostWhy::Gone =>
            /* tr */
            {
                "The speaker stopped answering."
            }
            LostWhy::Refused =>
            /* tr */
            {
                "The speaker wouldn't play featherplay."
            }
            #[cfg(windows)]
            LostWhy::Unfetched => {
                /* tr */
                "The speaker couldn't reach featherplay. Windows Firewall may be blocking it."
            }
            #[cfg(not(windows))]
            LostWhy::Unfetched => {
                /* tr */
                "The speaker couldn't reach featherplay. A firewall on this PC may be blocking it."
            }
        }
    }

    /// A page of the system's to open for a fix (`open::url`): the firewall's, where
    /// featherplay can be allowed, when the speaker couldn't reach it.
    pub fn help_page(self) -> Option<&'static str> {
        #[cfg(windows)]
        if self == LostWhy::Unfetched {
            return Some(FIREWALL_PAGE);
        }
        None
    }
}

/// The Play on menu's state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpeakersState {
    /// A search is running.
    pub searching: bool,
    /// The speakers the last search found, by name.
    pub speakers: Vec<Speaker>,
    pub output: SpeakerOutput,
}

/// What the speakers' tasks answer.
pub(super) enum SpeakerMsg {
    Found(Vec<Renderer>),
    /// The speaker took the stream (with its volume, if it has one) or why not.
    Started(u64, Result<(StreamServer, Option<u8>), String>),
    /// The transport's state, or that the speaker didn't answer (`true`: unreachable).
    State(u64, Result<String, bool>),
    /// A pause (`true`) or play went through: for a play, whether the stream was set again
    /// and the stream's fetch count before `resume` ran.
    Transport {
        no: u64,
        pause: bool,
        fetches_before: u32,
        result: Result<bool, String>,
    },
    VolumeSet(u64),
}

/// The controller's side of Play on speakers.
pub(super) struct Speakers {
    found: Vec<Renderer>,
    searching: bool,
    /// The menu is open: searches run.
    open: bool,
    next_search: Option<Instant>,
    /// Counts sessions, so a late answer from an old one is dropped.
    session_no: u64,
    session: Option<Session>,
    /// The last session's `Stop` and its speaker's id, while it may be on its way: a new
    /// session on that speaker awaits it before setting its stream.
    stopping: Option<(String, JoinHandle<()>)>,
    output: SpeakerOutput,
}

struct Session {
    renderer: Renderer,
    /// The mix's way out, to see whether the speaker still holds the stream.
    out: RemoteOut,
    /// Serving once the speaker took it.
    server: Option<StreamServer>,
    /// The stream's fetches when it was last given to the speaker.
    fetches_at: u32,
    /// Playback is paused here, the pause sent last, and whether one is on its way.
    paused: bool,
    paused_sent: bool,
    transport_busy: bool,
    /// The speaker's volume, as last set or read.
    volume: Option<u8>,
    /// The volume sent last and whether a set is on its way.
    volume_sent: Option<u8>,
    volume_busy: bool,
    next_poll: Option<Instant>,
    polling: bool,
    misses: u8,
    /// It has reported playing since it took the stream.
    seen_playing: bool,
    /// By when it must have fetched the stream it took (`FETCH_WITHIN`); `None` once
    /// checked, and while paused.
    fetch_by: Option<Instant>,
}

impl Session {
    /// A new session for `renderer`: starts paused unless playback currently wants to play
    /// (so connecting while paused, idle or stopped pauses the speaker and arms no timers).
    fn new(renderer: Renderer, out: RemoteOut, wants_play: bool) -> Session {
        Session {
            renderer,
            out,
            server: None,
            fetches_at: 0,
            paused: !wants_play,
            paused_sent: false,
            transport_busy: false,
            volume: None,
            volume_sent: None,
            volume_busy: false,
            next_poll: None,
            polling: false,
            misses: 0,
            seen_playing: false,
            fetch_by: None,
        }
    }

    /// The speaker took the stream: arm its poll and fetch deadline only while playing.
    fn started(&mut self, server: StreamServer, volume: Option<u8>, now: Instant) {
        self.server = Some(server);
        self.took_volume(volume);
        if !self.paused {
            self.next_poll = Some(now + POLL);
            self.fetch_by = Some(now + FETCH_WITHIN);
        }
    }

    /// Takes the transport's state, or that the speaker didn't answer (`true`: unreachable),
    /// and says whether the speaker is gone: two unanswered asks in a row, or stopped after
    /// it played (stopped from its own remote, or by another app).
    fn heard(&mut self, state: Result<&str, bool>) -> bool {
        match state {
            Ok("PLAYING" | "TRANSITIONING") => {
                self.misses = 0;
                self.seen_playing = true;
                false
            }
            Ok(other) => {
                self.misses = 0;
                self.seen_playing && matches!(other, "STOPPED" | "NO_MEDIA_PRESENT")
            }
            Err(true) => {
                self.misses += 1;
                self.misses >= MISSES
            }
            // An answer that isn't one: it's there.
            Err(false) => false,
        }
    }

    /// Playback paused (`true`) or played here. No asks and no fetch deadline while paused:
    /// the play sets the stream again (and the deadline anew) unless the speaker still
    /// holds it, in which case it fetched.
    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.next_poll = None;
            self.fetch_by = None;
        }
    }

    /// At `now`: whether the fetch deadline passed with no fetch since it took the stream.
    /// Checked once.
    fn unfetched(&mut self, now: Instant) -> bool {
        if self.paused || self.fetch_by.is_none_or(|t| t > now) {
            return false;
        }
        self.fetch_by = None;
        self.server
            .as_ref()
            .is_some_and(|server| server.fetches() == self.fetches_at)
    }

    /// A play went through: if the stream was set again, the fetch count taken before
    /// `resume` is the baseline (a fast speaker may fetch before the SOAP reply returns),
    /// and the speaker has `FETCH_WITHIN` to fetch it.
    fn resumed(&mut self, set_again: bool, fetches_before: u32, now: Instant) {
        if set_again {
            self.fetches_at = fetches_before;
            self.seen_playing = false;
        }
        if !self.paused {
            self.next_poll = Some(now + POLL);
            if set_again {
                self.fetch_by = Some(now + FETCH_WITHIN);
            }
        }
    }

    /// The speaker's volume read as it took the stream: a volume set meanwhile wins (and is
    /// sent, as it differs from the one sent), unless the speaker has no volume control.
    fn took_volume(&mut self, read: Option<u8>) {
        self.volume = self.volume.filter(|_| read.is_some()).or(read);
        self.volume_sent = read;
    }
}

impl Default for Speakers {
    fn default() -> Self {
        Speakers {
            found: Vec::new(),
            searching: false,
            open: false,
            next_search: None,
            session_no: 0,
            session: None,
            stopping: None,
            output: SpeakerOutput::ThisPc,
        }
    }
}

impl Speakers {
    /// On a speaker (or being handed to one): the engine plays at full level, and the
    /// volume slider is the speaker's.
    pub(super) fn active(&self) -> bool {
        self.session.is_some()
    }

    /// The speaker's volume as the slider shows it, while on one.
    pub(super) fn slider(&self) -> Option<f32> {
        self.session
            .as_ref()
            .map(|s| f32::from(s.volume.unwrap_or(100)) / 100.0)
    }

    /// Current speaker output routing state.
    pub(super) fn output(&self) -> &SpeakerOutput {
        &self.output
    }

    /// When the controller's loop must wake for the speakers: the next search while the
    /// menu is open, the next state ask and the fetch deadline while playing on a speaker.
    /// `None`: no timer.
    pub(super) fn due(&self) -> Option<Instant> {
        let search = self.next_search.filter(|_| self.open && !self.searching);
        let session = self.session.as_ref().filter(|s| !s.paused);
        let poll = session.filter(|s| !s.polling).and_then(|s| s.next_poll);
        let fetch_by = session.and_then(|s| s.fetch_by);
        [search, poll, fetch_by].into_iter().flatten().min()
    }

    fn state(&self) -> SpeakersState {
        SpeakersState {
            searching: self.searching,
            speakers: self
                .found
                .iter()
                .map(|r| Speaker {
                    id: r.id().to_owned(),
                    name: r.name().to_owned(),
                })
                .collect(),
            output: self.output.clone(),
        }
    }
}

impl Controller {
    pub(super) fn speaker_action(&mut self, action: SpeakerAction) {
        match action {
            SpeakerAction::StartDiscovery => {
                self.speakers.open = true;
                if !self.speakers.searching {
                    self.search_speakers();
                }
            }
            SpeakerAction::StopDiscovery => {
                self.speakers.open = false;
                self.speakers.next_search = None;
            }
            SpeakerAction::Connect(id) => self.connect_speaker(&id),
            SpeakerAction::Disconnect => {
                if self.speakers.session.is_some() {
                    self.leave_speaker(None);
                }
            }
        }
    }

    /// The loop's timer for the speakers fired (`Speakers::due`).
    pub(super) fn speakers_due(&mut self) {
        self.catch_up();
        let now = Instant::now();
        if self.speakers.open
            && !self.speakers.searching
            && self.speakers.next_search.is_some_and(|t| t <= now)
        {
            self.search_speakers();
        }
        let no = self.speakers.session_no;
        let Some(s) = self.speakers.session.as_mut() else {
            return;
        };
        if s.unfetched(now) {
            log!("speakers: the speaker never fetched the stream");
            self.leave_speaker(Some(LostWhy::Unfetched));
            return;
        }
        if s.polling || s.next_poll.is_none_or(|t| t > now) {
            return;
        }
        s.polling = true;
        s.next_poll = None;
        let renderer = s.renderer.clone();
        let tx = self.tx.clone();
        crate::task::spawn_detached(async move {
            let state = renderer
                .state()
                .await
                .map_err(|e| matches!(e, featherplay_speakers::Error::Unreachable(_)));
            let _ = tx.send(Msg::Speakers(SpeakerMsg::State(no, state)));
        });
    }

    pub(super) fn speakers_message(&mut self, msg: SpeakerMsg) {
        match msg {
            SpeakerMsg::Found(found) => {
                self.speakers.searching = false;
                self.speakers.found = found;
                if self.speakers.open {
                    self.speakers.next_search = Some(Instant::now() + RESEARCH);
                }
                self.push_speakers();
            }
            SpeakerMsg::Started(no, result) if no == self.speakers.session_no => {
                self.speaker_started(result);
            }
            SpeakerMsg::State(no, state) if no == self.speakers.session_no => {
                self.speaker_state(state);
            }
            SpeakerMsg::Transport {
                no,
                pause,
                fetches_before,
                result,
            } if no == self.speakers.session_no => {
                self.speaker_transport(pause, fetches_before, result);
            }
            SpeakerMsg::VolumeSet(no) if no == self.speakers.session_no => {
                if let Some(s) = self.speakers.session.as_mut() {
                    s.volume_busy = false;
                }
                self.send_speaker_volume();
            }
            // From a session that's over.
            SpeakerMsg::Started(..)
            | SpeakerMsg::State(..)
            | SpeakerMsg::Transport { .. }
            | SpeakerMsg::VolumeSet(_) => {}
        }
    }

    /// Playback paused (`true`) or played here: the speaker follows (`send_speaker_transport`).
    pub(super) fn speaker_paused(&mut self, paused: bool) {
        let Some(s) = self.speakers.session.as_mut() else {
            return;
        };
        s.set_paused(paused);
        self.send_speaker_transport();
    }

    /// Sends the speaker the pause or play last asked for, one request at a time.
    fn send_speaker_transport(&mut self) {
        let no = self.speakers.session_no;
        let Some(s) = self.speakers.session.as_mut() else {
            return;
        };
        let Some(server) = s.server.as_mut() else {
            return;
        };
        if s.transport_busy || s.paused == s.paused_sent {
            return;
        }
        let connected = if s.paused {
            false
        } else {
            // After sleep the old TCP connection can still look open even though
            // this PC's address changed. Take the fetch baseline on the new server.
            match server.refresh_route(s.renderer.addr()) {
                Ok(rebound) => !rebound && s.out.listening(),
                Err(e) => {
                    log!("speakers: couldn't reopen the stream on resume: {e}");
                    self.leave_speaker(Some(LostWhy::Gone));
                    return;
                }
            }
        };
        s.transport_busy = true;
        s.paused_sent = s.paused;
        let pause = s.paused;
        let (url, format): (String, Format) = (server.url().to_owned(), server.format());
        let fetches_before = server.fetches();
        let renderer = s.renderer.clone();
        let tx = self.tx.clone();
        crate::task::spawn_detached(async move {
            let result = if pause {
                renderer.pause().await.map(|()| false)
            } else {
                renderer.resume(&url, format, connected).await
            };
            let result = result.map_err(|e| e.to_string());
            let _ = tx.send(Msg::Speakers(SpeakerMsg::Transport {
                no,
                pause,
                fetches_before,
                result,
            }));
        });
    }

    fn speaker_transport(
        &mut self,
        pause: bool,
        fetches_before: u32,
        result: Result<bool, String>,
    ) {
        let Some(s) = self.speakers.session.as_mut() else {
            return;
        };
        s.transport_busy = false;
        match result {
            // A speaker that missed the pause is seen to on the play.
            Err(e) if pause => log!("speakers: pause: {e}"),
            Err(e) => {
                log!("speakers: the speaker wouldn't play again: {e}");
                self.leave_speaker(Some(LostWhy::Gone));
                return;
            }
            Ok(set_again) => {
                if set_again {
                    log!("speakers: the speaker had let the stream go: set again");
                }
                if !pause {
                    s.resumed(set_again, fetches_before, Instant::now());
                }
            }
        }
        self.send_speaker_transport();
    }

    /// The volume slider while on a speaker: the speaker's own volume, not saved here.
    pub(super) fn set_speaker_volume(&mut self, value: f32) {
        let Some(s) = self.speakers.session.as_mut() else {
            return;
        };
        let volume = (value.clamp(0.0, 1.0) * 100.0).round() as u8;
        s.volume = Some(volume);
        if let SpeakerOutput::Playing { volume: shown, .. } = &mut self.speakers.output {
            *shown = Some(volume);
        }
        self.send_speaker_volume();
    }

    /// Sends the speaker the volume asked for, one request at a time: a slider's drag
    /// sends the latest value once the one before is through.
    fn send_speaker_volume(&mut self) {
        let no = self.speakers.session_no;
        let Some(s) = self.speakers.session.as_mut() else {
            return;
        };
        if s.volume_busy || s.server.is_none() || s.volume == s.volume_sent {
            return;
        }
        let Some(volume) = s.volume else {
            return;
        };
        s.volume_busy = true;
        s.volume_sent = Some(volume);
        let renderer = s.renderer.clone();
        let tx = self.tx.clone();
        crate::task::spawn_detached(async move {
            if let Err(e) = renderer.set_volume(volume).await {
                log!("speakers: volume: {e}");
            }
            let _ = tx.send(Msg::Speakers(SpeakerMsg::VolumeSet(no)));
        });
    }

    fn search_speakers(&mut self) {
        self.speakers.searching = true;
        self.speakers.next_search = None;
        self.push_speakers();
        let tx = self.tx.clone();
        crate::task::spawn_detached(async move {
            let found = featherplay_speakers::discover().await;
            let _ = tx.send(Msg::Speakers(SpeakerMsg::Found(found)));
        });
    }

    fn connect_speaker(&mut self, id: &str) {
        let Some(renderer) = self.speakers.found.iter().find(|r| r.id() == id).cloned() else {
            return;
        };
        if self.speakers.session.is_some() {
            self.stop_speaker();
        }
        // The last stop, if it was this speaker's, goes first.
        let stopping = self
            .speakers
            .stopping
            .take()
            .filter(|(id, _)| id == renderer.id())
            .map(|(_, stop)| stop);
        log!("speakers: playing on a speaker");
        self.speakers.session_no += 1;
        let no = self.speakers.session_no;
        let out = RemoteOut::new();
        self.audio.play_to(Some(out.clone()), false);
        self.speakers.session = Some(Session::new(
            renderer.clone(),
            out.clone(),
            self.player.wants_play(),
        ));
        self.audio.set_volume(self.engine_volume());
        self.speakers.output = SpeakerOutput::Connecting {
            id: renderer.id().to_owned(),
            name: renderer.name().to_owned(),
        };
        self.push_speakers();
        self.headphones_speaker_changed();
        let tx = self.tx.clone();
        crate::task::spawn_detached(async move {
            let result = start(&renderer, out, stopping).await;
            let _ = tx.send(Msg::Speakers(SpeakerMsg::Started(no, result)));
        });
    }

    fn speaker_started(&mut self, result: Result<(StreamServer, Option<u8>), String>) {
        let Some(s) = self.speakers.session.as_mut() else {
            return;
        };
        let id = s.renderer.id().to_owned();
        let name = s.renderer.name().to_owned();
        match result {
            Ok((server, volume)) => {
                log!("speakers: the speaker took the stream");
                s.started(server, volume, Instant::now());
                let volume = s.volume;
                self.speakers.output = SpeakerOutput::Playing { id, name, volume };
                // Paused meanwhile, or before: the speaker pauses too. A volume set
                // meanwhile goes out.
                self.send_speaker_transport();
                self.send_speaker_volume();
                self.push_speakers();
                self.push_state();
            }
            Err(e) => {
                log!("speakers: the speaker didn't take the stream: {e}");
                self.leave_speaker(Some(LostWhy::Refused));
            }
        }
    }

    fn speaker_state(&mut self, state: Result<String, bool>) {
        let Some(s) = self.speakers.session.as_mut() else {
            return;
        };
        s.polling = false;
        if !s.paused {
            s.next_poll = Some(Instant::now() + POLL);
        }
        let was_playing = s.seen_playing;
        let gone = s.heard(state.as_deref().map_err(|&u| u));
        if !was_playing && s.seen_playing {
            log!("speakers: the speaker plays");
        }
        if gone {
            log!("speakers: the speaker went away");
            self.leave_speaker(Some(LostWhy::Gone));
        }
    }

    /// Back to This PC: `None` as asked; else the speaker was lost, and playback pauses
    /// first if it was `Gone`.
    fn leave_speaker(&mut self, lost: Option<LostWhy>) {
        let Some(name) = self
            .speakers
            .session
            .as_ref()
            .map(|s| s.renderer.name().to_owned())
        else {
            return;
        };
        self.stop_speaker();
        self.audio
            .play_to(None, matches!(lost, Some(LostWhy::Gone)));
        self.audio.set_volume(self.engine_volume());
        self.speakers.output = match lost {
            None => SpeakerOutput::ThisPc,
            Some(why) => SpeakerOutput::Lost { name, why },
        };
        self.push_speakers();
        self.headphones_speaker_changed();
        self.push_state();
    }

    /// Ends the session: the speaker is told to stop (it may be gone already) and the
    /// stream stops listening. The stop is kept (`Speakers::stopping`) for a new session
    /// on the same speaker to await.
    fn stop_speaker(&mut self) {
        let Some(s) = self.speakers.session.take() else {
            return;
        };
        self.speakers.session_no += 1;
        let renderer = s.renderer;
        let id = renderer.id().to_owned();
        let stop = crate::task::spawn_boxed(async move {
            let _ = renderer.stop().await;
        });
        self.speakers.stopping = Some((id, stop));
    }

    /// At quit: the speaker is told to stop, waiting a moment for it.
    pub(super) async fn speakers_quit(&mut self) {
        if let Some(s) = self.speakers.session.take() {
            let _ = tokio::time::timeout(STOP_AT_QUIT, s.renderer.stop()).await;
        }
    }

    fn push_speakers(&mut self) {
        (self.ui.events)(UiEvent::Speakers(self.speakers.state()));
    }
}

/// Hands the speaker the stream: the format it takes, the listener on the address that
/// reaches it, then (after the last session's `stopping` on it, if any) the URL to play.
/// Its volume comes back with the server.
async fn start(
    renderer: &Renderer,
    out: RemoteOut,
    stopping: Option<JoinHandle<()>>,
) -> Result<(StreamServer, Option<u8>), String> {
    let format = renderer.format().await;
    let listen: featherplay_speakers::Listen = Arc::new(move || out.listen());
    let server = StreamServer::start(renderer.addr(), format, listen)
        .map_err(|e| format!("couldn't listen for it: {e}"))?;
    log!("speakers: stream as {format:?}");
    if let Some(stop) = stopping {
        let _ = stop.await;
    }
    renderer
        .play(server.url(), format)
        .await
        .map_err(|e| e.to_string())?;
    let volume = renderer.volume().await.ok();
    Ok((server, volume))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// A speaker without volume control or protocol list, its transport at `control`.
    fn renderer(control: &str) -> Renderer {
        let desc = featherplay_speakers::Description {
            name: "Kitchen".into(),
            udn: "uuid:1".into(),
            transport: featherplay_speakers::Service {
                kind: "urn:schemas-upnp-org:service:AVTransport:1".into(),
                control: control.into(),
            },
            rendering: None,
            connection: None,
        };
        let addr = reqwest::Url::parse(control).unwrap();
        let addr = addr.host_str().unwrap().parse().unwrap();
        Renderer::new(desc, addr, featherplay_speakers::client())
    }

    fn session() -> Session {
        Session {
            renderer: renderer("http://192.168.1.20/c"),
            out: RemoteOut::new(),
            server: None,
            fetches_at: 0,
            paused: false,
            paused_sent: false,
            transport_busy: false,
            volume: None,
            volume_sent: None,
            volume_busy: false,
            next_poll: None,
            polling: false,
            misses: 0,
            seen_playing: false,
            fetch_by: None,
        }
    }

    #[test]
    fn two_unanswered_asks_in_a_row_mean_gone() {
        let mut s = session();
        assert!(!s.heard(Err(true)));
        assert!(!s.heard(Ok("PLAYING")), "an answer resets the count");
        assert!(!s.heard(Err(true)));
        assert!(s.heard(Err(true)));
    }

    #[test]
    fn a_stop_counts_only_after_it_played() {
        let mut s = session();
        assert!(!s.heard(Ok("STOPPED")), "still starting");
        assert!(!s.heard(Ok("TRANSITIONING")));
        assert!(
            !s.heard(Ok("PAUSED_PLAYBACK")),
            "paused on the speaker: still there"
        );
        assert!(s.heard(Ok("STOPPED")));
        assert!(!s.heard(Err(false)), "a garbled answer is an answer");
    }

    #[test]
    fn an_unfetched_stream_says_why_and_where_to_fix_it() {
        let why = LostWhy::Unfetched;
        assert!(why.message().contains("couldn't reach featherplay"));
        #[cfg(windows)]
        {
            assert!(why.message().contains("Windows Firewall"));
            assert_eq!(why.help_page(), Some("windowsdefender://network/"));
        }
        assert_eq!(LostWhy::Gone.help_page(), None);
    }

    #[test]
    fn the_timer_runs_only_while_searching_or_on_a_speaker() {
        let mut sp = Speakers::default();
        assert_eq!(sp.due(), None, "idle: no timer");
        let at = Instant::now() + RESEARCH;
        sp.next_search = Some(at);
        assert_eq!(sp.due(), None, "menu closed: no search");
        sp.open = true;
        assert_eq!(sp.due(), Some(at));
        sp.searching = true;
        assert_eq!(sp.due(), None, "a search on its way");
        let mut s = session();
        let poll = Instant::now() + POLL;
        s.next_poll = Some(poll);
        sp.session = Some(s);
        assert_eq!(sp.due(), Some(poll));
        sp.session.as_mut().unwrap().paused = true;
        assert_eq!(sp.due(), None, "paused on a speaker: no timer");
        sp.session.as_mut().unwrap().paused = false;
        assert_eq!(
            sp.slider(),
            Some(1.0),
            "a speaker without volume shows full"
        );
    }

    #[test]
    fn a_volume_set_while_connecting_wins_over_the_speakers() {
        let mut s = session();
        s.took_volume(Some(70));
        assert_eq!(
            (s.volume, s.volume_sent),
            (Some(70), Some(70)),
            "none set: its own"
        );
        let mut s = session();
        s.volume = Some(30);
        s.took_volume(Some(70));
        assert_eq!(
            (s.volume, s.volume_sent),
            (Some(30), Some(70)),
            "set while connecting: kept, and differs from the one sent, so it goes out"
        );
        let mut s = session();
        s.volume = Some(30);
        s.took_volume(None);
        assert_eq!(s.volume, None, "a speaker without volume control");
    }

    #[test]
    fn the_fetch_deadline_is_a_timer_of_its_own_dropped_while_paused() {
        let now = Instant::now();
        let deadline = now + FETCH_WITHIN;
        let mut s = session();
        s.fetch_by = Some(deadline);
        // The poll after it, as once the first ask's answer came back late.
        s.next_poll = Some(deadline + Duration::from_secs(3));
        let mut sp = Speakers {
            session: Some(s),
            ..Speakers::default()
        };
        assert_eq!(sp.due(), Some(deadline), "at 10 s, not at the next poll");
        let s = sp.session.as_mut().unwrap();
        assert!(!s.unfetched(now), "not yet");
        // No stream served here, so nothing to say it wasn't fetched; checked once.
        assert!(!s.unfetched(deadline));
        assert_eq!(s.fetch_by, None);
        s.fetch_by = Some(deadline);
        s.set_paused(true);
        assert_eq!((s.fetch_by, s.next_poll), (None, None));
        assert_eq!(sp.due(), None, "paused: no timer");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn connecting_while_idle_or_stopped_starts_paused_with_no_timers() {
        let listen: featherplay_speakers::Listen = Arc::new(|| tokio::sync::mpsc::channel(1).1);
        let server = StreamServer::start([127, 0, 0, 1].into(), Format::Wav, listen).unwrap();
        let mut s = Session::new(renderer("http://192.168.1.20/c"), RemoteOut::new(), false);
        assert!(s.paused, "idle/stopped/paused connects paused");
        assert_ne!(
            s.paused, s.paused_sent,
            "once started, send_speaker_transport will send Pause to the speaker"
        );
        s.started(server, Some(50), Instant::now());
        assert_eq!(s.next_poll, None, "no 5 s poll while idle");
        assert_eq!(s.fetch_by, None, "no fetch deadline while idle");
        let sp = Speakers {
            session: Some(s),
            ..Speakers::default()
        };
        assert_eq!(sp.due(), None, "no timer armed");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unfetched_stream_is_seen_at_the_deadline() {
        let listen: featherplay_speakers::Listen = Arc::new(|| tokio::sync::mpsc::channel(1).1);
        let mut s = session();
        s.server = Some(StreamServer::start([127, 0, 0, 1].into(), Format::Wav, listen).unwrap());
        let deadline = Instant::now() + FETCH_WITHIN;
        s.fetch_by = Some(deadline);
        assert!(s.unfetched(deadline));
        assert!(!s.unfetched(deadline), "said once");
    }

    /// A speaker on loopback that notes each SOAP action as it comes in, and answers `Stop`
    /// only after `stop_takes`, noting `Stop done` as it does.
    fn speaker_noting(stop_takes: Duration) -> (String, Arc<Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let control = format!("http://{}/c", listener.local_addr().unwrap());
        let heard: Arc<Mutex<Vec<String>>> = Arc::default();
        let noted = Arc::clone(&heard);
        std::thread::spawn(move || {
            for mut conn in listener.incoming().flatten() {
                let noted = Arc::clone(&noted);
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !request.ends_with(b"Envelope>") {
                        match conn.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let request = String::from_utf8_lossy(&request).to_lowercase();
                    let action = request
                        .lines()
                        .find_map(|l| l.strip_prefix("soapaction:"))
                        .and_then(|v| v.split('#').nth(1))
                        .map(|a| a.trim().trim_matches('"').to_owned())
                        .unwrap_or_default();
                    noted.lock().unwrap().push(action.clone());
                    if action == "stop" {
                        std::thread::sleep(stop_takes);
                        noted.lock().unwrap().push("stop done".into());
                    }
                    let body = format!(
                        "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
                         <s:Body><u:{action}Response xmlns:u=\"urn:x\"/></s:Body></s:Envelope>"
                    );
                    let _ = write!(
                        conn,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nConnection: close\r\n\
                         Content-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                });
            }
        });
        (control, heard)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_fast_speaker_fetching_during_resume_is_not_called_unfetched() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let control = format!("http://{}/c", listener.local_addr().unwrap());
        let stream_url: Arc<Mutex<Option<String>>> = Arc::default();
        let held = Arc::clone(&stream_url);
        std::thread::spawn(move || {
            for mut conn in listener.incoming().flatten() {
                let held = Arc::clone(&held);
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !request.ends_with(b"Envelope>") {
                        match conn.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let raw = String::from_utf8_lossy(&request);
                    let action = raw
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("soapaction").then_some(v)
                        })
                        .and_then(|v| v.split('#').nth(1))
                        .map(|a| a.trim().trim_matches('"').to_ascii_lowercase())
                        .unwrap_or_default();
                    if action == "setavtransporturi"
                        && let Some((_, rest)) = raw.split_once("<CurrentURI>")
                        && let Some((uri, _)) = rest.split_once("</CurrentURI>")
                    {
                        *held.lock().unwrap() = Some(uri.to_owned());
                    }
                    if action == "play"
                        && let Some(uri) = held.lock().unwrap().clone()
                    {
                        // Fetch the stream before answering Play, as a fast LAN renderer does.
                        let parsed = reqwest::Url::parse(&uri).unwrap();
                        let mut s = std::net::TcpStream::connect((
                            parsed.host_str().unwrap(),
                            parsed.port().unwrap(),
                        ))
                        .unwrap();
                        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                        let _ = write!(s, "GET {} HTTP/1.1\r\nHost: x\r\n\r\n", parsed.path());
                        let mut head = [0u8; 12];
                        let _ = s.read_exact(&mut head);
                    }
                    let inner = if action == "gettransportinfo" {
                        "<CurrentTransportState>STOPPED</CurrentTransportState>"
                    } else {
                        ""
                    };
                    let body = format!(
                        "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\">\
                         <s:Body><u:{action}Response xmlns:u=\"urn:x\">{inner}</u:{action}Response>\
                         </s:Body></s:Envelope>"
                    );
                    let _ = write!(
                        conn,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nConnection: close\r\n\
                         Content-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                });
            }
        });

        let listen: featherplay_speakers::Listen = Arc::new(|| tokio::sync::mpsc::channel(1).1);
        let server = StreamServer::start([127, 0, 0, 1].into(), Format::Wav, listen).unwrap();
        let speaker = renderer(&control);
        let fetches_before = server.fetches();
        let set_again = speaker
            .resume(server.url(), Format::Wav, false)
            .await
            .unwrap();
        assert!(set_again, "a stopped speaker has the stream set again");
        assert_eq!(
            server.fetches(),
            fetches_before + 1,
            "the speaker fetched before Play even returned"
        );
        let mut s = session();
        s.server = Some(server);
        let now = Instant::now();
        s.resumed(set_again, fetches_before, now);
        assert!(
            !s.unfetched(now + FETCH_WITHIN),
            "a fetch during resume satisfies the fetch deadline"
        );
        // Without a fetch, the baseline taken before resume still catches an unfetched stream.
        let fetches_now = s.server.as_ref().unwrap().fetches();
        s.resumed(true, fetches_now, now);
        assert!(s.unfetched(now + FETCH_WITHIN));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_last_sessions_stop_lands_before_the_new_stream() {
        let (control, heard) = speaker_noting(Duration::from_millis(300));
        let speaker = renderer(&control);
        let old = speaker.clone();
        let stopping = crate::task::spawn_boxed(async move {
            let _ = old.stop().await;
        });
        let started = start(&speaker, RemoteOut::new(), Some(stopping)).await;
        assert!(started.is_ok(), "{:?}", started.err());
        assert_eq!(
            *heard.lock().unwrap(),
            ["stop", "stop done", "setavtransporturi", "play"]
        );
    }
}
