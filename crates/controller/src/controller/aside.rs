//! Listening to one song beside the queue: an answer of an import, before it is chosen. The
//! player pauses and knows nothing of it. The song has a voice of its own, so it reaches no
//! history, no record of plays, no scrobbler and nobody outside, and the queue, its place and
//! the saved session stay as they are.
//!
//! What was playing goes on afterwards, from where it was, unless something else was asked
//! for meanwhile. In a room there is no listening beside it.

use std::time::{Duration, SystemTime};

use featherplay_audio::{AudioEngine, AudioEvent, StreamSource};
use featherplay_core::failure::{FailKind, Notice};
use featherplay_core::model::Track;
use featherplay_core::player::{Input, Status};
use featherplay_core::tr;
use featherplay_streams::{ResolveError, ResolvedStream};
use tokio::task::AbortHandle;

use super::resolver::Resolver;
use super::{Controller, Msg, UiEvent, no_sound_output, sound_output_failed, source};

/// A stream that ends sooner is asked for again.
const SPARE: Duration = Duration::from_secs(30);

/// The song listened to beside the queue, for the window.
#[derive(Clone, Debug, PartialEq)]
pub struct Aside {
    pub track: Track,
    /// Where it was when this was sent. It goes on from there while it `sounds`.
    pub at: Duration,
    pub sounds: bool,
}

pub(super) enum News {
    Resolved(Box<Result<ResolvedStream, ResolveError>>),
    Audio(u64, AudioEvent),
}

pub(super) struct Voice {
    /// Tells its news from those of the one before it.
    number: u64,
    shown: Aside,
    /// None until its stream is there.
    audio: Option<AudioEngine>,
    asked: Option<AbortHandle>,
    /// What the player had was playing.
    goes_on: bool,
}

impl Drop for Voice {
    fn drop(&mut self) {
        if let Some(asked) = &self.asked {
            asked.abort();
        }
    }
}

impl Controller {
    pub(super) fn listen(&mut self, track: Track) {
        if track.is_live() || self.together.in_room() {
            return;
        }
        let now = SystemTime::now();
        if self.player.rate_limit(&track.id, now).is_some() {
            self.aside_stopped(Notice::RateLimited.text());
            return;
        }
        let goes_on = match self.aside.take() {
            Some(before) => before.goes_on,
            None => self.player.wants_play(),
        };
        if self.player.wants_play() {
            self.input(Input::Toggle);
        }
        self.asides += 1;
        let number = self.asides;
        log!("listen to {} beside the queue", track.id.0);
        let kept = self.streams.usable_stream(&track.id);
        let here = kept.filter(|s| s.expires_at > now + SPARE).map(source);
        let asked = here.is_none().then(|| {
            let (resolver, tx, id) = (self.resolver.clone(), self.tx.clone(), track.id.clone());
            let ask = async move {
                let stream = Box::new(resolver.resolve(&id).await);
                let _ = tx.send(Msg::Aside(number, News::Resolved(stream)));
            };
            crate::task::spawn_boxed(ask).abort_handle()
        });
        self.aside = Some(Voice {
            number,
            shown: Aside {
                track,
                at: Duration::ZERO,
                sounds: false,
            },
            audio: None,
            asked,
            goes_on,
        });
        self.show_aside();
        if let Some(stream) = here {
            self.aside_plays(stream);
        }
    }

    /// What was playing goes on.
    pub(super) fn listened_enough(&mut self) {
        if self.aside.as_ref().is_some_and(|aside| aside.goes_on) {
            self.aside_over();
            // The queue's own pending stream may have failed during the preview.
            if self.player.status() == &Status::Paused {
                self.input(Input::Toggle);
            }
        } else {
            self.aside_over();
        }
    }

    /// Something else plays or pauses now.
    pub(super) fn aside_over(&mut self) {
        if self.aside.take().is_some() {
            self.show_aside();
        }
    }

    pub(super) fn aside_seek(&mut self, to: Duration) {
        if let Some(aside) = &mut self.aside
            && let Some(audio) = &aside.audio
        {
            audio.seek(to);
            aside.shown.at = to;
            self.show_aside();
        }
    }

    pub(super) fn aside_audio(&self) -> Option<&AudioEngine> {
        self.aside.as_ref()?.audio.as_ref()
    }

    pub(super) fn aside_volume(&self, value: f32) {
        if let Some(audio) = self.aside_audio() {
            audio.set_volume(value);
        }
    }

    fn show_aside(&self) {
        let shown = self.aside.as_ref().map(|aside| aside.shown.clone());
        (self.ui.events)(UiEvent::Aside(shown.map(Box::new)));
    }

    fn aside_plays(&mut self, stream: StreamSource) {
        let Some(number) = self.aside.as_ref().map(|aside| aside.number) else {
            return;
        };
        match self.beside(number) {
            Ok(audio) => {
                self.headphones.install_profiles(&audio);
                audio.prepare_output();
                audio.set_volume(self.slider_volume());
                self.sound_like_settings(&audio);
                audio.load(stream, Duration::ZERO);
                audio.play();
                if let Some(aside) = &mut self.aside {
                    aside.audio = Some(audio);
                }
            }
            Err(e) => {
                log!("listen: no voice: {e}");
                self.aside_stopped(sound_output_failed());
            }
        }
    }

    fn beside(&self, number: u64) -> Result<AudioEngine, String> {
        let tx = self.tx.clone();
        let tell = move |load, event| {
            let _ = tx.send(Msg::Aside(number, News::Audio(load, event)));
        };
        let folder = self.paths.cache.join("tmp");
        let runtime = tokio::runtime::Handle::current();
        let device = self.settings.output_device.as_deref();
        match &self.resolver {
            #[cfg(feature = "test-support")]
            Resolver::Fake(_) => Ok(AudioEngine::new_null_for_session(
                device, folder, runtime, tell,
            )),
            Resolver::Live(_) => AudioEngine::for_session(device, folder, runtime, tell),
        }
    }

    /// The same failure would affect the queue. Leave it paused for Play.
    fn aside_stopped(&mut self, why: &'static str) {
        self.aside_over();
        (self.ui.events)(UiEvent::ToastError(why));
    }

    fn aside_failed(&mut self, why: &'static str) {
        (self.ui.events)(UiEvent::ToastError(why));
        self.listened_enough();
    }

    pub(super) fn aside_news(&mut self, number: u64, news: News) {
        let Some(aside) = self.aside.as_mut().filter(|aside| aside.number == number) else {
            return;
        };
        let cannot = || tr!("This song can't be played now");
        let (load, event) = match news {
            News::Resolved(stream) => {
                aside.asked = None;
                match *stream {
                    Ok(stream) => self.aside_plays(source(&stream)),
                    Err(e) if e.is_rate_limit() => {
                        self.player.note_rate_limit(
                            aside.shown.track.id.clone(),
                            Some(SystemTime::now()),
                            super::notice::failure(&e),
                        );
                        self.aside_stopped(Notice::RateLimited.text());
                    }
                    Err(e) => {
                        log!("listen: no stream: {e}");
                        self.aside_failed(cannot());
                    }
                }
                return;
            }
            News::Audio(load, event) => (load, event),
        };
        let Some(audio) = &aside.audio else { return };
        if !audio.accepts_event(load, &event) {
            return;
        }
        let at = audio.position();
        match event {
            AudioEvent::Started => aside.shown.sounds = true,
            AudioEvent::Buffering(on) => aside.shown.sounds = !on,
            AudioEvent::Skipped => {}
            AudioEvent::Ended => return self.listened_enough(),
            // The engine paused on purpose. Never resume the queue on another output.
            AudioEvent::DeviceLost | AudioEvent::OutputSwitched => {
                return self.aside_stopped(super::output_changed());
            }
            AudioEvent::NoDevice => return self.aside_stopped(no_sound_output()),
            AudioEvent::OutputFailed(e) => {
                log!("listen: no output: {e}");
                return self.aside_stopped(sound_output_failed());
            }
            AudioEvent::Error(f) if f.kind == FailKind::RateLimited => {
                self.player.note_rate_limit(
                    aside.shown.track.id.clone(),
                    Some(SystemTime::now()),
                    f,
                );
                return self.aside_stopped(Notice::RateLimited.text());
            }
            AudioEvent::Error(f) if f.kind == FailKind::ProxyLogin => {
                return self.aside_stopped(Notice::ProxyLogin.text());
            }
            AudioEvent::Refused { .. } | AudioEvent::Error(_) => {
                log!("listen: the stream broke off");
                return self.aside_failed(cannot());
            }
            AudioEvent::Live(_)
            | AudioEvent::Joined
            | AudioEvent::RefusedAhead { .. }
            | AudioEvent::SwitchingToHls { .. }
            | AudioEvent::PlayingHls { .. }
            | AudioEvent::PreloadRefused { .. }
            | AudioEvent::Silences { .. }
            | AudioEvent::OutputChanged(_) => return,
        }
        aside.shown.at = at;
        self.show_aside();
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::super::tests::{offline, track};
    use super::*;
    use featherplay_integrations::UiCommand;
    use featherplay_store::Paths;

    async fn preview(home: &std::path::Path) -> Controller {
        let mut c = offline(Paths::from_home(home)).await;
        c.input(Input::Enqueue(vec![track("song")]));
        assert!(c.player.wants_play());
        c.listen(track("preview"));
        assert!(!c.player.wants_play());
        assert!(c.aside.is_some());
        c.session_file.flush();
        c
    }

    #[tokio::test]
    async fn a_preview_opens_with_the_queues_headphone_comparison() {
        use crate::controller::headphones::{HeadphoneAction, HeadphoneEdit};

        async fn open(audio: &AudioEngine) {
            audio.prepare_output();
            tokio::time::timeout(Duration::from_secs(3), async {
                while audio.active_output().local_key().is_none() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
        }

        let home = crate::test_home("preview-headphones");
        let mut c = offline(Paths::from_home(&home)).await;
        open(&c.audio).await;
        c.audio_output_changed(c.audio.active_output());
        let output = c.audio.active_output().local_key().unwrap().to_owned();
        let edit = |edit| HeadphoneAction::Edit {
            output: output.clone(),
            edit,
        };
        c.headphone_action(edit(HeadphoneEdit::Choose {
            vendor: "Sennheiser".into(),
            model: "HD 600".into(),
            curve_id: None,
        }));
        let tuned = c.audio.active_headphone_correction();
        assert_ne!(tuned, featherplay_audio::HeadphoneCorrection::off());
        for original in [true, false] {
            c.headphone_action(edit(HeadphoneEdit::SetCompare(original)));
            let main = c.audio.active_headphone_correction();
            assert_eq!(main != tuned, original);
            let preview = c.beside(1).unwrap();
            c.headphones.install_profiles(&preview);
            open(&preview).await;
            assert_eq!(preview.active_headphone_correction(), main);
        }
    }

    /// One song can still be resolving when the other starts. A rate limit
    /// on either request must leave the queue waiting for Play.
    #[tokio::test]
    async fn a_rate_limit_during_an_import_preview_waits_for_play() {
        for on_preview in [false, true] {
            let home = crate::test_home("limited-preview");
            let mut c = preview(&home).await;
            let song = track("song").id;
            let e = featherplay_streams::classify_failure(
                1,
                "ERROR: HTTP Error 429: Too Many Requests",
            );
            assert!(e.is_rate_limit());
            if on_preview {
                c.aside_news(c.asides, News::Resolved(Box::new(Err(e))));
                let id = track("preview").id;
                c.hint_id(id.clone());
                assert!(c.streams.resolve_of(&id).is_none());
            } else {
                let n = c.streams.resolve_of(&song).unwrap();
                c.message(Msg::Resolved(song.clone(), n, Err(e)));
                assert!(!c.player.wants_play());
                c.listened_enough();
                assert!(
                    c.streams.resolve_of(&song).is_none(),
                    "asked again after 429"
                );
                c.listen(track("song"));
            }
            assert!(c.aside.is_none());
            assert!(
                !c.player.wants_play(),
                "resumed after 429, preview={on_preview}"
            );
            assert_eq!(c.player.queue().current().unwrap().id, song);
            c.session_file.flush();
        }
    }

    #[tokio::test]
    async fn an_external_pause_during_a_preview_leaves_both_songs_paused() {
        let home = crate::test_home("pause-preview");
        let mut c = preview(&home).await;
        c.api_command(UiCommand::Pause);
        assert!(c.aside.is_none());
        assert!(!c.player.wants_play());
    }

    #[tokio::test]
    async fn losing_the_output_while_a_preview_loads_cancels_it() {
        let home = crate::test_home("pending-preview");
        let mut c = preview(&home).await;
        c.message(Msg::Audio(0, AudioEvent::DeviceLost));
        assert!(c.aside.is_none());
        assert!(!c.player.wants_play());
    }

    #[tokio::test]
    async fn losing_the_preview_output_never_restarts_the_queue() {
        for event in [
            AudioEvent::DeviceLost,
            AudioEvent::OutputSwitched,
            AudioEvent::NoDevice,
            AudioEvent::OutputFailed("gone".into()),
        ] {
            let home = crate::test_home("lost-preview");
            let mut c = preview(&home).await;
            let number = c.asides;
            let audio = c.beside(number).unwrap();
            c.aside.as_mut().unwrap().audio = Some(audio);
            c.aside_news(number, News::Audio(0, event));
            assert!(c.aside.is_none());
            assert!(!c.player.wants_play());
        }
    }
}
