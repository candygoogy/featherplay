//! The engine thread itself: `Engine` and the voices it holds (the module docs of
//! `engine`).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use featherplay_core::failure::{FailKind, Failure};
use featherplay_core::sync::LockExt;

use super::{AudioRuntime, EventSink, FirstSound, Msg, Start, Status};
use crate::devices::{self, OpenError, Output, is_device_lost, may_be_switched};
use crate::glitches::Counts;
use crate::head::{self, HeadCache};
use crate::voice::{self, Controls, DECLICK, Fade, VoiceShared};
use crate::{AudioEvent, StreamSource};

/// How long the ring must stay empty before `Buffering(true)` goes out. Shorter gaps (a seek
/// within downloaded data) would only make the UI flicker.
const BUFFERING_DELAY: Duration = Duration::from_millis(150);
/// How long a paused output keeps running before its stream stops: enough to play out the
/// device buffer as silence, so a resume never replays audio from before the pause.
#[cfg(not(test))]
const STOP_AFTER: Duration = Duration::from_secs(1);
#[cfg(test)]
const STOP_AFTER: Duration = Duration::from_millis(200);
/// An output stopped this long may have let its device go idle (it did after 8-15 s,
/// 2026-11-10), so `wake()` starts it ahead of a play. Stopped for less, a play starts it
/// at once anyway.
#[cfg(not(test))]
const WAKE_AFTER: Duration = Duration::from_secs(5);
#[cfg(test)]
const WAKE_AFTER: Duration = Duration::from_millis(120);
/// Whether an output stopped for `WAKE_AFTER` or more is opened afresh rather than started
/// again. On Linux, ALSA's stream through PulseAudio, paused that long, took 5-11 s to give
/// its first callback when resumed (WSLg, 2026-11-12), where a new one starts in ~30 ms.
const REOPEN_IDLE: bool = cfg!(target_os = "linux");
/// Tracks fading out at once at most: a third (skips in a row, each fading) stops the
/// oldest, which is the quietest.
const MAX_FADING: usize = 2;
/// An output lost this soon after it opened counts toward `MAX_QUICK_LOSSES`.
const QUICK_LOSS: Duration = Duration::from_secs(2);
/// After this many outputs in a row lost within `QUICK_LOSS` of opening, a lost output isn't
/// reopened: it pauses, and the next play opens one, so a device that fails each new stream
/// at once doesn't loop.
const MAX_QUICK_LOSSES: u32 = 3;
/// How long ALSA may wait for the sound server's first timing reply. It comes within a few
/// milliseconds, and later on a busy machine.
#[cfg(target_os = "linux")]
const ALSA_START: Duration = Duration::from_millis(500);
/// URLs `silences_known` remembers: the current track, the next, and a skip or two.
const KNOWN: usize = 4;

struct Voice {
    shared: Arc<VoiceShared>,
    /// The decoder has opened the stream and the mixer may start taking audio.
    ready: bool,
    /// Attach to the mixer only after this load seek finished, so no audio from before
    /// `start_at` is heard.
    attach_after: Option<u64>,
    /// When it was loaded (or crossfaded to), until its first sound is logged.
    loaded: Option<Instant>,
    /// Its download's refusal was told ahead (`AudioEvent::RefusedAhead`).
    refusal_told: bool,
    prefetch: bool,
    /// Its failure was told (`AudioEvent::Refused` or `Error`): a later one of the same
    /// voice (a failed seek's, then the decoder's at the end of its bytes) is not.
    failure_told: bool,
}

pub(super) struct Engine {
    tx: Sender<Msg>,
    controls: Arc<Controls>,
    status: Arc<Mutex<Status>>,
    rt: AudioRuntime,
    /// Made again when "Look up YouTube directly" changes, so no connection kept from the
    /// old route is taken again (`featherplay_proxy::Fresh`).
    http: featherplay_proxy::Fresh,
    tmp_dir: PathBuf,
    heads: HeadCache,
    /// The connection being opened ahead of a stream (`AudioEngine::connect`), if any.
    connecting: Option<tokio::task::JoinHandle<()>>,
    sink: Option<Output>,
    sink_gen: u64,
    #[cfg(target_os = "linux")]
    checking_default: bool,
    /// When the output last opened (`open_output`).
    sink_opened: Instant,
    /// The output that was in use before the default changed, and when to look whether it's
    /// still there (`LOOK_AGAIN`, `output_lost`).
    switched: Option<(Instant, String)>,
    /// Outputs lost in a row within `QUICK_LOSS` of opening (`output_lost`).
    quick_losses: u32,
    /// Recheck the first ALSA error even if the worker never calls back again.
    #[cfg(target_os = "linux")]
    alsa_start: Option<(Instant, Arc<AtomicBool>, rodio::cpal::Error)>,
    pub(super) device: Option<String>,
    /// The speaker on the network that plays instead of a device, if any (`play_to`).
    remote: Option<crate::RemoteOut>,
    current: Option<Voice>,
    preloaded: Option<Voice>,
    /// The URL of the preload to follow the current track with no gap (`join_next`).
    join: Option<Arc<str>>,
    /// Tracks fading out after a crossfade, oldest first; `MAX_FADING` at most.
    fading: Vec<Voice>,
    /// A preload asked for during a fade, started once the fade is over, so a fade never
    /// holds a third ring.
    deferred_preload: Option<(StreamSource, bool)>,
    next_voice: u64,
    /// The load or crossfade being played. Seeks and gapless joins keep its number.
    load_seq: u64,
    /// The load or settled seek whose end the current voice can report.
    position_seq: u64,
    /// The newest seek received here. A later one may still be in the channel.
    last_seek_seq: u64,
    on_event: Option<EventSink>,
    subscribers: Vec<Sender<AudioEvent>>,
    /// When the current voice's ring ran dry, until `Buffering(true)` is sent.
    starved_since: Option<Instant>,
    buffering_shown: bool,
    /// When the output stream stops, set by `Msg::Paused` and cleared by `play()`.
    stop_at: Option<Instant>,
    /// The latest `play()`: a track loaded while paused counts its first sound from there.
    played: Option<Instant>,
    /// The glitch counters at the last report.
    reported: Counts,
    /// The URLs `silences_known` was told last (and their music end, if known), newest last;
    /// `KNOWN` at most.
    known: VecDeque<(String, Option<Duration>)>,
    /// Tests: a null output instead of a device, there while the flag is set. `None` opens
    /// the real devices.
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    null: Option<Arc<AtomicBool>>,
}

impl Engine {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        tx: Sender<Msg>,
        controls: Arc<Controls>,
        status: Arc<Mutex<Status>>,
        tmp_dir: PathBuf,
        null: Option<Arc<AtomicBool>>,
        read_timeout: Duration,
        runtime: Option<tokio::runtime::Handle>,
        on_event: Option<EventSink>,
    ) -> Result<Self, String> {
        let rt = match runtime {
            Some(handle) => AudioRuntime::Borrowed(handle),
            None => {
                let owned = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .thread_name("featherplay-audio-net")
                    .enable_all()
                    .build()
                    .map_err(|e| format!("audio runtime: {e}"))?;
                AudioRuntime::Owned(Arc::new(owned))
            }
        };
        // With no client to be had, the engine still starts: a stream fails as with no
        // network, and local files play.
        let http =
            featherplay_proxy::Fresh::or_offline(move || crate::http::stream_client(read_timeout));
        Ok(Engine {
            tx,
            controls,
            status,
            rt,
            http,
            tmp_dir,
            heads: HeadCache::default(),
            connecting: None,
            sink: None,
            sink_gen: 0,
            #[cfg(target_os = "linux")]
            checking_default: false,
            sink_opened: Instant::now(),
            quick_losses: 0,
            #[cfg(target_os = "linux")]
            alsa_start: None,
            device: None,
            remote: None,
            current: None,
            preloaded: None,
            join: None,
            fading: Vec::new(),
            deferred_preload: None,
            next_voice: 0,
            load_seq: 0,
            position_seq: 0,
            last_seek_seq: 0,
            on_event,
            subscribers: Vec::new(),
            starved_since: None,
            buffering_shown: false,
            stop_at: None,
            switched: None,
            played: None,
            reported: Counts::default(),
            known: VecDeque::new(),
            null,
        })
    }

    pub(super) fn run(&mut self, rx: Receiver<Msg>) {
        loop {
            let deadline = self
                .starved_since
                .filter(|_| !self.buffering_shown)
                .map(|t| t + BUFFERING_DELAY);
            let look = self.switched.as_ref().map(|(at, _)| *at);
            let wake = [
                deadline,
                self.stop_at,
                look,
                #[cfg(target_os = "linux")]
                self.alsa_start.as_ref().map(|(at, ..)| *at),
            ]
            .into_iter()
            .flatten()
            .min();
            let msg = match wake {
                Some(d) => match rx.recv_timeout(d.saturating_duration_since(Instant::now())) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => break,
                },
            };
            match msg {
                Some(Msg::Shutdown) => break,
                Some(m) => {
                    self.handle(m);
                    self.link();
                    #[cfg(test)]
                    {
                        self.status.lock_or_recover().preloaded =
                            self.preloaded.as_ref().map(|p| p.shared.clone());
                    }
                }
                None => {}
            }
            if let Some(d) = deadline
                && Instant::now() >= d
                && !self.buffering_shown
                && self.current.as_ref().is_some_and(|v| v.shared.is_starved())
            {
                self.buffering_shown = true;
                self.emit(AudioEvent::Buffering(true));
            }
            #[cfg(target_os = "linux")]
            self.check_alsa_start(Instant::now());
            if let Some((_, name)) = self.switched.take_if(|(at, _)| Instant::now() >= *at) {
                let switched = self.is_there(&name);
                self.tell_lost(if switched {
                    AudioEvent::OutputSwitched
                } else {
                    AudioEvent::DeviceLost
                });
            }
            if self.stop_at.is_some_and(|t| Instant::now() >= t) {
                self.stop_at = None;
                if self.controls.paused.load(Ordering::SeqCst) {
                    self.stop_output();
                }
            }
        }
        for v in [self.current.take(), self.preloaded.take()]
            .into_iter()
            .flatten()
            .chain(self.fading.drain(..))
        {
            v.shared.stop();
        }
        let mut status = self.status.lock_or_recover();
        status.current = None;
        #[cfg(test)]
        {
            status.preloaded = None;
        }
        drop(status);
        if let Some(c) = self.connecting.take() {
            c.abort();
        }
        self.sink = None;
    }

    #[cfg(target_os = "linux")]
    fn check_alsa_start(&mut self, now: Instant) {
        if let Some((_, started, e)) = self.alsa_start.take_if(|(at, ..)| now >= *at)
            && !started.load(Ordering::Relaxed)
            && self.sink.is_some()
        {
            log::warn!("audio: the output's stream failed: {e}");
            self.output_lost(false);
        }
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Live { voice, state } => {
                if self.is_current(voice) {
                    self.emit(AudioEvent::Live(state));
                }
            }
            Msg::Load {
                src,
                start,
                seq,
                episode,
            } => self.load(src, start, seq, episode),
            Msg::Preload { src, episode } => {
                if !self.fading.is_empty() {
                    self.deferred_preload = Some((src, episode));
                } else {
                    self.preload(src, episode);
                }
            }
            Msg::JoinNext(url) => self.join = url,
            Msg::FadeOut(fade) => {
                if let Some(old) = self.take_current() {
                    self.clear_buffering();
                    self.status.lock_or_recover().current = None;
                    self.fade_away(old, fade);
                }
            }
            Msg::Prefetch(url) => {
                // A voice for the URL is downloading it already.
                let playing = [&self.current, &self.preloaded]
                    .into_iter()
                    .flatten()
                    .chain(&self.fading)
                    .any(|v| v.shared.url == url);
                if !playing {
                    let tx = self.tx.clone();
                    let refused = move |url| {
                        // Fails only if the engine thread is gone.
                        let _ = tx.send(Msg::HeadRefused(url));
                    };
                    head::prefetch(
                        &self.heads,
                        self.rt.handle(),
                        &self.http.client(),
                        url,
                        refused,
                    );
                }
            }
            Msg::ClearHeadCache => self.heads.clear(),
            Msg::Connect(url) => {
                // One at a time: a second one beside it would open a second connection.
                if self.connecting.as_ref().is_some_and(|c| !c.is_finished()) {
                    return;
                }
                let client = self.http.client();
                self.connecting = Some(crate::task::spawn_boxed(self.rt.handle(), async move {
                    let t = Instant::now();
                    match crate::http::connect(&client, &url).await {
                        Ok(()) => log::info!(
                            "audio: connected ahead of the stream in {} ms",
                            t.elapsed().as_millis()
                        ),
                        Err(e) => log::info!("audio: no connection ahead of the stream: {e}"),
                    }
                }));
            }
            // Told like a refused preload: the app resolves the stream again.
            Msg::HeadRefused(url) => self.emit(AudioEvent::PreloadRefused { url, at_byte: 0 }),
            Msg::SilencesKnown(url, music_end) => {
                for v in [&self.current, &self.preloaded].into_iter().flatten() {
                    if v.shared.url == url {
                        v.shared.silences_known();
                        if let Some(end) = music_end {
                            v.shared.set_music_end(end);
                        }
                    }
                }
                self.known.retain(|(u, _)| *u != url);
                if self.known.len() >= KNOWN {
                    self.known.pop_front();
                }
                self.known.push_back((url, music_end));
            }
            Msg::Silences { voice } => {
                if self.is_current(voice) {
                    self.tell_silences();
                }
            }
            Msg::Seek { to, seq } => {
                if !self.fading.is_empty() {
                    // A seek ends the fade: the old track goes, the new one comes up.
                    self.end_fades();
                    if let Some(v) = &self.current {
                        v.shared.fade(Fade::In, DECLICK);
                    }
                }
                match &mut self.current {
                    Some(v) if v.shared.station => self.settle(seq),
                    Some(v) => {
                        self.last_seek_seq = seq;
                        // This seek replaces an unfinished load seek; attach after it instead.
                        if v.attach_after.is_some() {
                            v.attach_after = Some(seq);
                        }
                        v.shared.request_seek(to, seq);
                    }
                    None => self.settle(seq),
                }
            }
            Msg::PrepareOutput => {
                // A missing or broken device shouldn't block startup. Play
                // tries the selected device again and reports any error.
                if self.sink_gen == 0 {
                    let _ = self.open_output(self.device.clone());
                }
            }
            Msg::RefreshOutput => self.refresh_output(),
            #[cfg(target_os = "linux")]
            Msg::DefaultChecked(generation, identity) => {
                self.checking_default = false;
                if generation == self.sink_gen {
                    let (key, name) = identity
                        .unwrap_or_else(|| (String::new(), "Default Audio Device".to_owned()));
                    self.default_changed(key, name);
                }
            }
            #[cfg(any(test, feature = "test-support"))]
            Msg::SimulateOutputLost => {
                if self.sink.is_some() {
                    self.output_lost(false);
                }
            }
            Msg::SetDevice(name) => match self.open_output(name) {
                Ok(()) => {}
                Err(OpenError::NoDevice) => {
                    self.controls.paused.store(true, Ordering::SeqCst);
                    if self.sink.is_none() {
                        self.controls.bus.clear_local_output(false);
                        self.publish_active_output(crate::ActiveOutput::None);
                    }
                    self.emit(AudioEvent::NoDevice);
                }
                // The old output, if any, is still there; the app pauses and says so.
                Err(e) => self.emit(AudioEvent::OutputFailed(e.to_string())),
            },
            Msg::Remote { out, lost } => {
                self.remote = out;
                // The old output's mix is let go of before the new one opens.
                self.sink = None;
                if lost {
                    self.output_lost(false);
                    return;
                }
                if let Err(e) = self.open_output(self.device.clone()) {
                    self.controls.paused.store(true, Ordering::SeqCst);
                    self.controls.bus.clear_local_output(false);
                    self.publish_active_output(crate::ActiveOutput::None);
                    self.emit(match e {
                        OpenError::NoDevice => AudioEvent::NoDevice,
                        _ => AudioEvent::OutputFailed(e.to_string()),
                    });
                }
            }
            // Not known yet whether the output was unplugged: nothing plays on the new one. The
            // app hears of it in a moment, and plays on if it was only switched.
            Msg::EnsureOutput if self.switched.is_some() => {
                self.controls.paused.store(true, Ordering::SeqCst);
            }
            Msg::EnsureOutput => {
                self.stop_at = None;
                self.played = Some(Instant::now());
                let reopen = REOPEN_IDLE && self.stopped_long();
                let started = !reopen
                    && self
                        .sink
                        .as_mut()
                        .is_some_and(|s| s.set_playing(true).is_ok());
                if started {
                    return;
                }
                match self.open_output(self.device.clone()) {
                    Ok(()) => {}
                    Err(OpenError::NoDevice) => {
                        // Nothing to hear it on, so it doesn't play on silently.
                        self.controls.paused.store(true, Ordering::SeqCst);
                        self.emit(AudioEvent::NoDevice);
                    }
                    Err(e) => {
                        // A new one wouldn't open: the old one, late, is better than none.
                        let resumed = reopen
                            && self
                                .sink
                                .as_mut()
                                .is_some_and(|s| s.set_playing(true).is_ok());
                        if !resumed {
                            self.controls.paused.store(true, Ordering::SeqCst);
                            self.emit(AudioEvent::OutputFailed(e.to_string()));
                        }
                    }
                }
            }
            Msg::Stretch => {
                let voices = [&self.current, &self.preloaded].into_iter().flatten();
                for v in voices.chain(&self.fading) {
                    v.shared.offer_stretch();
                }
            }
            Msg::ResetPreload(keep) => self.reset_preload(&keep),
            Msg::Paused => {
                if let Some(v) = self.current.take_if(|v| v.shared.station) {
                    v.shared.stop();
                    self.status.lock_or_recover().current = None;
                    self.clear_buffering();
                }
                self.report_glitches();
                self.stop_at
                    .get_or_insert_with(|| Instant::now() + STOP_AFTER);
            }
            Msg::Wake => {
                // A speaker on the network has no device to wake; started early, the remote
                // output would only queue silence ahead of the music.
                if self.remote.is_some() {
                    return;
                }
                let idle = self.stopped_long();
                let paused = self.controls.paused.load(Ordering::SeqCst);
                if REOPEN_IDLE {
                    // A new stream, stopped while paused, starts at once on the play.
                    if idle && paused {
                        let _ = self.open_output(self.device.clone());
                    }
                } else if paused
                    && let Some(sink) = &mut self.sink
                    && (idle || sink.unused())
                    && sink.set_playing(true).is_ok()
                {
                    self.stop_at = Some(Instant::now() + STOP_AFTER);
                }
            }
            Msg::Subscribe(tx) => self.subscribers.push(tx),
            Msg::Shutdown => {}
            Msg::Retired(source) => drop(source),
            Msg::Ready { voice } => {
                for v in [&mut self.current, &mut self.preloaded]
                    .into_iter()
                    .flatten()
                {
                    if v.shared.id == voice {
                        v.ready = true;
                    }
                }
                if self.is_current(voice) {
                    self.attach_current(None);
                }
            }
            Msg::SeekDone { voice, seq, error } => {
                if !self.is_current(voice) {
                    return;
                }
                if let Some(e) = error {
                    // The voice didn't get there: it isn't attached where it is (a load
                    // seek's would play the track from its start).
                    self.current_failed(e, Some(seq));
                    return;
                }
                self.position_seq = seq;
                self.settle(seq);
                // `is_current` held above; a let-else rather than a panic on the engine
                // thread, which would silence playback for good.
                let Some(v) = self.current.as_mut() else {
                    return;
                };
                let after_load = v.attach_after == Some(seq);
                if after_load {
                    v.attach_after = None;
                }
                // A seek after the end revives the voice; its old source left the mixer.
                if after_load || v.shared.take_ended() {
                    self.attach_current(None);
                }
            }
            Msg::VoiceError { voice, msg } => {
                if self.drop_fading(voice) {
                    return;
                }
                if self.is_current(voice) {
                    self.current_failed(msg, None);
                } else if let Some(p) = self.preloaded.take_if(|p| p.shared.id == voice) {
                    // Report an expired address now so the app can replace it.
                    // A rate limit waits until the incoming song is current.
                    if let Some(at_byte) = crate::http::refused_at(&msg.detail) {
                        self.emit(AudioEvent::PreloadRefused {
                            url: p.shared.url.clone(),
                            at_byte,
                        });
                    } else if msg.kind == FailKind::RateLimited {
                        self.heads.remember_limit(p.shared.url.clone(), msg);
                    }
                }
            }
            Msg::Refused {
                voice,
                at_byte,
                backup,
            } => self.refused(voice, at_byte, backup),
            Msg::PlayingHls { voice } => self.playing_hls(voice),
            Msg::Started { voice } => {
                if self.is_current(voice) {
                    self.log_first_sound();
                    self.emit(AudioEvent::Started);
                }
            }
            Msg::Skipped { voice } => {
                if self.is_current(voice) {
                    self.emit(AudioEvent::Skipped);
                }
            }
            Msg::Ended { voice, seek_seq } => {
                if let Some(v) = self.current.as_ref().filter(|v| v.shared.id == voice) {
                    // SeekDone may have revived the same voice between the
                    // mixer's last seek check and the posting of this end.
                    if v.shared.seek_seq() != seek_seq {
                        return;
                    }
                    self.clear_buffering();
                    self.report_glitches();
                    self.emit(AudioEvent::Ended);
                } else {
                    // A fading track's stream ran out before its fade did.
                    self.drop_fading(voice);
                }
            }
            Msg::Joined {
                from,
                to,
                seek_seq,
                from_source,
            } => self.joined(from, to, seek_seq, from_source),
            Msg::FadedOut { voice } => {
                self.drop_fading(voice);
            }
            Msg::Starved { voice, on } => {
                if !self.is_current(voice) {
                    return;
                }
                if on {
                    self.starved_since.get_or_insert_with(Instant::now);
                } else {
                    self.clear_buffering();
                }
            }
            #[cfg(target_os = "linux")]
            Msg::AlsaStarting {
                sink,
                started,
                error,
            } => {
                if sink == self.sink_gen && self.sink.is_some() && !started.load(Ordering::Relaxed)
                {
                    self.alsa_start = Some((Instant::now() + ALSA_START, started, error));
                }
            }
            Msg::DeviceError {
                sink,
                lost,
                may_switch,
            } => {
                if !lost || sink != self.sink_gen || self.sink.is_none() {
                    return;
                }
                self.output_lost(may_switch);
            }
            #[cfg(test)]
            Msg::FailOutput(kind, name) => {
                if let Some(sink) = &mut self.sink
                    && is_device_lost(&kind.into())
                {
                    sink.name_for_test(name);
                    self.output_lost(may_be_switched(&kind.into()));
                }
            }
        }
    }

    fn refresh_output(&mut self) {
        let Some(sink) = &self.sink else { return };
        let crate::ActiveOutput::Local { fallback, .. } = sink.active_output() else {
            return;
        };
        if self.device.is_some() && !fallback {
            return;
        }
        #[cfg(any(test, feature = "test-support"))]
        if self.null.is_some() {
            let identity = self
                .controls
                .test_outputs
                .lock_or_recover()
                .as_ref()
                .map(|outputs| outputs.default.clone());
            if let Some((key, name)) = identity {
                self.default_changed(key, name);
            }
            return;
        }
        #[cfg(target_os = "linux")]
        if !self.checking_default {
            self.checking_default = true;
            let tx = self.tx.clone();
            let generation = self.sink_gen;
            self.rt.handle().spawn_blocking(move || {
                let _ = tx.send(Msg::DefaultChecked(
                    generation,
                    devices::current_default_identity(),
                ));
            });
        }
        #[cfg(not(target_os = "linux"))]
        if cfg!(target_os = "macos") {
            let (key, name) = devices::current_default_identity()
                .unwrap_or_else(|| (String::new(), "Default Audio Device".to_owned()));
            self.default_changed(key, name);
        } else if let Some((key, _)) = devices::current_default_identity()
            && sink.active_output().local_key() != Some(key.as_str())
        {
            let _ = self.open_output(self.device.clone());
        }
    }

    fn default_changed(&mut self, key: String, name: String) {
        let Some(sink) = &mut self.sink else { return };
        if sink.update_local_identity(key.clone(), name) {
            let active = sink.active_output().clone();
            if let crate::ActiveOutput::Local { sample_rate, .. } = active {
                self.controls
                    .bus
                    .commit_local_output(Some(key), sample_rate, true);
            }
            self.publish_active_output(active);
        }
    }

    /// The open output went away (unplugged, or on Windows the system default it followed
    /// changed), or its stream failed. It's reopened: the same device if it's back, else the
    /// default one. Off "keep playing", the reopened output stays stopped and the app is told
    /// (`DeviceLost`) so it shows a pause, unless the same device came straight back: then
    /// only its stream failed (one ALSA stream on ARM did as it opened) and nothing moved to
    /// other speakers, so it carries on as "keep playing" does. On, the reopened output
    /// carries on as the engine was: playing from where it was, as a `set_device` does, or
    /// still paused (a song loading or a pause the user chose), and the app isn't told; with
    /// nothing to reopen it pauses and tells after all. Not telling a loading song matters:
    /// `DeviceLost` cancels its play intent. When the default changed (`may_switch`), the app is
    /// told a moment later: an output that's still there then was only switched
    /// (`OutputSwitched`). An unplugged one may be listed a little longer, and its music must not
    /// go on through the speakers.
    fn output_lost(&mut self, may_switch: bool) {
        let keep = self
            .controls
            .keep_playing_on_output_device_change
            .load(Ordering::Relaxed);
        let before = self
            .sink
            .as_ref()
            .and_then(Output::device)
            .map(str::to_owned);
        self.quick_losses = if self.sink_opened.elapsed() < QUICK_LOSS {
            self.quick_losses + 1
        } else {
            1
        };
        self.sink = None;
        self.end_fades();
        if self.quick_losses >= MAX_QUICK_LOSSES {
            log::warn!("audio: output lost {MAX_QUICK_LOSSES} times in a row as it opened");
        } else {
            // Gate the replacement itself. A temporary pause here and a later
            // restore would overwrite a user pause or load during a slow reopen.
            let resume = |after: Option<&str>| carries_on(keep, before.as_deref(), after);
            match self.replace_output(self.device.clone(), &resume) {
                Ok(true) => {
                    log::info!("audio: output lost, carrying on");
                    return;
                }
                Ok(false) => {
                    if may_switch && let Some(name) = before {
                        // Changed once more meanwhile: the first one is what counts.
                        let name = self.switched.take().map_or(name, |(_, first)| first);
                        self.switched = Some((Instant::now() + LOOK_AGAIN, name));
                        self.controls.paused.store(true, Ordering::SeqCst);
                        return;
                    }
                }
                Err(e) => log::warn!("audio: couldn't restart the output: {e}"),
            }
        }
        if self.sink.is_none() {
            self.controls.bus.clear_local_output(false);
            self.publish_active_output(crate::ActiveOutput::None);
        }
        self.tell_lost(AudioEvent::DeviceLost);
    }

    fn tell_lost(&mut self, event: AudioEvent) {
        self.switched = None;
        log::info!("audio: output lost, paused ({event:?})");
        self.controls.paused.store(true, Ordering::SeqCst);
        self.emit(event);
    }

    fn is_there(&self, name: &str) -> bool {
        // A test's outputs aren't the PC's.
        #[cfg(any(test, feature = "test-support"))]
        if self.null.is_some() {
            return name == super::STAYS;
        }
        devices::is_there(name)
    }

    fn load(&mut self, src: voice::Source, start: Start, seq: u64, episode: bool) {
        self.load_seq = seq;
        self.position_seq = seq;
        if src.song().is_none() {
            self.reset_preload(&[]);
        }
        self.clear_buffering();
        let mut overlap = None;
        match start {
            Start::At(_) => {
                if let Some(old) = self.take_current() {
                    old.shared.stop();
                }
                self.end_fades();
            }
            Start::Crossfade(fade) => {
                if let Some(old) = self.take_current() {
                    overlap = Some(old.shared.clone());
                    self.fade_away(old, fade);
                }
                // A preload waiting for the fade to end may be this very track.
                self.deferred_preload
                    .take_if(|(d, _)| src.song().is_some_and(|s| d.url == s.url));
            }
        }
        let mut voice = self
            .preloaded
            .take_if(|p| src.song().is_some_and(|s| p.shared.url == s.url))
            .unwrap_or_else(|| self.spawn_voice(src));
        voice.shared.set_episode(episode);
        voice.loaded = Some(Instant::now());
        match start {
            Start::At(at) if !at.is_zero() => {
                voice.shared.ramp_in_first();
                voice.attach_after = Some(seq);
                voice.shared.request_seek(at, seq);
            }
            Start::At(_) => self.settle(seq),
            Start::Crossfade(fade) => {
                voice.shared.start_silent();
                voice.shared.fade(Fade::In, fade);
                self.settle(seq);
            }
        }
        {
            let mut status = self.status.lock_or_recover();
            status.load_seq = seq;
            status.current = Some(voice.shared.clone());
        }
        self.current = Some(voice);
        self.attach_current(overlap.as_deref());
        self.tell_silences();
    }

    fn reset_preload(&mut self, keep: &[String]) {
        self.deferred_preload
            .take_if(|(src, _)| !keep.contains(&src.url));
        if let Some(old) = self.preloaded.take_if(|v| !keep.contains(&v.shared.url)) {
            old.shared.stop();
        }
    }

    fn preload(&mut self, src: StreamSource, episode: bool) {
        if let Some(p) = &self.preloaded
            && p.shared.url == src.url
        {
            p.shared.set_episode(episode);
            return;
        }
        if let Some(old) = self.preloaded.take() {
            old.shared.stop();
        }
        if !self.heads.limited(&src.url) {
            let voice = self.spawn_voice(voice::Source::Song(src));
            voice.shared.set_episode(episode);
            self.preloaded = Some(voice);
        }
    }

    /// Takes the current voice, which no longer goes on into another at its end.
    fn take_current(&mut self) -> Option<Voice> {
        let v = self.current.take()?;
        v.shared.set_next(None);
        Some(v)
    }

    /// Points the current voice at the one to go on into at its end with no gap: the
    /// preloaded one, if it's the one `join_next` named. After every message, so a new
    /// current track, preload or wish is followed.
    fn link(&self) {
        let Some(v) = &self.current else { return };
        let next = self
            .preloaded
            .as_ref()
            // A gapless join must wait for the same initial buffer as an ordinary start.
            .filter(|p| !cfg!(target_os = "linux") || p.ready)
            .filter(|p| p.shared.is_episode() == v.shared.is_episode())
            .filter(|p| self.join.as_deref() == Some(p.shared.url.as_str()))
            .map(|p| p.shared.clone());
        v.shared.set_next(next);
    }

    /// The current voice `from` played to its end and its source went on into `to`, the
    /// preloaded one: that one becomes current, as if loaded and played.
    fn joined(&mut self, from: u64, to: u64, seek_seq: u64, from_source: u64) {
        let next = self.preloaded.take_if(|p| p.shared.id == to);
        if !self.is_current(from) {
            // A load or a crossfade came as it ended: the source going on into `to` ends,
            // unless that's what was loaded.
            if let Some(n) = next {
                n.shared.stop();
            }
            return;
        }
        let Some(mut next) = next else {
            // The mixer left the current voice, but its destination was replaced.
            // A seek already published to the ring needs a fresh source now. For
            // a seek still to come, let SeekDone attach it as after a normal end.
            let Some(v) = &self.current else { return };
            if v.shared.seek_seq() != seek_seq {
                self.attach_current(None);
                return;
            }
            v.shared.mark_ended();
            self.clear_buffering();
            self.report_glitches();
            self.emit(AudioEvent::Ended);
            return;
        };
        self.clear_buffering();
        self.report_glitches();
        // The app keeps its start in memory (`prefetch`), as after a load.
        let Some(old) = self.take_current() else {
            return;
        };
        let replaced = !old.shared.attached(from_source);
        old.shared.stop();
        self.join = None;
        // It has its format, as the source went on into it, if `Ready` is still on its way.
        next.ready = true;
        {
            let mut s = self.status.lock_or_recover();
            // A seek of the track left was too late. Its SeekDone will be
            // ignored, so settle it here. Leave any later command pending.
            self.position_seq = self.position_seq.max(self.last_seek_seq);
            s.pending.take_if(|(seq, _)| *seq <= self.position_seq);
            s.current = Some(next.shared.clone());
        }
        self.current = Some(next);
        // A new output got the outgoing voice while the join was on its way.
        // Only the old mixer followed the join, so give the new one its source.
        if replaced {
            self.attach_current(None);
        }
        self.emit(AudioEvent::Joined);
        self.tell_silences();
    }

    /// The current voice's silences, once, when its scan has found them (a preloaded
    /// voice's may have before it became current).
    fn tell_silences(&mut self) {
        let Some(v) = &self.current else { return };
        if let Some(silences) = v.shared.take_silences() {
            let ev = AudioEvent::Silences {
                url: v.shared.url.clone(),
                silences: silences.clone(),
            };
            self.emit(ev);
        }
    }

    /// `v` is no longer current: it fades out over `fade` from where it is, or stops now if
    /// it isn't sounding. Tracks already fading are gone within `fade` too.
    fn fade_away(&mut self, v: Voice, fade: Duration) {
        let sounding =
            self.sink.is_some() && v.ready && v.attach_after.is_none() && !v.shared.has_ended();
        if !sounding {
            v.shared.stop();
            return;
        }
        if self.fading.len() >= MAX_FADING {
            // Stopping ramps it out over a few ms.
            self.fading.remove(0).shared.stop();
        }
        for f in &self.fading {
            f.shared.fade_out_within(fade);
        }
        v.shared.fade(Fade::Out, fade);
        self.fading.push(v);
    }

    /// Stops the tracks fading out (each ramps out over a few ms), then starts a preload
    /// that waited for them.
    fn end_fades(&mut self) {
        for v in self.fading.drain(..) {
            v.shared.stop();
        }
        if let Some((src, episode)) = self.deferred_preload.take() {
            self.preload(src, episode);
        }
    }

    /// Stops and forgets the fading voice `id`; false if it isn't one.
    fn drop_fading(&mut self, id: u64) -> bool {
        let Some(i) = self.fading.iter().position(|v| v.shared.id == id) else {
            return false;
        };
        let v = self.fading.remove(i);
        v.shared.stop();
        // Its start is kept in memory, as for any track left (the app's `prefetch` skipped
        // it while it played), so Previous back to it starts at once.
        let url = v.shared.url.clone();
        if v.prefetch {
            self.handle(Msg::Prefetch(url));
        }
        if self.fading.is_empty()
            && let Some((src, episode)) = self.deferred_preload.take()
        {
            self.preload(src, episode);
        }
        true
    }

    fn spawn_voice(&mut self, src: voice::Source) -> Voice {
        self.next_voice += 1;
        let known = src
            .song()
            .and_then(|s| self.known.iter().find(|(u, _)| *u == s.url));
        let silences_known = known.is_some();
        let music_end = known.and_then(|&(_, end)| end);
        let prefetch = src.song().is_some_and(StreamSource::can_prefetch);
        let shared = voice::spawn(
            self.next_voice,
            src,
            voice::Fetch {
                rt: self.rt.clone(),
                client: self.http.client(),
                tmp_dir: self.tmp_dir.clone(),
                heads: self.heads.clone(),
            },
            self.controls.clone(),
            self.tx.clone(),
            silences_known,
            music_end,
        );
        Voice {
            shared,
            ready: false,
            attach_after: None,
            loaded: None,
            refusal_told: false,
            prefetch,
            failure_told: false,
        }
    }

    /// Stops the paused output's stream. On Linux it's replaced by a new one that isn't started,
    /// which waits on nothing: a stream paused with cpal's ALSA pause (`snd_pcm_pause`) keeps
    /// its thread polling the device, and where the sound server had stalled the stream
    /// (WSLg's, 2026-11-13) that poll spun at 15 % of a core for as long as the pause lasted.
    /// Through a server that doesn't stall it stayed idle either way (the sound rig). The new
    /// stream starts on the play as any does, as one opened after `WAKE_AFTER` already did;
    /// failing to open one, the old one is paused as elsewhere.
    fn stop_output(&mut self) {
        if REOPEN_IDLE && self.sink.is_some() && self.open_output(self.device.clone()).is_ok() {
            return;
        }
        if let Some(sink) = &mut self.sink {
            // Fails only if the stream's thread is gone, which reports its own error.
            let _ = sink.set_playing(false);
        }
    }

    /// The output has been stopped for `WAKE_AFTER` or more.
    fn stopped_long(&self) -> bool {
        self.sink
            .as_ref()
            .and_then(Output::stopped_for)
            .is_some_and(|d| d >= WAKE_AFTER)
    }

    /// Opens the output (see `devices::open_output`), started unless paused, and moves the
    /// current voice onto it.
    fn open_output(&mut self, name: Option<String>) -> Result<(), OpenError> {
        self.replace_output(name, &|_| true)?;
        // After giving up, the next Play gets fresh attempts. Automatic retries
        // go straight to replace_output and keep the count.
        #[cfg(target_os = "linux")]
        {
            self.quick_losses = 0;
        }
        Ok(())
    }

    /// Keep a changed device stopped when the user opted out of switching speakers.
    /// Returns whether playback may continue, including a pause the user chose.
    fn replace_output(
        &mut self,
        name: Option<String>,
        resume: &dyn Fn(Option<&str>) -> bool,
    ) -> Result<bool, OpenError> {
        let gen_ = self.sink_gen + 1;
        let tx = self.tx.clone();
        let on_error = move |e: devices::StreamError| {
            #[cfg(target_os = "linux")]
            let e = match e {
                devices::StreamError::Starting(started, error) => {
                    let _ = tx.send(Msg::AlsaStarting {
                        sink: gen_,
                        started,
                        error,
                    });
                    return;
                }
                devices::StreamError::Failed(e) => e,
            };
            // CoreAudio reroutes its default AudioUnit without invalidating the stream.
            #[cfg(target_os = "macos")]
            if e.kind() == rodio::cpal::ErrorKind::DeviceChanged {
                let _ = tx.send(Msg::RefreshOutput);
                return;
            }
            let lost = is_device_lost(&e);
            if lost {
                log::warn!("audio: the output's stream failed: {e}");
            }
            let _ = tx.send(Msg::DeviceError {
                sink: gen_,
                lost,
                may_switch: may_be_switched(&e),
            });
        };
        #[cfg(any(test, feature = "test-support"))]
        let mut sink = match (&self.remote, &self.null) {
            (Some(out), _) => devices::open_remote(out, &self.controls),
            (None, Some(plugged)) if plugged.load(Ordering::SeqCst) => {
                devices::open_null(name.as_deref(), &self.controls)
            }
            (None, Some(_)) => return Err(OpenError::NoDevice),
            (None, None) => devices::open_output(name.as_deref(), on_error, &self.controls)?,
        };
        #[cfg(not(any(test, feature = "test-support")))]
        let mut sink = match &self.remote {
            Some(out) => devices::open_remote(out, &self.controls),
            None => devices::open_output(name.as_deref(), on_error, &self.controls)?,
        };
        // The fading tracks' sources were on the old output.
        self.end_fades();
        let allowed = resume(sink.device());
        if allowed && !self.controls.paused.load(Ordering::SeqCst) {
            sink.set_playing(true)?;
        }
        let active = sink.active_output().clone();
        self.sink_gen = gen_;
        #[cfg(target_os = "linux")]
        {
            self.alsa_start = None;
        }
        self.sink_opened = Instant::now();
        self.sink = Some(sink);
        self.device = name;
        match &active {
            crate::ActiveOutput::Local {
                key, sample_rate, ..
            } => {
                self.controls
                    .bus
                    .commit_local_output(Some(key.clone()), *sample_rate, false);
            }
            crate::ActiveOutput::NetworkSpeaker => {
                self.controls.bus.clear_local_output(true);
            }
            crate::ActiveOutput::None => {
                self.controls.bus.clear_local_output(false);
            }
        }
        self.publish_active_output(active);
        self.attach_current(None);
        Ok(allowed)
    }

    fn publish_active_output(&mut self, active: crate::ActiveOutput) {
        let changed = {
            let mut status = self.status.lock_or_recover();
            if status.active_output == active {
                false
            } else {
                status.active_output = active.clone();
                true
            }
        };
        if changed {
            self.emit(AudioEvent::OutputChanged(active));
        }
    }

    /// Adds a source for the current voice to the mixer if it can play, retiring any older one.
    fn attach_current(&self, overlap: Option<&VoiceShared>) {
        if let (Some(sink), Some(v)) = (&self.sink, &self.current)
            && v.ready
            && v.attach_after.is_none()
            && let Some(mut src) = v.shared.source(self.controls.clone(), self.tx.clone())
        {
            src.fade_from(overlap);
            sink.mixer().add(src);
        }
    }

    /// Logs how the current track's first sound came, once per load.
    fn log_first_sound(&mut self) {
        let Some(v) = self.current.as_mut() else {
            return;
        };
        let Some(loaded) = v.loaded.take() else {
            return;
        };
        let from = self.played.map_or(loaded, |p| p.max(loaded));
        let steps = FirstSound::of(&v.shared.stages, from, Instant::now());
        log::info!("audio: {steps}");
        #[cfg(any(test, feature = "test-support"))]
        {
            self.status.lock_or_recover().first_sound = Some(steps);
        }
    }

    fn is_current(&self, voice: u64) -> bool {
        self.current.as_ref().is_some_and(|v| v.shared.id == voice)
    }

    /// The load or seek `seq` is done: `position()` reads the voice again.
    fn settle(&self, seq: u64) {
        let mut s = self.status.lock_or_recover();
        if s.pending.is_some_and(|(p, _)| p == seq) {
            s.pending = None;
        }
    }

    fn clear_buffering(&mut self) {
        self.starved_since = None;
        if std::mem::take(&mut self.buffering_shown) {
            self.emit(AudioEvent::Buffering(false));
        }
    }

    /// Logs the late callbacks and dry rings since the last report, if there were any. On
    /// a pause and at a track's end, so a glitch shows up in the log without a timer.
    fn report_glitches(&mut self) {
        let g = &self.controls.glitches;
        let now = g.snapshot();
        let late = now.late - self.reported.late;
        let starved = now.starved - self.reported.starved;
        if late > 0 || starved > 0 {
            log::info!(
                "audio: {late} late output callback(s), longest gap {} ms; ring ran dry {starved} time(s)",
                now.max_gap.as_millis()
            );
        }
        self.reported = now;
        g.reset_max_gap();
    }

    /// The current voice failed with `msg`: a refusal is told with its URL and byte, so the
    /// app can tell an expired URL from one served only so far; anything else as an error.
    /// Once per voice.
    fn current_failed(&mut self, msg: Failure, seek: Option<u64>) {
        let Some(v) = self.current.as_mut() else {
            return;
        };
        if std::mem::replace(&mut v.failure_told, true) {
            return;
        }
        let event = match crate::http::refused_at(&msg.detail) {
            Some(at_byte) => AudioEvent::Refused {
                url: v.shared.url.clone(),
                at_byte,
            },
            None => {
                // Keep the seek target for a retry on Play, just as on a refusal.
                if msg.kind.immediate_stop().is_none() {
                    if let Some(seq) = seek {
                        self.settle(seq);
                    } else {
                        self.status.lock_or_recover().pending = None;
                    }
                }
                AudioEvent::Error(msg)
            }
        };
        self.emit(event);
    }

    /// `voice`'s download was refused from `at_byte` (`Msg::Refused`). A preloaded voice
    /// would stop there once it plays, and its decoder, its ring full, may not get there
    /// before: it's dropped and told now, so the app resolves the track again first. The
    /// current one plays on to where its bytes end, then fails as any (`current_failed`);
    /// told ahead too, so the app can resolve it again meanwhile.
    fn refused(&mut self, voice: u64, at_byte: u64, backup: bool) {
        if let Some(p) = self.preloaded.take_if(|p| p.shared.id == voice) {
            p.shared.stop();
            self.emit(AudioEvent::PreloadRefused {
                url: p.shared.url.clone(),
                at_byte,
            });
            return;
        }
        let Some(v) = self.current.as_mut().filter(|v| v.shared.id == voice) else {
            return;
        };
        v.prefetch = false;
        if backup {
            let url = v.shared.url.clone();
            return self.emit(AudioEvent::SwitchingToHls { url, at_byte });
        }
        if std::mem::replace(&mut v.refusal_told, true) {
            return;
        }
        let url = v.shared.url.clone();
        self.emit(AudioEvent::RefusedAhead { url, at_byte });
    }

    fn playing_hls(&mut self, voice: u64) {
        if let Some(v) = self.current.as_ref().filter(|v| v.shared.id == voice) {
            let url = v.shared.url.clone();
            self.emit(AudioEvent::PlayingHls { url });
        }
    }

    fn emit(&mut self, ev: AudioEvent) {
        if let Some(on_event) = &self.on_event {
            let seq = if ev == AudioEvent::Ended {
                self.position_seq
            } else {
                self.load_seq
            };
            if self.subscribers.is_empty() {
                on_event(seq, ev);
                return;
            }
            on_event(seq, ev.clone());
        }
        self.subscribers.retain(|s| s.send(ev.clone()).is_ok());
    }
}

/// How long after the default changed the output that was in use is looked for.
const LOOK_AGAIN: Duration = Duration::from_millis(300);

/// Whether a lost output that reopened carries on playing: always with "keep playing" on;
/// off, only when it reopened on the same named device, which means only its stream failed
/// and nothing moved to other speakers.
fn carries_on(keep: bool, before: Option<&str>, after: Option<&str>) -> bool {
    keep || (before.is_some() && before == after)
}

/// A seek of the outgoing track can lose to a gapless join. Deliver the engine
/// messages in that order, independently of the decoders' actual timing.
#[test]
fn a_seek_lost_to_a_join_does_not_hide_the_new_tracks_end() {
    seek_before_end(End::Joined);
    seek_before_end(End::Replaced);
    seek_before_end(End::ReplacedBeforeSeek);
}

#[test]
fn an_end_posted_after_the_same_voices_seek_done_is_stale() {
    seek_before_end(End::Stale);
}

#[cfg(test)]
enum End {
    Joined,
    Replaced,
    ReplacedBeforeSeek,
    Stale,
}

#[cfg(test)]
fn seek_before_end(end: End) {
    use std::sync::mpsc;

    use crate::stream_tests::local;

    let (tx, commands) = mpsc::channel();
    let audio = crate::AudioEngine {
        tx,
        controls: Arc::new(Controls::new()),
        status: Arc::default(),
        seq: 0.into(),
        requested_load: 0.into(),
        thread: None,
    };
    let (events, rx) = mpsc::channel();
    let (decoder, replies) = mpsc::channel();
    let mut engine = Engine::new(
        decoder,
        audio.controls.clone(),
        audio.status.clone(),
        std::env::temp_dir(),
        Some(Arc::new(AtomicBool::new(true))),
        crate::http::READ_TIMEOUT,
        None,
        Some(Box::new(move |seq, event| {
            events.send((seq, event)).unwrap()
        })),
    )
    .unwrap();
    audio.load(local("sweep-a.m4a"), Duration::ZERO);
    if !matches!(end, End::Stale) {
        audio.preload(local("sweep-b.m4a"));
    }
    for msg in commands.try_iter() {
        engine.handle(msg);
    }
    let voice = engine.current.as_ref().unwrap().shared.id;
    if matches!(end, End::ReplacedBeforeSeek) {
        let next = engine.preloaded.take().unwrap();
        next.shared.stop();
        engine.handle(Msg::Joined {
            from: voice,
            to: next.shared.id,
            seek_seq: 0,
            from_source: 0,
        });
        assert!(engine.current.as_ref().unwrap().shared.has_ended());
    }
    audio.seek(Duration::ZERO);
    engine.handle(commands.recv().unwrap());
    if matches!(end, End::ReplacedBeforeSeek) {
        let (seq, event) = rx.try_recv().unwrap();
        assert_eq!(event, AudioEvent::Ended);
        assert!(!audio.accepts_event(seq, &event));
    }
    let done = loop {
        let msg = replies.recv_timeout(Duration::from_secs(5)).unwrap();
        if let Msg::SeekDone { ref error, .. } = msg {
            assert!(error.is_none(), "{error:?}");
            break msg;
        }
    };
    let replaced = matches!(end, End::Replaced | End::ReplacedBeforeSeek);
    if replaced {
        // The mixer left A for B. Model the empty output after B was removed.
        engine.open_output(None).unwrap();
        assert!(matches!(
            rx.try_recv().unwrap().1,
            AudioEvent::OutputChanged(_)
        ));
        engine.current.as_mut().unwrap().ready = true;
        assert_eq!(audio.controls.sources.load(Ordering::SeqCst), 0);
    }
    if let Some(next) = &engine.preloaded {
        let to = next.shared.id;
        if matches!(end, End::Replaced) {
            // The mixer switched to B before its preload was replaced. The seek
            // on A has reached the ring, but SeekDone is still in the mailbox.
            engine.preloaded.take().unwrap().shared.stop();
        }
        engine.handle(Msg::Joined {
            from: voice,
            to,
            seek_seq: 0,
            from_source: 0,
        });
        if matches!(end, End::Joined) {
            assert_eq!(rx.try_recv().unwrap().1, AudioEvent::Joined);
        } else {
            assert!(
                rx.try_recv().is_err(),
                "forwarded a join from before the seek"
            );
        }
    }
    engine.handle(done);
    if replaced {
        assert!(!engine.current.as_ref().unwrap().shared.has_ended());
        assert_eq!(
            audio.controls.sources.load(Ordering::SeqCst),
            1,
            "A must reattach"
        );
    }
    if matches!(end, End::Stale) {
        // The mixer checked the old end before the seek, then was preempted
        // just before posting it. The decoder's reply was delivered first.
        engine.handle(Msg::Ended { voice, seek_seq: 0 });
        assert!(rx.try_recv().is_err(), "forwarded the pre-seek end");
    }
    let current = &engine.current.as_ref().unwrap().shared;
    engine.handle(Msg::Ended {
        voice: current.id,
        seek_seq: current.seek_seq(),
    });
    engine.current.take().unwrap().shared.stop();
    let (seq, event) = rx.try_recv().unwrap();
    assert_eq!(event, AudioEvent::Ended);
    assert!(audio.accepts_event(seq, &event), "end stamped {seq}");
}

#[cfg(test)]
mod carries_on_tests {
    use super::*;

    fn test_engine(controls: Arc<Controls>) -> Engine {
        Engine::new(
            std::sync::mpsc::channel().0,
            controls,
            Arc::default(),
            PathBuf::new(),
            Some(Arc::new(AtomicBool::new(true))),
            crate::http::READ_TIMEOUT,
            Some(tokio::runtime::Handle::current()),
            None,
        )
        .unwrap()
    }

    #[tokio::test]
    async fn preparing_output_keeps_the_restored_preload_and_opens_only_once() {
        let mut engine = test_engine(Arc::new(Controls::new()));
        let src = crate::stream_tests::local("tone-10s.m4a");
        engine.handle(Msg::Preload {
            src: src.clone(),
            episode: false,
        });
        let before = engine.preloaded.as_ref().unwrap().shared.id;
        assert!(engine.sink.is_none());
        engine.handle(Msg::PrepareOutput);
        assert!(engine.sink.is_some());
        let opened = engine.sink_gen;
        engine.handle(Msg::PrepareOutput);
        assert_eq!(engine.sink_gen, opened);
        engine.handle(Msg::ResetPreload(vec![src.url.clone()]));
        assert_eq!(engine.preloaded.as_ref().unwrap().shared.id, before);
        engine.deferred_preload = Some((src, false));
        engine.handle(Msg::ResetPreload(Vec::new()));
        assert!(engine.preloaded.is_none() && engine.deferred_preload.is_none());
    }

    /// The mixer has just switched to B. The headphones go away before the
    /// engine hears of the join, so the replacement output knows only A.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn losing_the_output_at_a_gapless_join_keeps_the_new_song_on_play() {
        use crate::stream_tests::local;

        let mut engine = test_engine(Arc::new(Controls::new()));
        let (tx, rx) = std::sync::mpsc::channel();
        engine.tx = tx;
        engine.open_output(None).unwrap();
        engine.load(
            voice::Source::Song(local("sweep-a.m4a")),
            Start::At(Duration::from_millis(1500)),
            1,
            false,
        );
        let b = local("sweep-b.m4a");
        engine.join = Some(b.url.as_str().into());
        engine.preload(b, false);
        let until = Instant::now() + Duration::from_secs(4);
        let receive = || {
            rx.recv_timeout(until.saturating_duration_since(Instant::now()))
                .expect("no gapless join")
        };
        while !engine.preloaded.as_ref().unwrap().ready {
            engine.handle(receive());
        }
        engine.link();
        engine.controls.paused.store(false, Ordering::SeqCst);
        engine.handle(Msg::EnsureOutput);
        loop {
            let msg = receive();
            if matches!(msg, Msg::Joined { .. }) {
                engine.output_lost(false);
                engine.handle(msg);
                break;
            }
            engine.handle(msg);
            engine.link();
        }
        assert!(engine.controls.paused.load(Ordering::SeqCst));
        let next = engine.current.as_ref().unwrap().shared.clone();
        let at = next.position();
        engine.controls.paused.store(false, Ordering::SeqCst);
        engine.handle(Msg::EnsureOutput);
        let until = Instant::now() + Duration::from_secs(2);
        while next.position() < at + Duration::from_millis(100) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        next.stop();
        assert!(
            next.position() > at,
            "the second song stayed silent at {at:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn only_an_alsa_stream_still_waiting_for_its_first_buffer_is_lost() {
        let mut engine = test_engine(Arc::new(Controls::new()));
        engine.open_output(None).unwrap();
        let sink = engine.sink_gen;
        let error = |started| Msg::AlsaStarting {
            sink,
            started,
            error: rodio::cpal::ErrorKind::BackendError.into(),
        };
        let started = Arc::new(AtomicBool::new(false));
        engine.handle(error(started.clone()));
        let deadline = engine.alsa_start.as_ref().unwrap().0;
        started.store(true, Ordering::Relaxed);
        engine.check_alsa_start(deadline);
        assert_eq!(engine.sink_gen, sink);

        engine.handle(error(Arc::default()));
        engine.check_alsa_start(Instant::now() + ALSA_START);
        assert_eq!(engine.sink_gen, sink + 1);
        // A late error on the discarded stream can't take its replacement down.
        engine.handle(error(Arc::default()));
        assert!(engine.alsa_start.is_none());
    }

    #[tokio::test]
    async fn a_pause_while_reopening_wins_and_a_fallback_stays_stopped() {
        let controls = Arc::new(Controls::new());
        let mut engine = test_engine(controls.clone());

        controls.paused.store(false, Ordering::SeqCst);
        let same_device = engine
            .replace_output(None, &|_| {
                controls.paused.store(true, Ordering::SeqCst);
                true
            })
            .unwrap();
        assert!(same_device && controls.paused.load(Ordering::SeqCst));
        assert!(engine.sink.as_ref().unwrap().stopped_for().is_some());

        controls.paused.store(false, Ordering::SeqCst);
        assert!(!engine.replace_output(None, &|_| false).unwrap());
        assert!(engine.sink.as_ref().unwrap().stopped_for().is_some());
        engine.open_output(None).unwrap();
        assert!(engine.sink.as_ref().unwrap().stopped_for().is_none());
    }

    #[test]
    fn a_lost_output_plays_on_only_on_the_same_device_unless_keep_playing_is_on() {
        // The same device straight back: its stream failed, nothing moved.
        assert!(carries_on(false, Some("Speakers"), Some("Speakers")));
        // Unplugged headphones, the speakers opened instead: stays paused.
        assert!(!carries_on(false, Some("Headphones"), Some("Speakers")));
        // No names to tell them apart (a network speaker, a test's sink): as before.
        assert!(!carries_on(false, None, None));
        assert!(!carries_on(false, Some("Speakers"), None));
        // Keep playing on: always.
        assert!(carries_on(true, Some("Headphones"), Some("Speakers")));
        assert!(carries_on(true, None, None));
    }
}
