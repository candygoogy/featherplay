//! A quality change leaves the playing voice alone. Nothing prepared under
//! the old choice, including an answer still in flight, can supply the next load.

use super::{Controller, Streams, stop_where};
use featherplay_core::player::Input;
use featherplay_store::StreamingQuality;
use featherplay_streams::Quality;

pub(super) fn premium_url(url: &str) -> bool {
    featherplay_streams::premium_format(url).is_some()
}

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
        Some(if premium_url(url) {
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
            self.streams.premium = cache.premium(&api.identity().key()) == Some(true);
        }
        self.resolver
            .set_quality(self.streams.select(self.settings.streaming_quality));
    }

    pub(in crate::controller) fn premium_available(&mut self, available: bool) {
        self.streams.premium = available;
        self.apply_quality();
    }

    pub(in crate::controller) fn apply_quality(&mut self) {
        let s = &mut self.streams;
        let old = s.quality;
        let next = s.select(self.settings.streaming_quality);
        if s.quality == old {
            return;
        }
        self.resolver.set_quality(next);
        let gone = s.cache.drain(..).map(|(id, _)| id).collect();
        s.restored.clear();
        s.unsaved.clear();
        s.failed.clear();
        s.page_failed.clear();
        s.page.clear();
        s.waiting.clear();
        s.page_waiting.clear();
        s.refused_preloads.clear();
        s.mark_changed();
        stop_where(&mut s.running, |r| r.hint.is_some());
        let waiting = stop_where(&mut s.running, |_| true);
        self.streams_dropped(gone);
        for id in waiting {
            if let Some(input) = self.resolve(id) {
                self.input(input);
            }
        }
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
    use crate::controller::tests::offline;
    use std::time::SystemTime;

    let home = crate::test_home("quality");
    let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
    c.settings.streaming_quality = StreamingQuality::Premium;
    let now = SystemTime::now();
    let song = id("song");
    let next = id("next");
    c.streams.done(&song, Some(&stream(HOURS)), &[]);
    c.streams.want(&next, now);
    let old = c.streams.resolve_of(&next).unwrap();
    c.apply_quality();
    assert!(c.streams.get(&song).is_some());
    c.premium_available(true);
    assert_eq!(c.streams.quality, StreamingQuality::Premium);
    assert!(c.streams.get(&song).is_none());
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
    c.streams.done(&next, Some(&stream(HOURS)), &[]);
    c.premium_available(false);
    assert_eq!(c.streams.quality, StreamingQuality::High);
    assert!(c.streams.get(&next).is_none());
    assert_eq!(c.settings.streaming_quality, StreamingQuality::Premium);
}
