//! A refusal can arrive well before the decoder runs out of file bytes. Keep
//! feeding the same ring until the replacement piece is ready or the file ends.

use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use featherplay_core::failure::{FailKind, Failure};
use featherplay_core::model::HLS_MIME;
use featherplay_core::sync::LockExt;
use rodio::{ChannelCount, SampleRate};
use tokio::runtime::Handle;

use super::hls::{Hls, Load};
use super::{BATCH, Fetch, VoiceShared, live};
use crate::StreamSource;
use crate::decoder::Decoder;
use crate::engine::Msg;
use crate::http::{ErrorSlot, refused_at};
use crate::media::{Media, Viewer};

enum Track {
    File {
        decoder: Box<Decoder>,
        master: Option<String>,
        pending: Option<Load>,
    },
    Playlist {
        decoder: Box<Hls>,
        refused: Option<Failure>,
    },
}

pub(super) struct Song<'a> {
    track: Track,
    rt: &'a Handle,
    voice: &'a VoiceShared,
    tx: &'a Sender<Msg>,
    error: ErrorSlot,
    pub viewer: Option<(Viewer, u64)>,
}

fn recover(error: Failure, refused: &Option<Failure>) -> Failure {
    if matches!(
        error.kind,
        FailKind::RateLimited | FailKind::ProxyLogin | FailKind::Network
    ) {
        return error;
    }
    refused.clone().unwrap_or(error)
}

impl<'a> Song<'a> {
    pub fn open(
        voice: &'a VoiceShared,
        src: &StreamSource,
        fetch: &'a Fetch,
        tx: &'a Sender<Msg>,
    ) -> Result<Option<Self>, Failure> {
        let rt = fetch.rt.handle();
        let error = ErrorSlot::default();
        let mut refused = None;
        let mut viewer = None;
        let track = if src.mime == HLS_MIME {
            None
        } else {
            let backup = src.hls.is_some();
            let id = voice.id;
            let send = tx.clone();
            let tell = Box::new(move |at_byte| {
                let _ = send.send(Msg::Refused {
                    voice: id,
                    at_byte,
                    backup,
                });
            });
            let opened = voice.until_stop(
                rt,
                Media::open(
                    src,
                    &fetch.client,
                    &fetch.tmp_dir,
                    &fetch.heads,
                    error.clone(),
                    Some(tell),
                ),
            );
            let Some(opened) = opened else {
                return Ok(None);
            };
            let file = opened.and_then(|open| {
                let _ = voice.stages.opened.set((Instant::now(), open.at_hand));
                viewer = Some((open.media.viewer(), open.len));
                *voice.cancel.lock_or_recover() = open.cancel;
                if voice.stopped.load(Ordering::SeqCst) {
                    return Err(Failure::other("playback stopped"));
                }
                Decoder::open(open.media, open.len, &src.mime).map_err(|e| {
                    error
                        .lock_or_recover()
                        .take()
                        .unwrap_or_else(|| Failure::other(e))
                })
            });
            match file {
                Ok(decoder) => Some(Track::File {
                    decoder: Box::new(decoder),
                    master: src.hls.clone(),
                    pending: None,
                }),
                Err(e) if backup && refused_at(&e.detail).is_some() => {
                    // There was no running download to report a first-byte refusal.
                    if viewer.is_none() {
                        let _ = tx.send(Msg::Refused {
                            voice: id,
                            at_byte: 0,
                            backup,
                        });
                    }
                    refused = Some(e);
                    viewer = None;
                    None
                }
                Err(e) => return Err(e),
            }
        };
        let track = match track {
            Some(file) => file,
            None => {
                let master = src.hls.as_ref().unwrap_or(&src.url);
                let load = Load::start(rt, master.clone(), Duration::ZERO);
                let rate = SampleRate::new(live::RATE).unwrap();
                let decoder = Hls::start(load, rt, voice, rate, Duration::ZERO)
                    .map_err(|e| recover(e, &refused))?;
                if refused.is_some() {
                    let _ = tx.send(Msg::PlayingHls { voice: voice.id });
                }
                let _ = voice.stages.opened.set((Instant::now(), false));
                Track::Playlist {
                    decoder: Box::new(decoder),
                    refused,
                }
            }
        };
        Ok(Some(Self {
            track,
            rt,
            voice,
            tx,
            error,
            viewer,
        }))
    }

    pub fn format(&self) -> (ChannelCount, SampleRate) {
        match &self.track {
            Track::File { decoder, .. } => (decoder.channels(), decoder.sample_rate()),
            Track::Playlist { .. } => (
                ChannelCount::new(2).unwrap(),
                SampleRate::new(live::RATE).unwrap(),
            ),
        }
    }

    pub fn take_error(&self) -> Option<Failure> {
        self.error.lock_or_recover().take()
    }

    pub fn seek(&mut self, to: Duration) -> Result<(), Failure> {
        match &mut self.track {
            Track::File { decoder, .. } => {
                let result = decoder.try_seek(to);
                if self.switch(to, true, &[])? {
                    return Ok(());
                }
                result.map_err(|e| {
                    self.take_error().unwrap_or_else(|| {
                        Failure::other(format!("seek to {:.1} s failed: {e}", to.as_secs_f64()))
                    })
                })
            }
            Track::Playlist { decoder, refused } => decoder
                .seek(self.rt, self.voice, to)
                .map_err(|e| recover(e, refused)),
        }
    }

    pub fn fill(&mut self, out: &mut Vec<f32>) -> Result<bool, Failure> {
        if let Track::File {
            decoder,
            master,
            pending,
        } = &mut self.track
        {
            let more = decoder.fill(out, BATCH);
            if master.is_none() && pending.is_none() {
                return Ok(more);
            }
            let at = Decoder::position(decoder);
            if !self.switch(at, !more, out)? {
                return Ok(more);
            }
        }
        let Track::Playlist { decoder, refused } = &mut self.track else {
            unreachable!()
        };
        decoder
            .fill(self.rt, self.voice, out)
            .map_err(|e| recover(e, refused))
    }

    fn switch(&mut self, to: Duration, wait: bool, file: &[f32]) -> Result<bool, Failure> {
        let Track::File {
            decoder,
            master,
            pending,
        } = &mut self.track
        else {
            return Ok(false);
        };
        if pending.is_none()
            && master.is_some()
            && self
                .error
                .lock_or_recover()
                .as_ref()
                .is_some_and(|e| refused_at(&e.detail).is_some())
        {
            *pending = master.take().map(|m| Load::start(self.rt, m, to));
        }
        let Some(load) = pending.take_if(|job| wait || job.ready()) else {
            return Ok(false);
        };
        let result = Hls::start(load, self.rt, self.voice, decoder.sample_rate(), to);
        match result {
            Ok(mut hls) if decoder.channels().get() == 2 => {
                hls.align(file);
                self.viewer = None;
                self.track = Track::Playlist {
                    decoder: Box::new(hls),
                    refused: self.take_error(),
                };
                let _ = self.tx.send(Msg::PlayingHls {
                    voice: self.voice.id,
                });
                Ok(true)
            }
            Err(e) if matches!(e.kind, FailKind::RateLimited | FailKind::ProxyLogin) => Err(e),
            Err(e) if e.kind == FailKind::Network => {
                // Drain the file as usual, then report the lost connection at the gap.
                *self.error.lock_or_recover() = Some(e);
                Ok(false)
            }
            _ => {
                // A failed backup leaves the original failure for the controller at the gap.
                if let Some(at_byte) = self
                    .error
                    .lock_or_recover()
                    .as_ref()
                    .and_then(|e| refused_at(&e.detail))
                {
                    let _ = self.tx.send(Msg::Refused {
                        voice: self.voice.id,
                        at_byte,
                        backup: false,
                    });
                }
                Ok(false)
            }
        }
    }
}
