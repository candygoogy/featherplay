//! A quality change leaves the playing voice alone. Nothing prepared under
//! the old choice, including an answer still in flight, can supply the next load.

use super::{Controller, Streams, stop_where};
use featherplay_core::player::Input;
use featherplay_store::StreamingQuality;
use featherplay_streams::{Quality, Via, premium_format};

impl Streams {
    pub(in crate::controller) fn using_premium(&self) -> bool {
        self.quality == StreamingQuality::Premium
    }

    fn select(&mut self, choice: StreamingQuality) -> Quality {
        self.quality = match choice {
            StreamingQuality::Premium if !self.premium => StreamingQuality::High,
            other => other,
        };
        match self.quality {
            StreamingQuality::Standard => Quality::Standard,
            StreamingQuality::High => Quality::High,
            StreamingQuality::Premium => Quality::Premium,
        }
    }
}

impl Controller {
    pub(in crate::controller) fn playing_format(
        &self,
    ) -> Option<crate::controller::SoundPathFormat> {
        self.streams.loaded_for(&self.current_id()?)?;
        self.streams.loaded_format
    }

    pub(in crate::controller) fn playing_hls(&mut self, url: &str) {
        if let Some((_, src)) = &self.streams.loaded
            && src.url == url
        {
            self.streams.loaded_format = Some(crate::controller::SoundPathFormat::new(
                self.streams.quality,
                234,
                0,
            ));
            self.push_state();
        }
    }

    /// A refusal for a track left since must leave the current one playing.
    pub(in crate::controller) fn current_refused(
        &mut self,
        url: &str,
        at_byte: u64,
    ) -> Option<Input> {
        let (id, loaded) = self.streams.whose_refusal(url, self.current_id());
        let loaded = loaded && self.player.live().is_none();
        if let Some(id) = id {
            // The re-resolve must not get the same URL back from the cache.
            self.streams.forget_url(url);
            self.tell_refused(&id, url, at_byte);
            if !loaded {
                // A track left since: its stream kept aside goes.
                self.input(Input::StreamsDropped(vec![id]));
            }
        }
        self.check_health();
        if !loaded {
            log!("stream URL refused (HTTP 403 at byte {at_byte}) of a track left");
            return None;
        }
        log!("stream URL refused (HTTP 403 at byte {at_byte}), resolving again");
        self.streams.loaded_format = None;
        // Use the exact position at the refusal, retaining any unfinished seek.
        self.tick();
        Some(if premium_format(url).is_some() {
            Input::FormatRefused
        } else {
            Input::StreamExpired
        })
    }

    pub(in crate::controller) fn restore_quality(&mut self) {
        if self.settings.streaming_quality == StreamingQuality::Premium
            && let Some(api) = &self.api
            && let Some(cache) = self.ui.catalog.library_cache(&self.ui.catalog.source())
        {
            self.streams.premium = cache.last_premium(&api.identity().key()) == Some(true);
        }
        self.resolver
            .set_quality(self.streams.select(self.settings.streaming_quality));
    }

    pub(in crate::controller) fn premium_available(&mut self, available: bool) {
        self.streams.premium = available;
        self.apply_quality();
    }

    pub(in crate::controller) fn apply_quality(&mut self) {
        self.update_streams(false);
    }

    pub(in crate::controller) fn stream_account_changed(&mut self) {
        self.streams.premium = false;
        self.aside_over();
        self.update_streams(true);
        if self.api.is_some() {
            self.retry_refused();
        }
    }

    fn update_streams(&mut self, account_changed: bool) {
        let s = &mut self.streams;
        let old = s.quality;
        let next = s.select(self.settings.streaming_quality);
        if !account_changed && s.quality == old {
            return;
        }
        self.resolver.set_quality(next);
        let mut gone = Vec::new();
        s.cache.retain(|(id, stream)| {
            if account_changed && stream.via != Via::NativeSigned {
                return true;
            }
            gone.push(id.clone());
            false
        });
        s.restored.retain(|id| !gone.contains(id));
        s.unsaved.retain(|id| !gone.contains(id));
        let reload =
            account_changed && s.loaded_signed && (!s.loaded_heard || !self.player.wants_play());
        self.audio.retain_preloads(
            s.cache
                .iter()
                .map(|(_, stream)| stream.url.clone())
                .collect(),
        );
        s.failed.clear();
        s.page_failed.clear();
        s.page.clear();
        s.waiting.clear();
        s.page_waiting.clear();
        s.refused_preloads.clear();
        s.mark_changed();
        let mut prepared = stop_where(&mut s.running, |r| r.hint.is_some());
        prepared.extend(gone.iter().cloned());
        let waiting = stop_where(&mut s.running, |_| true);
        if reload {
            self.audio.pause();
            self.clear_loaded();
            self.input(Input::StreamExpired);
        }
        self.streams_dropped(gone);
        for id in waiting {
            if let Some(input) = self.resolve(id) {
                self.input(input);
            }
        }
        // The restored song still waits for its first Play.
        let first = self.current_id().filter(|id| prepared.contains(id));
        if first.is_some() && self.streams.loaded.is_none() {
            self.prepare_restored();
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
#[tokio::test]
async fn switching_identity_at_high_retires_signed_streams_and_late_answers() {
    use super::tests::{HOURS, id, stream};
    use crate::catalog::Source;
    use crate::controller::{AccountAction, tests::offline};
    use featherplay_ytm::{Identity, YtMusic};
    use std::time::SystemTime;

    let home = crate::test_home("switch-streams");
    let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
    let api = YtMusic::resume("SAPISID=a", &Identity::default(), "1.2").unwrap();
    c.api = Some(api.clone());
    c.ui.catalog.set(Source::Live(api));
    let generation = c.ui.catalog.stream_account().unwrap().0;
    let now = SystemTime::now();
    let mut signed = stream(HOURS);
    signed.via = featherplay_streams::Via::NativeSigned;
    signed.url.push_str("?c=WEB_REMIX");
    c.streams.done(&id("signed"), Some(&signed), &[]);
    c.streams.done(&id("ordinary"), Some(&stream(HOURS)), &[]);
    c.streams.want(&id("late"), now);
    let old = c.streams.resolve_of(&id("late")).unwrap();
    let next = Identity::new(2, None).unwrap();
    c.account_action(AccountAction::SwitchIdentity(next.clone()));
    assert_eq!(c.api.as_ref().unwrap().identity(), &next);
    assert!(c.ui.catalog.stream_account().unwrap().0 > generation);
    assert!(c.streams.fresh(&id("ordinary"), now).is_some());
    assert_eq!(
        (
            c.streams.fresh(&id("signed"), now).is_some(),
            c.streams.stale_answer(&id("late"), old, &Ok(signed))
        ),
        (false, true)
    );
}

/// Pages and streams of one login must not go on for another that answers first.
#[cfg(all(test, feature = "test-support"))]
#[tokio::test]
async fn a_start_without_a_connection_remembers_whose_login_it_was() {
    use crate::catalog::Source;
    use featherplay_ytm::{Identity, YtMusic};

    let home = crate::test_home("unreachable-login");
    let paths = featherplay_store::Paths::from_home(&home);
    let c = crate::controller::tests::offline(paths).await;
    let catalog = &c.ui.catalog;
    let (main, brand) = (Identity::default(), Identity::new(2, None).unwrap());
    catalog.set_unreachable("SAPISID=a", main.clone());
    for (cookies, identity, same) in [
        ("SAPISID=a", &main, true),
        ("SAPISID=a", &brand, false),
        ("SAPISID=b", &brand, false),
    ] {
        let before = catalog.login();
        let api = YtMusic::resume(cookies, identity, "1.2").unwrap();
        catalog.set(Source::Live(api));
        assert_eq!(catalog.login() == before, same, "{cookies} {identity:?}");
        catalog.set(Source::Unreachable);
    }
}

#[cfg(all(test, feature = "test-support"))]
#[tokio::test]
async fn an_abandoned_file_is_not_fetched_for_previous() {
    use super::tests::{HOURS, id, stream};
    use crate::controller::{source, tests::offline};
    use std::time::Duration;

    let home = crate::test_home("abandoned-file");
    let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut a = stream(HOURS);
    a.url = format!("http://{}/file", listener.local_addr().unwrap());
    a.hls = Some("https://example.invalid/master".into());
    c.streams.done(&id("a"), Some(&a), &[]);
    c.loaded(id("a"), source(&a), true);
    let file_format = c.streams.loaded_format;
    c.switching_to_hls(&a.url, 1 << 20);
    assert!(c.streams.get(&id("a")).is_none());
    let switching = c.streams.loaded_format;
    c.playing_hls(&a.url);
    assert_eq!(c.streams.loaded_format.unwrap().itag, 234);
    c.loaded(id("b"), source(&stream(HOURS)), false);
    let fetched = tokio::time::timeout(Duration::from_secs(1), listener.accept())
        .await
        .is_ok();
    assert_eq!((switching, fetched), (file_format, false));
}

#[cfg(all(test, feature = "test-support"))]
#[tokio::test]
async fn premium_replaces_preloads_only_while_available() {
    use super::tests::{HOURS, id, stream};
    use crate::controller::{
        Msg,
        resolver::{Offline, Resolver},
        tests::{offline, track},
    };
    use featherplay_audio::AudioEvent;
    use std::sync::Arc;
    use std::time::SystemTime;

    let home = crate::test_home("quality");
    let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
    c.settings.streaming_quality = StreamingQuality::Premium;
    let now = SystemTime::now();
    let song = id("song");
    let next = id("next");
    let mut saved = c.player.session();
    saved.queue = vec![track("song")].into();
    c.player.handle(Input::Restore(saved));
    c.streams.done(&song, Some(&stream(HOURS)), &[]);
    c.streams.want(&next, now);
    let old = c.streams.resolve_of(&next).unwrap();
    c.apply_quality();
    assert!(c.streams.get(&song).is_some());
    c.premium_available(true);
    assert_eq!(c.streams.quality, StreamingQuality::Premium);
    assert!(c.streams.get(&song).is_none());
    assert!(
        c.streams.resolve_of(&song).is_some(),
        "the first Play waits"
    );
    assert!(c.streams.stale_answer(&next, old, &Ok(stream(HOURS))));
    assert!(c.streams.resolve_of(&next).is_some());
    c.action(crate::controller::Action::Prepare(vec![(id("row"), None)]));
    c.action(crate::controller::Action::Prefetch {
        id: id("hover"),
        track: None,
    });
    assert!(c.streams.resolve_of(&id("hover")).is_none());
    c.streams.prepare_while(true, now);
    assert!(c.streams.start_hints().is_empty());
    let resolver = Arc::new(Offline::default());
    c.resolver = Resolver::Fake(resolver.clone());
    for itag in [774, 141] {
        let mut premium = stream(HOURS);
        premium.via = Via::NativeSigned;
        premium.itag = itag;
        premium.url.push_str(&format!("?itag={itag}&c=WEB_REMIX"));
        c.streams.done(&next, Some(&premium), &[]);
        let url = premium.url;
        let event = AudioEvent::PreloadRefused {
            url: url.clone(),
            at_byte: 1 << 20,
        };
        c.message(Msg::Audio(0, event));
        assert_eq!(
            resolver.refusals.lock().unwrap().pop(),
            Some((next.clone(), url, 1 << 20))
        );
    }
    c.streams.done(&next, Some(&stream(HOURS)), &[]);
    c.premium_available(false);
    assert_eq!(c.streams.quality, StreamingQuality::High);
    assert!(c.streams.get(&next).is_none());
    assert_eq!(c.settings.streaming_quality, StreamingQuality::Premium);
}
