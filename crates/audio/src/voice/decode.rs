//! The decoder thread: opens the stream, decodes ahead into the ring, and does the seeks and
//! the scans, so the audio thread never waits.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::time::Instant;

use featherplay_core::failure::Failure;
use featherplay_core::sync::{CondvarExt, LockExt};
use rodio::Sample;

use super::{BATCH, Controls, UNKNOWN, VoiceShared};
use crate::StreamSource;
use crate::decoder::Decoder;
use crate::download::OnRefused;
use crate::engine::{AudioRuntime, Msg};
use crate::head::HeadCache;
use crate::http::ErrorSlot;
use crate::media::{Media, Opened};
use crate::silence::{Skip, SkipSilence, Trimmer};

pub(crate) enum Source {
    Song(StreamSource),
    Station(super::LiveSource, super::LiveCursor),
}

impl Source {
    pub fn song(&self) -> Option<&StreamSource> {
        match self {
            Self::Song(s) => Some(s),
            Self::Station(..) => None,
        }
    }
}

/// What a decoder thread opens its stream with.
pub(crate) struct Fetch {
    pub rt: AudioRuntime,
    pub client: reqwest::Client,
    pub tmp_dir: PathBuf,
    pub heads: HeadCache,
}

/// The decoder thread opens `src`, sends `Msg::Ready` once the mixer can start, and
/// decodes ahead until the ring is full. It holds `fetch.rt` so a cancelled download can
/// still wind down after the engine is gone. With `silences_known` the app already has
/// the track's silences, so it isn't scanned for them.
pub(crate) fn spawn(
    id: u64,
    src: Source,
    fetch: Fetch,
    controls: Arc<Controls>,
    tx: Sender<Msg>,
    silences_known: bool,
    music_end: Option<std::time::Duration>,
) -> Arc<VoiceShared> {
    let mut voice = VoiceShared::new(id, src.song().map(|s| s.url.clone()).unwrap_or_default());
    voice.station = src.song().is_none();
    let shared = Arc::new(voice);
    if silences_known {
        shared.silences_known();
    }
    if let Some(end) = music_end {
        shared.set_music_end(end);
    }
    shared.set_level(crate::loudness_gain(src.song().and_then(|s| s.loudness_db)));
    let v = shared.clone();
    let err_tx = tx.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("{DECODER_THREAD}{id}"))
        .spawn(move || {
            featherplay_platform::thread::raise_priority();
            // A panic in the decoder (a malformed stream the demuxer didn't expect) fails
            // the voice as an error would, instead of leaving it loading for good.
            let _guard = PanicGuard { voice: &v, tx: &tx };
            let result = match src {
                Source::Song(src) => decode(&v, &src, &fetch, &controls, &tx),
                Source::Station(source, cursor) => {
                    return super::live::play(&v, source, cursor, fetch.rt, &tx);
                }
            };
            if let Err(e) = result {
                v.failed.store(true, Ordering::Relaxed);
                let _ = tx.send(Msg::VoiceError {
                    voice: v.id,
                    msg: e,
                });
            }
        });
    if let Err(e) = spawned {
        shared.failed.store(true, Ordering::Relaxed);
        let _ = err_tx.send(Msg::VoiceError {
            voice: id,
            msg: Failure::other(format!("decoder thread: {e}")),
        });
    }
    shared
}

/// What the decoder threads' names start with. A panic there fails its song and nothing else
/// (`PanicGuard`), which the crash files leave out.
pub const DECODER_THREAD: &str = "featherplay-decode-";

/// Report an unwind without keeping an engine sender alive after the thread exits.
struct PanicGuard<'a> {
    voice: &'a VoiceShared,
    tx: &'a Sender<Msg>,
}

impl Drop for PanicGuard<'_> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        self.voice.failed.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Msg::VoiceError {
            voice: self.voice.id,
            msg: Failure::other("decoder: the decoder thread panicked"),
        });
    }
}

fn decode(
    v: &Arc<VoiceShared>,
    src: &StreamSource,
    fetch: &Fetch,
    controls: &Controls,
    tx: &Sender<Msg>,
) -> Result<(), Failure> {
    #[cfg(test)]
    if src.url.ends_with("#panic") {
        panic!("a decoder panic, for tests");
    }
    let error = ErrorSlot::default();
    let Fetch {
        rt,
        client,
        tmp_dir,
        heads,
    } = fetch;
    let refused_tx = tx.clone();
    let voice = v.id;
    let on_refused: OnRefused = Box::new(move |at_byte| {
        // Fails only if the engine thread is gone.
        let _ = refused_tx.send(Msg::Refused { voice, at_byte });
    });
    // A skip can arrive while a cold connection, head claim or retry is pending,
    // before there is a Download to cancel. Drop that request immediately.
    let opened = rt.handle().block_on(async {
        tokio::select! {
            biased;
            () = v.opening_stop.notified() => None,
            result = Media::open(src, client, tmp_dir, heads, error.clone(), Some(on_refused)) => Some(result),
        }
    });
    let Some(opened) = opened else { return Ok(()) };
    let Opened {
        media,
        len,
        cancel,
        at_hand,
    } = opened?;
    let _ = v.stages.opened.set((Instant::now(), at_hand));
    // For the tail scan, while crossfade is on; done once the stream is known not to have
    // one (no length) or after one try with the whole file there.
    let viewer = media.viewer();
    let mut scanned = src.duration.is_none();
    // Skip silence's whole-track scan (`scan`): started once, while the mode is on.
    let mut silences_started = false;
    *v.cancel.lock_or_recover() = cancel;
    if v.stopped.load(Ordering::SeqCst) {
        return Ok(());
    }
    let take_error = || error.lock_or_recover().take();
    let mut dec = Decoder::open(media, len, &src.mime)
        .map_err(|e| take_error().unwrap_or_else(|| Failure::other(e)))?;
    let (channels, rate) = (dec.channels(), dec.sample_rate());
    v.set_format(channels, rate);
    let Some(slots) = v.slots.get() else {
        return Err(Failure::other("decoder: no ring"));
    };
    let _ = v.stages.ready.set(Instant::now());
    #[cfg(not(target_os = "linux"))]
    let _ = tx.send(Msg::Ready { voice });
    #[cfg(target_os = "linux")]
    let mut start = Some(Msg::Ready { voice });

    let mut batch: Vec<Sample> = Vec::with_capacity(BATCH);
    // What goes into the ring next (the batch after skip silence), and how much of it has.
    let mut out: Vec<Sample> = Vec::with_capacity(BATCH);
    let mut sent = 0;
    // Silence dropped just before `out[skip.at]`.
    let mut skip: Option<Skip> = None;
    let mut trimmer = Trimmer::new(channels, rate);
    let ch = channels.get() as usize;
    // The decoder reached the end of the stream (until the next seek).
    let mut at_end = false;
    loop {
        #[cfg(target_os = "linux")]
        if let Some(msg) = start.take_if(|_| v.can_start(slots, channels, rate, controls.speed())) {
            let _ = tx.send(msg);
        }
        // About to wait with the ring full (or the stream read): time for the tail scan,
        // which never waits on the network. Seeks wait meanwhile (~0.1 s).
        let idle = v.room(slots) < BATCH as u64 || (at_end && sent == out.len());
        if !scanned
            && idle
            && controls.crossfade.load(Ordering::Relaxed)
            && v.music_end_ms.load(Ordering::Relaxed) == UNKNOWN
            && let Some(tail_media) = viewer.open(len)
        {
            scanned = true;
            let length = src.duration.unwrap_or_default();
            if let Some(end) =
                crate::tail::music_end(tail_media, len, &src.mime, length, &v.stopped)
            {
                v.set_music_end(end);
            }
        }
        // Then skip silence's scan, on a thread of its own.
        if !silences_started
            && idle
            && controls.skip_silence.load(Ordering::Relaxed) != SkipSilence::Off.to_u8()
            && !v.silences_known.load(Ordering::Relaxed)
            && let Some(scan_media) = viewer.open(len)
        {
            silences_started = true;
            crate::scan::spawn(v.clone(), scan_media, len, src.mime.clone(), tx.clone());
        }
        // Wait for a seek, room in the ring, or stop.
        let seek = {
            let mut g = v.seek.lock_or_recover();
            loop {
                if v.stopped.load(Ordering::SeqCst) {
                    return Ok(());
                }
                if let Some(s) = g.take() {
                    break Some(s);
                }
                if (sent < out.len() || !at_end) && v.room(slots) >= BATCH as u64 {
                    break None;
                }
                g = v.cv.wait_or_recover(g);
            }
        };
        if let Some((to, seq)) = seek {
            // May block on the network for a cold seek; the ring keeps playing what it has
            // until the audio thread reaches the new position, then the source outputs
            // silence (starved) until the samples arrive.
            let error = match dec.try_seek(to) {
                Ok(()) => {
                    let to_frame = (to.as_secs_f64() * rate.get() as f64).round() as u64;
                    v.publish_seek(to_frame);
                    at_end = false;
                    // What's waiting is from before the seek.
                    out.clear();
                    sent = 0;
                    skip = None;
                    trimmer.seeked(to_frame);
                    None
                }
                Err(e) => Some(take_error().unwrap_or_else(|| {
                    Failure::other(format!("seek to {:.1} s failed: {e}", to.as_secs_f64()))
                })),
            };
            // A preload may have sent Ready already. Loading it at a saved position
            // discards that buffer, so now SeekDone is what lets the mixer start.
            // A later seek replaces that reply. Errors still go out immediately.
            #[cfg(target_os = "linux")]
            if v.ramp_in.load(Ordering::Relaxed)
                && v.attach.load(Ordering::SeqCst) == 0
                && !matches!(start, Some(Msg::Ready { .. }))
            {
                start = None;
                if error.is_none() {
                    start = Some(Msg::SeekDone { voice, seq, error });
                    continue;
                }
            }
            let _ = tx.send(Msg::SeekDone { voice, seq, error });
            continue;
        }

        if sent == out.len() {
            let_go_of_room(&mut out);
            batch.clear();
            at_end = !dec.fill(&mut batch, BATCH);
            let mode = SkipSilence::from_u8(controls.skip_silence.load(Ordering::Relaxed));
            sent = 0;
            if mode == SkipSilence::Off && trimmer.is_idle() {
                std::mem::swap(&mut batch, &mut out);
                trimmer.passed();
            } else {
                out.clear();
                skip = trimmer.feed(mode, v.can_skip(), &batch, &mut out);
                if at_end {
                    let (last, tail) = trimmer.finish(mode, v.can_skip(), &mut out);
                    skip = skip.or(last);
                    v.trimmed_tail.store(tail, Ordering::Relaxed);
                }
            }
        }
        // As much as fits, in whole frames; a skip is told just before its sample goes in.
        let room = v.room(slots) as usize;
        let upto = (sent + room / ch * ch).min(out.len());
        if let Some(s) = skip.filter(|s| s.at <= upto) {
            v.push(slots, &out[sent..s.at]);
            v.mark_skip(s.frames);
            sent = s.at;
            skip = None;
        }
        v.push(slots, &out[sent..upto]);
        if upto > sent && v.stages.filled.get().is_none() {
            let _ = v.stages.filled.set(Instant::now());
        }
        sent = upto;
        if at_end && sent == out.len() {
            let error = take_error();
            v.mark_end(error.is_some());
            if let Some(msg) = error {
                let _ = tx.send(Msg::VoiceError { voice: v.id, msg });
            }
        }
    }
}

/// `out`, all sent, gives back the room a silence held back by skip silence took when it went
/// on in one go (up to 1.5 s, a 1 MB buffer at 48 kHz stereo): a batch's is kept. Rare, so
/// the allocation it costs the next such silence is nothing.
fn let_go_of_room(out: &mut Vec<Sample>) {
    if out.capacity() > 2 * BATCH {
        *out = Vec::with_capacity(BATCH);
    }
}
