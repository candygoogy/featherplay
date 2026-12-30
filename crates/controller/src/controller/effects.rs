//! The player's effects, run: loads, preloads, seeks, the radio's continuation, a song's
//! start, its scrobble and its report to the account's history, its play record, the session
//! saved.

use std::time::{Duration, Instant, SystemTime};

use featherplay_core::model::{Track, TrackId, VideoType};
use featherplay_core::player::{Effect, Input, Status};
use featherplay_core::scrobble::eligible;
use featherplay_integrations::notify_track;

use super::room_songs::{Waiting, Word};
use super::{Controller, Msg, UiEvent, now_playing};
use crate::place::Place;
use crate::scrobbler::Heard;

impl Controller {
    // At a crossfade the window can still show the previous entry.
    fn audio_kind(&self) -> VideoType {
        self.player
            .queue()
            .current()
            .map_or(VideoType::Other, |t| t.video_type)
    }

    pub(super) fn audio_kind_of(&self, id: &TrackId) -> VideoType {
        let (tracks, current) = self.player.queue().all();
        let current = current.min(tracks.len());
        tracks[current..]
            .iter()
            .chain(&tracks[..current])
            .find(|t| self.player.play_id(t) == *id || t.id == *id)
            .map_or(VideoType::Other, |t| t.video_type)
    }

    pub(super) fn effect(&mut self, effect: Effect) -> Option<Input> {
        match effect {
            Effect::Resolve(id) => return self.resolve(id),
            Effect::StartLive(id) => {
                self.crossfade = None;
                self.segments = None;
                self.segments_later = false;
                self.silences = None;
                self.push_marks();
                self.stop_ahead();
                self.clear_loaded();
                self.audio.load_live(id.clone(), self.resolver.station(id));
            }
            Effect::Load { id, start } => {
                let Some(src) = self.source(&id) else {
                    // Dropped from the cache (a long session of hints, a refused preload,
                    // or its client turned off): resolve it again, and pause whatever is
                    // still in the engine.
                    log!("load {}: no stream kept, resolving again", id.0);
                    self.crossfade = None;
                    self.audio.pause();
                    return Some(Input::StreamExpired);
                };
                log!("load {} at {:.1}s", id.0, start.as_secs_f64());
                self.crossfade = None;
                self.track_loaded(&id, &src.url);
                self.audio.load_track(src.clone(), start, self.audio_kind());
                self.loaded(id, src, false);
            }
            Effect::Crossfade { id, fade } => {
                let Some(src) = self.source(&id) else {
                    log!("crossfade to {}: no stream kept, resolving again", id.0);
                    self.crossfade = None;
                    self.audio.pause();
                    return Some(Input::StreamExpired);
                };
                log!("crossfade to {} over {:.1}s", id.0, fade.as_secs_f64());
                self.aside_over();
                self.crossfade = Some((id.clone(), fade));
                self.track_loaded(&id, &src.url);
                self.audio
                    .crossfade_to_track(src.clone(), fade, self.audio_kind());
                self.loaded(id, src, false);
            }
            Effect::FadeOut(fade) => self.audio.fade_out(fade),
            Effect::Preload(id) => {
                if let Some(src) = self.source(&id) {
                    log!("preload {} ({})", id.0, self.time_left());
                    let _ = self.known_silences(&id, &src.url);
                    self.audio.preload_track(src, self.audio_kind_of(&id));
                }
            }
            Effect::JoinNext(id) => {
                let url = id.and_then(|id| self.source(&id)).map(|s| s.url);
                self.audio.join_next(url.as_deref());
            }
            Effect::Joined(id) => {
                // The engine plays it already; what a load of it does here. A join is no
                // crossfade: the window shows it at once, as after a cut.
                self.crossfade = None;
                // Whatever its client: it plays already.
                if let Some(src) = self.streams.get(&id).map(super::source) {
                    log!("joined {} with no gap", id.0);
                    self.track_loaded(&id, &src.url);
                    self.loaded(id, src, true);
                } else {
                    log!("joined {} with no gap, its stream no longer kept", id.0);
                    self.clear_loaded();
                }
            }
            Effect::Play => {
                self.aside_over();
                self.audio.play();
                self.speaker_paused(false);
            }
            Effect::Pause => {
                self.crossfade = None;
                self.audio.pause();
                self.speaker_paused(true);
            }
            Effect::Seek(to) => {
                self.crossfade = None;
                self.audio.seek(to);
                // Always resent: a restart from Previous seeks to 0, which equals the
                // position shown when the track started, and the media card and Discord
                // timers run on from the last update.
                self.shown = None;
                self.shown_state = None;
                self.push_now_playing();
            }
            Effect::FetchContinuation(last) => {
                let loaded = self.fetch_continuation(last);
                if loaded.is_none() {
                    // Up next says that more is on its way.
                    self.push_now_playing();
                }
                return loaded;
            }
            Effect::TrackStarted(t) => {
                log!(
                    "now playing {} ({})",
                    t.id.0,
                    t.duration
                        .map(|d| format!("{}s", d.as_secs()))
                        .unwrap_or_else(|| "?".into())
                );
                if self.settings.notifications {
                    let np = now_playing(&t, true, Duration::ZERO);
                    // A few ms of WinRT calls; kept off this loop and the UI thread.
                    crate::task::blocking_detached(&tokio::runtime::Handle::current(), move || {
                        notify_track(&np)
                    });
                }
                let id = self.player.play_id(&t);
                if let Some(s) = self.streams.get(&id) {
                    crate::diagnostics::song_started(s.via.label());
                }
                self.fetch_segments(&t);
                let alt = self.alternates(&t.id);
                self.scrobblers.now_playing(self.room_songs.named(&t), alt);
                self.play_started();
                self.hint_queue();
                (self.ui.events)(UiEvent::TrackStarted(Box::new(t)));
            }
            Effect::Scrobble(t, started) => {
                let heard = self.scrobblers.heard();
                self.scrobble(t, started, heard);
            }
            Effect::Played(t) => {
                // Played from an album, a playlist or an artist (not their radio or
                // Autoplay after them): Home's Shortcuts learn from it.
                let from = self.queue_info().playing_from;
                if let Some(place @ (Place::Album(_) | Place::Playlist(_) | Place::Artist(_))) =
                    from.page
                {
                    (self.ui.events)(UiEvent::Played {
                        place,
                        label: from.label,
                        track: Box::new(t),
                    });
                }
            }
            Effect::Heard(t) => self.heard(&t),
            Effect::Listened(l) => self.listened(l, false),
            Effect::ShowError(stop) => self.stopped(stop),
            Effect::SongsSkipped => {
                (self.ui.events)(UiEvent::Toast(featherplay_core::failure::songs_skipped()))
            }
            Effect::SongsRefused => {
                // Looked up directly already, the DNS isn't why.
                let redirected = featherplay_proxy::dns::found().is_some_and(|d| d.redirected())
                    && !self.settings.dns_over_https;
                let event = super::notice::refused_toast(redirected, &mut self.network_told);
                (self.ui.events)(event);
                // Offline at start, on another network since, or a proxy since cleared: the
                // next refusal's toast has a verdict that holds.
                if featherplay_proxy::dns::stale() {
                    crate::task::spawn_detached(async {
                        let _ = crate::task::blocking(featherplay_proxy::dns::check).await;
                    });
                }
            }
            Effect::ShowReauth => self.session_expired(),
            Effect::PersistSession => {
                self.persist();
                self.keep_listen();
                self.save_streams_periodic();
            }
            Effect::StateChanged => {
                self.recovery_state_changed();
                self.log_state();
                self.push_now_playing();
                // A queue edit may have changed the tracks ahead.
                match self.player.status() {
                    Status::Playing => self.hint_queue(),
                    Status::Loading => {}
                    Status::Idle | Status::Paused | Status::Stopped(_) => self.stop_ahead(),
                }
            }
        }
        None
    }

    /// `Effect::Scrobble`: a room's song by the catalogue's words, once they're there, and
    /// for the accounts that `heard` it.
    pub(super) fn scrobble(&mut self, t: Track, started: SystemTime, heard: Heard) {
        match self.room_songs.word(&t) {
            Word::Say(t) if eligible(t.video_type, self.settings.scrobble_other_media) => {
                log!("scrobble {}", t.id.0);
                self.scrobblers.scrobble(t, started, heard);
            }
            Word::Say(_) | Word::Never => {
                log!(
                    "not scrobbled: {}, by what the catalogue says of it",
                    t.id.0
                );
                return;
            }
            Word::Wait => {
                self.room_songs.wait(Waiting::Scrobble(t, started, heard));
                return;
            }
        }
        // Kept waiting behind a refused key: the Settings card's count.
        if self.scrobblers.lastfm_waiting().is_some() {
            self.refusal_notice();
        }
    }

    /// `Effect::FetchContinuation`: the radio after `last`, from a song-version lookup's watch
    /// playlist when one has it or is on its way (a cold click on a music video looks it up
    /// at once: the same request), else asked for.
    pub(super) fn fetch_continuation(&mut self, last: TrackId) -> Option<Input> {
        let request = self.song_versions.begin_continuation();
        if let Some(tuning) = self.player.queue().tuning().filter(|t| t.tuned()).cloned() {
            let tx = self.tx.clone();
            let source = self.ui.catalog.source();
            let epoch = self.song_versions.rating_epoch;
            crate::task::spawn_detached(async move {
                let result = source
                    .tune_radio(
                        &tuning.choices[tuning.selected],
                        tuning.continuation.clone(),
                    )
                    .await;
                let _ = tx.send(Msg::Continuation(last, request, epoch, result));
            });
            return None;
        }
        if let Some(tracks) = self.song_versions.radio(&last, Instant::now()) {
            log!(
                "radio continuation after {}: the song version lookup's, {} tracks",
                last.0,
                tracks.tracks.len()
            );
            return Some(Input::RadioLoaded(last, tracks));
        }
        if self.song_versions.wait_for(&last) {
            log!(
                "radio continuation after {}: waiting for its song version lookup",
                last.0
            );
            return None;
        }
        log!("fetch radio continuation after {}", last.0);
        // Signed out too: the radio is the catalogue's.
        let source = self.ui.catalog.source();
        let epoch = self.song_versions.rating_epoch;
        let tx = self.tx.clone();
        crate::task::spawn_detached(async move {
            let result = source.radio_page(&last).await;
            let _ = tx.send(Msg::Continuation(last, request, epoch, result));
        });
        None
    }
}
