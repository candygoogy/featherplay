//! The results of background work (`Msg`), back on the controller's loop: resolves, the
//! radio, ratings, audio events, sign-in and the rest.

use featherplay_audio::AudioEvent;
use featherplay_core::failure::FailKind;
use featherplay_core::model::{PlaylistId, Track, TrackId};
use featherplay_core::player::{Effect, Input};
use featherplay_core::radio::RadioPage;
use featherplay_core::tr;
use featherplay_integrations::sponsorblock::Segment;
use featherplay_store::Settings;
use featherplay_streams::{ResolveError, ResolvedStream};
use featherplay_ytm::ApiError;

use super::{
    Controller, FileProblem, UiEvent, account, client, no_sound_output, notice, playing_from,
    sound_output_failed, source, stream_info, streams,
};
use crate::catalog::Source;
use crate::scrobbler::{News, Sent};
use crate::updates;

/// Results of background work.
pub(super) enum Msg {
    Tuned(u64, std::sync::Arc<Source>, Result<RadioPage, ApiError>),
    /// A saved file couldn't be read, so this run leaves it alone (`featherplay_store::on_held`).
    FileHeld,
    /// The settings or the queue couldn't be saved (`Controller::tell_failed_saves`).
    SaveFailed,
    /// A listen-together socket's event, with its connection's number (`together.rs`).
    Together(u64, Box<featherplay_integrations::together::socket::Event>),
    /// Who hosts a room, asked before joining, with its lookup's number.
    TogetherPeek(
        u64,
        Result<
            featherplay_integrations::together::socket::Peek,
            featherplay_integrations::together::socket::Refusal,
        >,
    ),
    /// Other copies of a room's song a guest can't play: its counterpart, then search results.
    TogetherCopies(
        featherplay_integrations::together::RoomTrack,
        Option<Track>,
        Vec<Track>,
    ),
    /// A resolve's answer, with its number (`Streams::resolve_of`; 0: not one started).
    Resolved(TrackId, u64, Result<ResolvedStream, ResolveError>),
    /// Of the song listened to beside the queue, with its number.
    Aside(u64, super::aside::News),
    /// Ask again for the stream of the song the player waits on, after a resolve found no
    /// way to YouTube (`Streams::network_retry`).
    RetryResolve(TrackId, u64),
    /// These tracks' streams were dropped among the player's effects (`check_health_later`,
    /// `loaded`): the player hears of it here.
    StreamsDropped(Vec<TrackId>),
    /// This song's resolve started to wait for the helpers' download: its native request
    /// gave no stream, and yt-dlp isn't there yet (a first run).
    HelpersWait(TrackId),
    /// This song's resolve ahead got a URL with ads before the song and waits them out.
    GateWait(TrackId),
    Continuation(TrackId, u64, u64, Result<RadioPage, ApiError>),
    Audio(u64, AudioEvent),
    Scrobbled(Sent),
    Segments(TrackId, Result<Vec<Segment>, String>),
    /// A radio's answer, with the controller and UI selections that started it.
    Radio(TrackId, u64, u64, Result<RadioPage, ApiError>),
    /// A music video's watch playlist, asked for its song version (`song_versions.rs`).
    SongVersion(TrackId, u64, Result<RadioPage, ApiError>),
    /// The catalog's answer about a Listen together room's song (`together_fill`).
    TogetherFilled(TrackId, Result<Option<Track>, ApiError>),
    Rated(Box<super::ratings::Rating>, Result<(), ApiError>),
    /// Sign-in, sign-out and Last.fm results.
    Account(account::AccountMsg),
    /// The Discord worker's connection changed.
    Discord(crate::presence::Status),
    /// A reconnect with the stored session; `None`: there's no stored session any more.
    Reconnected(super::reconnect::Reply),
    /// The sign-in behind a resumed start (`YtMusic::refresh`): the fresh client version.
    Refreshed(Result<Option<String>, ApiError>),
    /// The link for the "may need an update" toast, and a newer release if one is out.
    Help(Option<updates::Help>, Option<updates::Release>),
    /// Bringing the ListenBrainz listens in (`plays.rs`).
    PastListens(super::PastListens),
    StatsCleared {
        from_settings: bool,
        ok: bool,
    },
    /// The local API's token, read from the credential store or made (`None`: neither), and
    /// whether it is stored.
    LocalApiToken(
        super::attempts::Attempt,
        Option<(featherplay_integrations::local_api::Token, bool)>,
    ),
    /// The store refused a regenerated token; whether the old one is still in it.
    LocalApiTokenUnsaved(super::attempts::Attempt, bool),
    /// Play on speakers' answers (`speakers.rs`).
    Speakers(super::speakers::SpeakerMsg),
    /// The Amuse endpoint started, or why not; the number is the start's (`start_amuse`).
    Amuse(
        u32,
        std::io::Result<featherplay_integrations::local_api::Amuse>,
    ),
    /// A playlist removal write finished (`playlist_tools.rs`).
    PlaylistRemoved(super::playlist_tools::HeldRemoval, Result<(), ApiError>),
    /// Saving the play queue as a playlist finished (`playlist_tools.rs`).
    QueueSaved(
        Box<Source>,
        String,
        Vec<TrackId>,
        Result<PlaylistId, ApiError>,
    ),
}

impl Controller {
    pub(super) fn message(&mut self, msg: Msg) {
        self.expire_recovery();
        // The engine may be in another song already when it says how one ended.
        if !matches!(msg, Msg::Audio(..)) {
            self.catch_up();
        }
        if let Msg::Resolved(id, resolve, result) = &msg {
            // The resolve may have turned a client off: what it issued goes first.
            self.check_health();
            if self.streams.stale_answer(id, *resolve, result) {
                return;
            }
        }
        let input = match msg {
            Msg::Together(generation, event) => {
                self.together_event(generation, *event);
                return;
            }
            Msg::TogetherPeek(look, result) => {
                self.together_peeked(look, result);
                return;
            }
            Msg::TogetherCopies(song, counterpart, found) => {
                self.together_copies(song, counterpart, found);
                return;
            }
            Msg::StreamsDropped(gone) => {
                self.streams_dropped(gone);
                return;
            }
            Msg::LocalApiToken(attempt, token) => {
                self.local_api_token(&attempt, token);
                return;
            }
            Msg::LocalApiTokenUnsaved(attempt, old_left) => {
                self.api_token_unsaved(&attempt, old_left);
                return;
            }
            Msg::PastListens(p) => {
                self.past_listens_news(p);
                return;
            }
            Msg::StatsCleared { from_settings, ok } => {
                (self.ui.events)(super::UiEvent::StatsCleared { from_settings, ok });
                return;
            }
            Msg::Speakers(m) => {
                self.speakers_message(m);
                return;
            }
            Msg::Aside(number, news) => {
                self.aside_news(number, news);
                return;
            }
            Msg::HelpersWait(id) => {
                self.helpers_wait(&id);
                return;
            }
            Msg::GateWait(id) => {
                // A row on screen waiting out its gate needs no slot meanwhile.
                self.streams.at_gate(&id);
                self.start_hints();
                return;
            }
            Msg::Resolved(id, _, Err(ResolveError::Deferred)) => {
                self.deferred(id);
                return;
            }
            Msg::Resolved(id, resolve, result) => {
                let rate_limited = result.as_ref().is_err_and(ResolveError::is_rate_limit);
                if let Ok(stream) = &result
                    && self.answered_late(&id, stream)
                {
                    return;
                }
                if let Err(ResolveError::Unavailable(why)) = &result {
                    // Not asked again for a while (`streams.rs`).
                    self.streams.unavailable(&id, why);
                }
                if matches!(
                    &result,
                    Err(ResolveError::Unavailable(_) | ResolveError::AgeRestricted { .. })
                ) {
                    // A guest looks for another copy of the room's song.
                    self.together_unplayable(&id);
                }
                match &result {
                    // Ahead or not: the queue passes it over, the lists grey it.
                    Err(e @ ResolveError::Unavailable(why)) if e.is_refusal() => {
                        self.refused(&id, why);
                    }
                    // Said when it was to play: the player moves on from it now.
                    Err(ResolveError::AgeRestricted { signed_in, .. })
                        if streams::waits_to_play(&self.player, &id) =>
                    {
                        (self.ui.events)(UiEvent::AgeRestricted {
                            signed_in: *signed_in,
                        });
                    }
                    Ok(_) => {
                        self.not_refused(&id);
                        self.streams.network_ok(&id);
                    }
                    Err(e) if rate_limited => {
                        self.streams.network_ok(&id);
                        // Page hints and videos waiting for their song version
                        // can return below without reaching the player.
                        self.player.note_rate_limit(
                            id.clone(),
                            Some(std::time::SystemTime::now()),
                            notice::failure(e),
                        );
                    }
                    Err(_) => {}
                }
                let keep = self.in_use();
                let (took, ahead) = self.streams.done(&id, result.as_ref().ok(), &keep);
                let took = took.as_secs_f64();
                // Don't turn the released slot straight into another request on a 429.
                if !rate_limited {
                    self.start_hints();
                }
                if self.settings.prefer_song_versions
                    && self.song_versions.defers_stream(&self.player, &id)
                {
                    // The lookup will choose the song or take the cached video.
                    return;
                }
                match result {
                    Ok(stream) => {
                        crate::diagnostics::stream_region(&stream.url);
                        log!(
                            "resolved {} in {took:.1}s: itag {}, {} kbps, {}, via {}",
                            id.0,
                            stream.itag,
                            stream.bitrate_kbps,
                            client(&stream.url),
                            stream.via.label()
                        );
                        match ahead {
                            // A row on screen: its start is fetched once the pointer rests
                            // on it (`streams.rs`).
                            Some(streams::Hint::Page) => {}
                            // The playing track's, resolved again as its stream was refused:
                            // the player loads it when the sound stops.
                            Some(_) if self.streams.take_again_while_playing(&id) => {}
                            Some(_) if keep.first() == Some(&id) => {
                                // The restored track, not loaded yet: buffer all of it, so
                                // Play starts at once at the saved position too.
                                self.audio
                                    .preload_track(source(&stream), self.audio_kind_of(&id));
                            }
                            Some(_) => {
                                // Not asked for yet: fetch its start, so a click plays from
                                // memory.
                                self.audio.prefetch(&source(&stream));
                            }
                            None => {}
                        }
                        Input::Resolved {
                            id,
                            result: Ok(stream_info(&stream)),
                        }
                    }
                    Err(e) if ahead == Some(streams::Hint::Page) => {
                        // Nobody waits for it: no failure to count or show.
                        log!("prepare {} in {took:.1}s: {e}", id.0);
                        return;
                    }
                    Err(ResolveError::Network(why))
                        if !rate_limited
                            && !self
                                .recovery
                                .as_ref()
                                .is_some_and(super::recovery::Recovery::trying)
                            && streams::waits_to_play(&self.player, &id)
                            && let Some(after) = self.streams.network_retry(&id, resolve) =>
                    {
                        // The song is likely fine: it stays, and is asked for again.
                        log!(
                            "resolve {} in {took:.1}s found no way to YouTube ({why}): again in {}s",
                            id.0,
                            after.as_secs()
                        );
                        let tx = self.tx.clone();
                        crate::task::spawn_detached(async move {
                            tokio::time::sleep(after).await;
                            let _ = tx.send(Msg::RetryResolve(id, resolve));
                        });
                        return;
                    }
                    Err(e) => {
                        let failure = notice::failure(&e);
                        crate::diagnostics::resolve_failed(&id.0, took, &failure.detail);
                        if let ResolveError::Sidecar(s) = &e {
                            crate::diagnostics::helpers_failed(s);
                        }
                        Input::Resolved {
                            id,
                            result: Err(failure),
                        }
                    }
                }
            }
            Msg::Tuned(number, source, result) => {
                self.tuned(number, &source, result);
                return;
            }
            Msg::Continuation(_, request, _, _) if request != self.song_versions.continuation => {
                return;
            }
            Msg::Continuation(last, _, epoch, result) => match result {
                Ok(mut page) => {
                    self.song_versions.check_ratings(epoch, &mut page.tracks);
                    if epoch != self.song_versions.rating_epoch {
                        page.tuning = None;
                        page.continuation = None;
                    }
                    self.learn_song_versions(&page.tracks);
                    Input::RadioLoaded(last, page)
                }
                Err(e) => {
                    log!("continuation after {} failed", last.0);
                    if epoch == self.song_versions.rating_epoch && e == ApiError::AuthExpired {
                        self.input(Input::AuthExpired);
                    }
                    // Clears the request; the player won't ask again for the same track.
                    Input::ContinuationLoaded(last, Vec::new())
                }
            },
            Msg::Segments(id, result) => {
                // A lookup can finish after the user disabled skips or changed tracks.
                if !self.settings.sponsorblock
                    || self.player.queue().current().map(|t| &t.id) != Some(&id)
                {
                    return;
                }
                match result {
                    Ok(segments) => {
                        let list: Vec<String> = segments
                            .iter()
                            .map(|s| {
                                format!("{:.1}-{:.1}s", s.start.as_secs_f64(), s.end.as_secs_f64())
                            })
                            .collect();
                        log!(
                            "sponsorblock {}: {} segment(s) {}",
                            id.0,
                            segments.len(),
                            list.join(", ")
                        );
                        if !segments.is_empty() {
                            self.segments = Some((id, segments));
                        }
                    }
                    // Nothing is skipped for this track.
                    Err(e) => log!("sponsorblock {} failed: {e}", id.0),
                }
                return;
            }
            Msg::Account(m) => {
                self.account_msg(m);
                return;
            }
            Msg::Reconnected(result) => {
                self.reconnected(result);
                return;
            }
            Msg::Refreshed(result) => {
                self.refreshed(result);
                return;
            }
            Msg::Amuse(start, result) => {
                self.amuse_started(start, result);
                return;
            }
            Msg::PlaylistRemoved(held, result) => {
                self.playlist_removed(held, result);
                return;
            }
            Msg::QueueSaved(source, title, tracks, result) => {
                if self.ui.catalog.accepts_write(&source) {
                    self.queue_saved(title, tracks, result);
                }
                return;
            }
            Msg::RetryResolve(id, resolve) => {
                if self.streams.retry_due(&self.player, &id, resolve)
                    && let Some(input) = self.resolve(id)
                {
                    self.input(input);
                }
                return;
            }
            Msg::Help(help, release) => {
                self.helped(help, release);
                return;
            }
            Msg::Discord(status) => {
                // A late word from a worker that was just stopped doesn't count.
                if self.presence.is_some() {
                    (self.ui.events)(UiEvent::Discord(status));
                }
                return;
            }
            Msg::SongVersion(video, epoch, mut result) => {
                if let Ok(tracks) = &mut result {
                    self.song_versions.check_ratings(epoch, &mut tracks.tracks);
                    if epoch != self.song_versions.rating_epoch {
                        tracks.tuning = None;
                    }
                }
                self.song_version_found(video, result);
                return;
            }
            Msg::TogetherFilled(id, result) => {
                self.together_filled(id, result);
                return;
            }
            Msg::FileHeld => {
                let problem = if Settings::held(&self.paths) {
                    FileProblem::HeldSettings
                } else {
                    FileProblem::HeldFiles
                };
                (self.ui.events)(UiEvent::FilesHeld(problem));
                return;
            }
            Msg::SaveFailed => {
                (self.ui.events)(UiEvent::ToastError(tr!(
                    "Couldn't save your settings or queue. Recent changes may be lost when you close featherplay."
                )));
                return;
            }
            Msg::Scrobbled(sent) => {
                let taken = sent.taken();
                match self.scrobblers.sent(sent) {
                    Some(News::KeyRefused(refusal)) => self.key_refused(refusal),
                    Some(News::SignedOut(service)) => self.scrobbler_signed_out(service),
                    None => {}
                }
                // It answers now, if it didn't as the scrobbler started.
                if let Some(service) = taken {
                    self.ask_scrobbler_user(service);
                }
                return;
            }
            Msg::Radio(seed, asked, request, ref result)
                if asked != self.plays_asked
                    || !self.ui.catalog.accept_radio(
                        request,
                        matches!(result, Ok(page) if !page.tracks.is_empty()),
                    ) =>
            {
                // A later selection, another account or the room took over.
                log!("radio for {}: stale answer, dropped", seed.0);
                return;
            }
            Msg::Radio(seed, _, _, result) => match result {
                Ok(page) if !page.tracks.is_empty() => {
                    let tracks = &page.tracks;
                    self.learn_song_versions(tracks);
                    let start = tracks.iter().position(|t| t.id == seed).unwrap_or(0);
                    log!("radio for {}: {} tracks", seed.0, tracks.len());
                    self.playing_from = playing_from(tracks, start, true);
                    Input::PlayRadio(page, start)
                }
                Ok(_) => {
                    log!("radio for {} is empty", seed.0);
                    (self.ui.events)(UiEvent::ToastError(tr!("Couldn't start the radio.")));
                    return;
                }
                Err(e) => {
                    log!("radio for {} failed: {e}", seed.0);
                    if e == ApiError::AuthExpired {
                        Input::AuthExpired
                    } else {
                        (self.ui.events)(UiEvent::ToastError(tr!("Couldn't start the radio.")));
                        return;
                    }
                }
            },
            Msg::Rated(rating, result) => {
                let current =
                    self.ratings.current(&rating) && self.ui.catalog.accepts_write(&rating.source);
                let expired = result == Err(ApiError::AuthExpired);
                if current && expired {
                    self.ratings.expired();
                }
                for next in self.ratings.finished(&rating, current && result.is_ok()) {
                    self.send_rating(next);
                }
                if !current {
                    return;
                }
                let (id, status) = (rating.id, rating.status);
                if let Err(e) = &result {
                    log!("rate {} failed: {e}", id.0);
                } else {
                    self.input(Input::SetLike(id.clone(), status));
                    self.record_like(id.clone(), status);
                }
                let result = result.map(|()| status);
                (self.ui.events)(if rating.album {
                    UiEvent::AlbumRating {
                        id,
                        result,
                        finished: self.ratings.album_finished(),
                    }
                } else {
                    match result {
                        Err(e) if e.refused() && !expired => UiEvent::RatingRefused(id, e),
                        other => UiEvent::RatingResult(id, other.ok()),
                    }
                });
                if expired {
                    self.input(Input::AuthExpired);
                }
                // Also on failure: the bar flipped at once and goes back.
                self.shown_state = None;
                self.push_state();
                return;
            }
            Msg::Audio(seq, ev) if !self.audio.accepts_event(seq, &ev) => return,
            Msg::Audio(_, ev) => match ev {
                AudioEvent::Live(state) => Input::Live(state),
                AudioEvent::Started if self.player.live().is_some() => Input::AudioStarted,
                AudioEvent::Started => {
                    self.streams.mark_heard();
                    self.update_daily();
                    self.retry_helpers();
                    Input::AudioStarted
                }
                AudioEvent::Ended => {
                    log!("track ended");
                    Input::AudioEnded
                }
                AudioEvent::Joined => {
                    if self.audio.joined_as_requested() {
                        log!("track ended, the next joined on with no gap");
                        Input::AudioJoined
                    } else {
                        // The engine joined a track removed or moved before
                        // delivery. Stop it and load what the queue wants now.
                        self.effect(Effect::Pause);
                        Input::AudioEnded
                    }
                }
                AudioEvent::Buffering(on) => {
                    log!("buffering {}", if on { "started" } else { "ended" });
                    // The bar's and Discord's clocks run on their own between states: stop
                    // the bar while the sound does, and restart both from the engine's
                    // position after.
                    self.buffering = on;
                    self.tick();
                    self.player.stall(on);
                    self.push_now_playing();
                    return;
                }
                AudioEvent::Skipped => {
                    // Skipped silence moved the position on: like a seek, the bar's and
                    // Discord's clocks restart from the engine's position.
                    self.tick();
                    self.shown = None;
                    self.shown_state = None;
                    self.push_now_playing();
                    return;
                }
                AudioEvent::OutputChanged(output) => {
                    self.audio_output_changed(output);
                    return;
                }
                AudioEvent::DeviceLost | AudioEvent::OutputSwitched => {
                    let interrupted = self.player.wants_play() || self.aside.is_some();
                    if matches!(ev, AudioEvent::DeviceLost) {
                        log!("audio device lost");
                        self.pause_here(Input::DeviceLost);
                    } else {
                        log!("audio output switched");
                        self.output_switched();
                    }
                    // A guest may already be following the room on the new output.
                    if interrupted && !self.player.wants_play() {
                        (self.ui.events)(UiEvent::ToastError(super::output_changed()));
                    }
                    return;
                }
                AudioEvent::NoDevice => {
                    // The engine stayed paused; the player shows it, as for a lost device.
                    log!("play: no audio output device");
                    // Its toast last: in a room it takes the place of "Paused for you".
                    self.pause_here(Input::DeviceLost);
                    (self.ui.events)(UiEvent::ToastError(no_sound_output()));
                    return;
                }
                AudioEvent::OutputFailed(msg) => {
                    // A device problem, not the song's: it pauses on the same track.
                    log!("play: audio output didn't open: {msg}");
                    self.pause_here(Input::DeviceLost);
                    (self.ui.events)(UiEvent::ToastError(sound_output_failed()));
                    return;
                }
                AudioEvent::SwitchingToHls { url, at_byte } => {
                    self.switching_to_hls(&url, at_byte);
                    return;
                }
                AudioEvent::RefusedAhead { url, at_byte } => {
                    self.refused_ahead(&url, at_byte);
                    return;
                }
                AudioEvent::Refused { url, at_byte } => {
                    if !self.current_refused(&url, at_byte) {
                        log!("stream URL refused (HTTP 403 at byte {at_byte}) of a track left");
                        return;
                    }
                    log!("stream URL refused (HTTP 403 at byte {at_byte}), resolving again");
                    // Where the sound stops: the engine's position now, not the last
                    // tick's, so the new stream plays on from there (a refused seek's
                    // position, or the start of a load not sounding yet, stays the player's).
                    self.tick();
                    Input::StreamExpired
                }
                AudioEvent::PreloadRefused { url, at_byte } => {
                    self.preload_refused(&url, at_byte);
                    return;
                }
                AudioEvent::Silences { url, silences } => {
                    self.silences_found(&url, &silences);
                    return;
                }
                AudioEvent::Error(failure) => {
                    log!("audio error: {failure}");
                    if failure.kind == FailKind::StreamServer {
                        self.streams.forget_loaded();
                    }
                    Input::AudioFailed {
                        failure,
                        position: self.audio.position(),
                    }
                }
            },
        };
        self.input(input);
    }
}
