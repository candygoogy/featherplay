//! The local API (Settings > Network, off by default): the server in
//! `featherplay_integrations::local_api`, started at launch when it's on and from Settings.
//!
//! - Its token is made on the first start (`Token::generate`, the system's CSPRNG) and kept
//!   in Credential Manager as `SecretKey::LocalApiToken`, never in the settings file and
//!   never in the log. Regenerate replaces it and restarts the server, which closes the
//!   connections made with the old one. The old one doesn't come back: not from a read that
//!   was under way, and not at the next start when the new one can't be stored.
//! - Its controls arrive as `UiCommand`s on the channel the media keys and the tray use.
//! - `push_state` publishes every player state to it; the server decides what's worth a
//!   WebSocket message, so a tick costs a comparison.
//! - The Amuse endpoint (its own switch, off by default) is a second server on Pear's Amuse
//!   port, 9863, with no token and no controls; it gets the same player states.

use std::future::Future;
use std::io;
use std::time::{Duration, SystemTime};

use featherplay_core::model::RepeatMode;
use featherplay_core::tr;
use featherplay_integrations::local_api::{AMUSE_PORT, Amuse, LocalApi, Snapshot, Token};
use featherplay_store::SecretKey;

use super::attempts::{Attempt, Attempts};
use super::outside::Outside;
use super::{Controller, Msg, PlayerState, UiEvent};

/// Where the local API stands, for Settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalApiStatus {
    Off,
    Running {
        port: u16,
    },
    /// It couldn't start; the text says why, for Settings.
    Failed(String),
}

/// The local API's state and its token, and the Amuse endpoint's state, for Settings (the
/// page copies the token; it only ever shows a masked form). `Token`'s `Debug` never shows
/// it.
#[derive(Clone, Debug)]
pub struct LocalApiNotice {
    pub status: LocalApiStatus,
    pub token: Option<Token>,
    pub amuse: LocalApiStatus,
}

#[derive(Default)]
enum TokenRead {
    #[default]
    Idle,
    Pending,
    /// The store appeared before the controller received the answer.
    RetryIfUnsaved,
}

/// The controller's side of the server.
#[derive(Default)]
pub(super) struct ApiServer {
    server: Option<LocalApi>,
    /// Read or made on the first start, kept for the run.
    token: Option<Token>,
    /// The token could not be read from or saved to the credential store yet.
    token_unsaved: bool,
    secret: Attempts,
    /// The token is being read from the credential store, off the loop (a Linux keyring
    /// may ask to be unlocked first); the start follows its answer.
    reading: TokenRead,
    failed: Option<String>,
    amuse: Option<Amuse>,
    amuse_failed: Option<String>,
    /// Counts the Amuse endpoint's starts and stops, so a start that arrives late counts
    /// only if nothing came after it.
    amuse_starts: u32,
}

impl ApiServer {
    /// Ready once what was asked of the store for the token is done.
    pub(super) fn secret_done(&self) -> impl Future<Output = ()> + use<> {
        self.secret.done()
    }
}

impl Controller {
    /// Starts the server on the configured port, or restarts it there; reports to Settings.
    pub(super) fn start_local_api(&mut self) {
        // The old server lets go of its port before the new one binds.
        self.local_api.server = None;
        self.local_api.failed = None;
        let Some(controls) = self.ui.controls.upgrade() else {
            // The window is gone; the app is closing.
            return;
        };
        let Some(token) = self.local_api.token.clone() else {
            if matches!(self.local_api.reading, TokenRead::Idle) {
                self.read_local_api_token(None);
            }
            return;
        };
        let port = self.settings.local_api_port;
        let now = self.api_snapshot();
        match LocalApi::start(port, token, controls, now) {
            Ok(server) => {
                log!("local API on 127.0.0.1:{}", server.port());
                self.local_api.server = Some(server);
            }
            Err(e) => {
                log!("local API on port {port} failed: {e}");
                self.local_api.failed = Some(start_error(port, e.kind()));
            }
        }
        self.report_local_api();
    }

    pub(super) fn stop_local_api(&mut self) {
        if self.local_api.server.take().is_some() {
            log!("local API stopped");
        }
        self.local_api.failed = None;
        self.report_local_api();
    }

    /// Starts the Amuse endpoint on its port (the switch turned on). It first checks that no
    /// other app answers there, which takes up to a few hundred ms, so it starts in a task
    /// and comes back as `Msg::Amuse`; Settings says "Starting…" meanwhile.
    pub(super) fn start_amuse(&mut self) {
        self.local_api.amuse = None;
        self.local_api.amuse_failed = None;
        self.local_api.amuse_starts += 1;
        let start = self.local_api.amuse_starts;
        let now = self.api_snapshot();
        let tx = self.tx.clone();
        crate::task::spawn_detached(async move {
            let result = Amuse::start(AMUSE_PORT, now).await;
            // The controller is gone when this fails: the app is closing.
            let _ = tx.send(Msg::Amuse(start, result));
        });
        self.report_local_api();
    }

    /// The Amuse endpoint started, or couldn't: kept only if it's the latest start and the
    /// switch is still on (an older one is dropped, which stops it).
    pub(super) fn amuse_started(&mut self, start: u32, result: io::Result<Amuse>) {
        if start != self.local_api.amuse_starts || !self.settings.amuse {
            return;
        }
        match result {
            Ok(amuse) => {
                log!("Amuse endpoint on 127.0.0.1:{}", amuse.port());
                // The player may have moved on while it started.
                amuse.publish(self.api_snapshot());
                self.local_api.amuse = Some(amuse);
            }
            Err(e) => {
                log!("Amuse endpoint on port {AMUSE_PORT} failed: {e}");
                self.local_api.amuse_failed = Some(amuse_start_error(e.kind()));
            }
        }
        self.report_local_api();
    }

    pub(super) fn stop_amuse(&mut self) {
        // A start still on its way is dropped when it arrives.
        self.local_api.amuse_starts += 1;
        if self.local_api.amuse.take().is_some() {
            log!("Amuse endpoint stopped");
        }
        self.local_api.amuse_failed = None;
        self.report_local_api();
    }

    /// Re-reads the token when a late credential store appears, unless the user regenerated
    /// one by hand. Keeps the in-memory token if the store has none.
    pub(super) fn reload_local_api_token(&mut self) {
        if !matches!(self.local_api.reading, TokenRead::Idle) {
            self.local_api.reading = TokenRead::RetryIfUnsaved;
        } else if self.local_api.token_unsaved {
            self.read_local_api_token(self.local_api.token.clone());
        }
    }

    fn read_local_api_token(&mut self, fallback: Option<Token>) {
        self.local_api.reading = TokenRead::Pending;
        let attempt = self.local_api.secret.begin();
        let (tx, outside) = (self.tx.clone(), self.account.outside);
        self.local_api.secret.run(move || {
            let token = stored_or_new_token(outside, fallback);
            let _ = tx.send(Msg::LocalApiToken(attempt, token));
        });
    }

    /// The token read or made off the loop: the server starts with it, if still on.
    pub(super) fn local_api_token(&mut self, attempt: &Attempt, token: Option<(Token, bool)>) {
        // Replaced while it was read.
        if !attempt.is_current() {
            return;
        }
        let read = std::mem::take(&mut self.local_api.reading);
        if matches!(read, TokenRead::RetryIfUnsaved) && !matches!(token, Some((_, true))) {
            // Don't start the server with a temporary token in between.
            self.read_local_api_token(token.map(|(token, _)| token));
            return;
        }
        match token {
            Some((token, saved)) => {
                let changed =
                    self.local_api.token.as_ref().map(Token::as_str) != Some(token.as_str());
                self.local_api.token_unsaved = !saved;
                self.local_api.token = Some(token);
                if self.settings.local_api && (changed || self.local_api.server.is_none()) {
                    self.start_local_api();
                } else {
                    self.report_local_api();
                }
            }
            None => {
                self.local_api.failed =
                    Some(tr!("featherplay couldn't make a token for the local API.").into());
                self.report_local_api();
            }
        }
    }

    /// A new token, stored, and the server restarted with it.
    pub(super) fn regenerate_api_token(&mut self) {
        let token = match Token::generate() {
            Ok(t) => t,
            Err(e) => {
                log!("local API: a new token failed: {e}");
                return;
            }
        };
        let attempt = self.local_api.secret.begin();
        // A read still on its way is of the old token.
        self.local_api.reading = TokenRead::Idle;
        self.local_api.token_unsaved = false;
        // Off the loop: a Linux keyring may ask to be unlocked first. The token serves this
        // run either way.
        let (stored, latest) = (token.clone(), attempt.clone());
        let (tx, outside) = (self.tx.clone(), self.account.outside);
        attempt.store(move || {
            let Err(e) = outside.set(SecretKey::LocalApiToken, stored.as_str()) else {
                return;
            };
            log!("local API: saving the new token failed: {e}");
            // Without either, the next start makes a new one.
            let mut old_left = false;
            if let Err(e) = outside.delete(SecretKey::LocalApiToken) {
                log!("local API: deleting the old token failed: {e}");
                old_left = outside.get(SecretKey::LocalApiToken).is_some();
            }
            let _ = tx.send(Msg::LocalApiTokenUnsaved(latest, old_left));
        });
        log!("local API: new token");
        self.local_api.token = Some(token);
        if self.settings.local_api {
            self.start_local_api();
        } else {
            self.report_local_api();
        }
    }

    /// The new token is only this run's, and the old one may still be stored.
    pub(super) fn api_token_unsaved(&self, attempt: &Attempt, old_left: bool) {
        if attempt.is_current() {
            (self.ui.events)(UiEvent::ToastError(if old_left {
                tr!(
                    "The new access token couldn't be saved, so the old one works again after a restart. Regenerate it once more."
                )
            } else {
                tr!("The new access token couldn't be saved. It works until featherplay closes.")
            }));
        }
    }

    /// The port setting changed: a running (or failed) server moves to it.
    pub(super) fn local_api_port_changed(&mut self) {
        if self.settings.local_api {
            self.start_local_api();
        }
    }

    /// Settings opened: report the state, and the token once there is one.
    pub(super) fn report_local_api(&self) {
        let api = &self.local_api;
        (self.ui.events)(UiEvent::LocalApi(LocalApiNotice {
            status: status(
                api.server.as_ref().map(LocalApi::port),
                &api.failed,
                self.settings.local_api,
            ),
            token: api.token.clone(),
            amuse: status(
                api.amuse.as_ref().map(Amuse::port),
                &api.amuse_failed,
                self.settings.amuse,
            ),
        }));
    }

    /// Hands the player's state to the running servers.
    pub(super) fn publish_api(&self, state: &PlayerState) {
        let now = || api_snapshot(state, SystemTime::now());
        match (&self.local_api.server, &self.local_api.amuse) {
            (Some(server), Some(amuse)) => {
                let now = now();
                amuse.publish(now.clone());
                server.publish(now);
            }
            (Some(server), None) => server.publish(now()),
            (None, Some(amuse)) => amuse.publish(now()),
            (None, None) => {}
        }
    }

    fn api_snapshot(&self) -> Snapshot {
        match &self.shown_state {
            Some(state) => api_snapshot(state, SystemTime::now()),
            None => Snapshot::default(),
        }
    }
}

/// The token in Credential Manager, or a new one stored there. When the store can't be read,
/// returns an in-memory token without writing so a saved token is never overwritten.
/// The bool is true when the returned token is in the store.
fn stored_or_new_token(outside: &dyn Outside, fallback: Option<Token>) -> Option<(Token, bool)> {
    let readable = match outside.read(SecretKey::LocalApiToken) {
        Ok(Some(t)) => {
            if let Some(t) = Token::new(t) {
                return Some((t, true));
            }
            true
        }
        Ok(None) => true,
        Err(e) => {
            log!("local API: reading the saved token failed: {e}");
            false
        }
    };
    let token = match fallback {
        Some(t) => t,
        None => match Token::generate() {
            Ok(t) => t,
            Err(e) => {
                log!("local API: making a token failed: {e}");
                return None;
            }
        },
    };
    if !readable {
        return Some((token, false));
    }
    if let Err(e) = outside.set(SecretKey::LocalApiToken, token.as_str()) {
        log!("local API: saving the token failed: {e}");
        return Some((token, false));
    }
    Some((token, true))
}

/// A server's state for Settings: running on `port`, or failed while its switch is on.
fn status(port: Option<u16>, failed: &Option<String>, on: bool) -> LocalApiStatus {
    match (port, failed) {
        (Some(port), _) => LocalApiStatus::Running { port },
        (None, Some(why)) if on => LocalApiStatus::Failed(why.clone()),
        _ => LocalApiStatus::Off,
    }
}

/// What Settings says when the Amuse endpoint can't listen.
pub fn amuse_start_error(kind: std::io::ErrorKind) -> String {
    match kind {
        std::io::ErrorKind::AddrInUse => tr!(
            "Port {} is in use, perhaps by Pear Desktop's Amuse plugin. Close that app, then turn Amuse off and on again.",
            AMUSE_PORT
        ),
        std::io::ErrorKind::PermissionDenied if cfg!(windows) => tr!(
            "Windows keeps port {} for itself, so Amuse can't reach featherplay.",
            AMUSE_PORT
        ),
        std::io::ErrorKind::PermissionDenied => tr!(
            "The system won't let featherplay use port {}, so Amuse can't reach it.",
            AMUSE_PORT
        ),
        _ => tr!(
            "featherplay couldn't listen on port {} for Amuse.",
            AMUSE_PORT
        ),
    }
}

/// What Settings says when the server can't listen.
pub fn start_error(port: u16, kind: std::io::ErrorKind) -> String {
    match kind {
        std::io::ErrorKind::AddrInUse => tr!(
            "Port {} is in use by another app (Pear Desktop's API Server uses 26538 too). Close it or pick another port.",
            port
        ),
        std::io::ErrorKind::PermissionDenied if cfg!(windows) => {
            tr!("Windows keeps port {} for itself. Pick another port.", port)
        }
        std::io::ErrorKind::PermissionDenied => {
            tr!(
                "The system won't let featherplay use port {}. Pick another port.",
                port
            )
        }
        _ => tr!(
            "The local API couldn't listen on port {}. Pick another port.",
            port
        ),
    }
}

/// The repeat mode after `presses` of the repeat button (Off, All, One, then Off), as
/// Pear's `switch-repeat` counts them.
pub fn cycle_repeat(mode: RepeatMode, presses: u8, live: bool) -> RepeatMode {
    (0..presses).fold(mode, |m, _| m.next_for(live))
}

/// Where a skip of `by` from `position` lands: not before the start, nor past the end of a
/// track whose length is known.
pub fn skip(position: Duration, length: Option<Duration>, by: Duration, forward: bool) -> Duration {
    if forward {
        let to = position.saturating_add(by);
        length.map_or(to, |end| to.min(end))
    } else {
        position.saturating_sub(by)
    }
}

/// The server's view of the window's player state, read at `read_at`.
pub fn api_snapshot(state: &PlayerState, read_at: SystemTime) -> Snapshot {
    let volume = if state.volume.is_finite() {
        (state.volume.clamp(0.0, 1.0) * 100.0).round() as u8
    } else {
        0
    };
    Snapshot {
        track: state.current.clone(),
        playing: state.playing,
        audible: state.audible,
        position: state.position,
        read_at,
        speed: state.speed,
        volume,
        shuffle: state.shuffle,
        repeat: state.repeat,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_presses_go_round() {
        assert_eq!(cycle_repeat(RepeatMode::Off, 0, false), RepeatMode::Off);
        assert_eq!(cycle_repeat(RepeatMode::Off, 1, false), RepeatMode::All);
        assert_eq!(cycle_repeat(RepeatMode::Off, 2, false), RepeatMode::One);
        assert_eq!(cycle_repeat(RepeatMode::One, 1, false), RepeatMode::Off);
        assert_eq!(cycle_repeat(RepeatMode::All, 3, false), RepeatMode::All);
        assert_eq!(cycle_repeat(RepeatMode::All, 1, true), RepeatMode::Off);
        assert_eq!(cycle_repeat(RepeatMode::One, 2, true), RepeatMode::Off);
    }

    #[test]
    fn skips_stay_within_the_track() {
        let s = Duration::from_secs;
        assert_eq!(skip(s(5), Some(s(100)), s(10), false), s(0));
        assert_eq!(skip(s(50), Some(s(100)), s(10), false), s(40));
        assert_eq!(skip(s(95), Some(s(100)), s(10), true), s(100));
        assert_eq!(skip(s(95), None, s(10), true), s(105));
    }

    fn state() -> PlayerState {
        PlayerState {
            format: None,
            current: None,
            upcoming: Vec::new().into(),
            playing: true,
            audible: false,
            loading: true,
            position: Duration::from_secs(3),
            shuffle: true,
            repeat: RepeatMode::All,
            radio: false,
            volume: 0.456,
            volume_asked: 0,
            queue: Default::default(),
            speed: 1.0,
            crossfade: None,
        }
    }

    #[test]
    fn the_snapshot_takes_the_players_state() {
        let at = SystemTime::now();
        let s = api_snapshot(&state(), at);
        assert_eq!(s.volume, 46);
        assert!(s.playing && !s.audible && s.shuffle);
        assert_eq!(s.repeat, RepeatMode::All);
        assert_eq!((s.position, s.read_at), (Duration::from_secs(3), at));

        // A volume out of range reads as silence or full.
        let mut st = state();
        st.volume = f32::NAN;
        assert_eq!(api_snapshot(&st, at).volume, 0, "not a number");
        st.volume = 2.0;
        assert_eq!(api_snapshot(&st, at).volume, 100, "over full");
    }

    #[test]
    fn a_taken_port_says_so() {
        let text = start_error(26538, std::io::ErrorKind::AddrInUse);
        assert!(text.starts_with("Port 26538 is in use"), "{text}");
        let text = start_error(5000, std::io::ErrorKind::PermissionDenied);
        if cfg!(windows) {
            assert!(text.contains("Windows keeps port 5000"), "{text}");
        } else {
            assert!(
                text.contains("port 5000") && !text.contains("Windows"),
                "{text}"
            );
        }
    }

    #[test]
    fn a_taken_amuse_port_says_so() {
        let text = amuse_start_error(std::io::ErrorKind::AddrInUse);
        assert!(text.starts_with("Port 9863 is in use"), "{text}");
        assert!(text.contains("Amuse plugin"), "{text}");
    }
}
