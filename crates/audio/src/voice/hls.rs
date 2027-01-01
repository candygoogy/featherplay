//! Finite HLS from visionOS or IOS_PRODUCER. Only packed AAC is supported.

use std::sync::Arc;
use std::time::Duration;

use featherplay_core::failure::Failure;
use reqwest::{Client, Url};
use rodio::SampleRate;
use symphonia::default::codecs::AacDecoder;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use super::segment::{self, Error, Kind};
use super::{VoiceShared, live};
use crate::resample::Resampled;

const MAX_SPAN: Duration = Duration::from_secs(16);

struct Segment {
    start: Duration,
    span: Duration,
    url: Url,
}

fn address(raw: &str) -> Option<Url> {
    if raw.len() > 8192 {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    #[cfg(test)]
    if url.scheme() == "http" && url.host_str() == Some("127.0.0.1") {
        return Some(url);
    }
    featherplay_proxy::media_url(&url).then_some(url)
}

// The first 234 is often an automatic dub. Even DEFAULT can be a dub.
fn audio(master: &str) -> Option<Url> {
    let mut lines = master.lines();
    if lines.next()? != "#EXTM3U" {
        return None;
    }
    let mut best = None;
    for attrs in lines.filter_map(|l| l.strip_prefix("#EXT-X-MEDIA:")) {
        let quoted = |key: &str| {
            attrs
                .split_once(key)?
                .1
                .split_once('"')
                .map(|(value, _)| value)
        };
        if !attrs.split(',').any(|p| p == "TYPE=AUDIO") || quoted("GROUP-ID=\"") != Some("234") {
            continue;
        }
        let name = quoted("NAME=\"").unwrap_or("");
        if name.ends_with(" - original") {
            return address(quoted("URI=\"")?);
        }
        if name == "Default" || !attrs.contains("LANGUAGE=") && !name.contains("dubbed") {
            best = quoted("URI=\"");
        }
    }
    address(best?)
}

fn playlist(text: &str) -> Option<Vec<Segment>> {
    let mut lines = text.lines();
    if lines.next()? != "#EXTM3U" {
        return None;
    }
    let mut parts = Vec::new();
    let mut start = Duration::ZERO;
    let mut span = None;
    for line in lines {
        if line == "#EXT-X-ENDLIST" {
            return (!parts.is_empty() && span.is_none()).then_some(parts);
        }
        if let Some(value) = line.strip_prefix("#EXTINF:") {
            let secs = value.split_once(',')?.0.parse().ok()?;
            let d = Duration::try_from_secs_f64(secs).ok()?;
            if d.is_zero() || d > MAX_SPAN || span.replace(d).is_some() {
                return None;
            }
        } else if line.starts_with("#EXT-X-KEY:")
            || line.starts_with("#EXT-X-MAP:")
            || line.starts_with("#EXT-X-BYTERANGE:")
            || line == "#EXT-X-DISCONTINUITY"
        {
            return None;
        } else if !line.is_empty() && !line.starts_with('#') {
            if parts.len() >= 16_384 {
                return None;
            }
            let span = span.take()?;
            parts.push(Segment {
                start,
                span,
                url: address(line)?,
            });
            start += span;
        }
    }
    None
}

fn invalid() -> Failure {
    Failure::other("invalid HLS audio")
}

async fn get(http: &Client, url: Url, kind: Kind) -> Result<Vec<u8>, Failure> {
    match segment::read(http, url, kind).await {
        Ok(fragment) => Ok(fragment.bytes),
        Err(Error::Cut) => Err(Failure::network("HLS request failed")),
        Err(Error::Status(status)) => Err(crate::http::status_error(status, 0)),
        Err(Error::TooLarge | Error::NoSequence) => Err(invalid()),
    }
}

async fn read_list(http: &Client, url: Url) -> Result<String, Failure> {
    String::from_utf8(get(http, url, Kind::Playlist).await?).map_err(|_| invalid())
}

// The decoder takes one complete piece at a time. While it plays, only the next
// compressed piece is in flight. A seek or a skip drops that request.
struct Series {
    http: Client,
    parts: Vec<Segment>,
}

struct Piece {
    series: Arc<Series>,
    index: usize,
    bytes: Vec<u8>,
}

pub(super) struct Load {
    task: JoinHandle<()>,
    result: tokio::sync::oneshot::Receiver<Result<Piece, Failure>>,
}

impl Drop for Load {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Load {
    pub fn start(rt: &Handle, master: String, to: Duration) -> Self {
        Self::spawn(rt, async move {
            let http = segment::client().map_err(|_| invalid())?;
            let url = address(&master).ok_or_else(invalid)?;
            let audio = audio(&read_list(&http, url).await?).ok_or_else(invalid)?;
            let parts = playlist(&read_list(&http, audio).await?).ok_or_else(invalid)?;
            let series = Arc::new(Series { http, parts });
            let index = series.at(to);
            series.fetch(index).await
        })
    }

    fn spawn(
        rt: &Handle,
        f: impl Future<Output = Result<Piece, Failure>> + Send + 'static,
    ) -> Self {
        let (send, result) = tokio::sync::oneshot::channel();
        let task = crate::task::spawn_boxed(rt, async move {
            let _ = send.send(f.await);
        });
        Self { task, result }
    }

    pub fn ready(&self) -> bool {
        self.task.is_finished()
    }

    fn wait(mut self, rt: &Handle, voice: &VoiceShared) -> Result<Piece, Failure> {
        voice
            .until_stop(rt, &mut self.result)
            .ok_or_else(|| Failure::other("playback stopped"))?
            .map_err(|_| invalid())?
    }
}

impl Series {
    fn at(&self, to: Duration) -> usize {
        // The playlist times can differ from packet boundaries by one AAC frame.
        let from = to.saturating_sub(Duration::from_millis(30));
        self.parts
            .partition_point(|p| p.start <= from)
            .saturating_sub(1)
    }

    async fn fetch(self: Arc<Self>, index: usize) -> Result<Piece, Failure> {
        let bytes = get(&self.http, self.parts[index].url.clone(), Kind::Audio).await?;
        Ok(Piece {
            series: self,
            index,
            bytes,
        })
    }
}

// A packed segment starts with a syncsafe ID3 size and a PRIV timestamp in
// 90 kHz ticks. The playlist can round a start to the preceding video frame.
fn unpack(data: &mut Vec<u8>) -> Option<Option<Duration>> {
    let mut stamp = None;
    if data.starts_with(b"ID3") {
        let mut len = 0;
        for &b in data.get(6..10)? {
            if b >= 128 {
                return None;
            }
            len = len * 128 + usize::from(b);
        }
        let tag = data.get(10..10 + len)?;
        const OWNER: &[u8] = b"com.apple.streaming.transportStreamTimestamp\0";
        if let Some(i) = tag.windows(OWNER.len()).position(|s| s == OWNER) {
            let ticks = u64::from_be_bytes(*tag.get(i + OWNER.len()..)?.first_chunk()?);
            if ticks >= 1 << 33 {
                return None;
            }
            stamp = Some(Duration::from_secs_f64(ticks as f64 / 90_000.0));
        }
        data.drain(..10 + len);
    }
    data.starts_with(&[0xff, 0xf1]).then_some(stamp)
}

const AAC_FRAMES: usize = 1024;

// Packed AAC has no MP4 edit list. Count a leading packet as encoder
// priming only at a clear onset (at least 20 dB up from a quiet packet).
fn priming(pcm: &[f32]) -> f64 {
    let packets = pcm.as_chunks::<{ AAC_FRAMES * 2 }>().0;
    let [first, second, ..] = packets else {
        return 0.0;
    };
    let energy = |packet: &[f32]| packet.iter().map(|s| s * s).sum::<f32>();
    if energy(second) > energy(first) * 100.0 {
        AAC_FRAMES as f64 / f64::from(live::RATE)
    } else {
        0.0
    }
}

pub(super) struct Hls {
    series: Arc<Series>,
    decoder: Option<AacDecoder>,
    rate: SampleRate,
    next: Option<Load>,
    samples: Vec<f32>,
    pos: usize,
    shift: f64,
}

impl Hls {
    pub fn start(
        load: Load,
        rt: &Handle,
        voice: &VoiceShared,
        rate: SampleRate,
        to: Duration,
    ) -> Result<Self, Failure> {
        let piece = load.wait(rt, voice)?;
        let mut hls = Self {
            series: piece.series.clone(),
            decoder: None,
            rate,
            next: None,
            samples: Vec::new(),
            pos: 0,
            shift: 0.0,
        };
        hls.land(piece, rt, voice, to)?;
        Ok(hls)
    }

    pub fn align(&mut self, file: &[f32]) {
        let rate = self.rate.get() as usize;
        let at = aligned(file, &self.samples, self.pos, rate);
        self.shift += (at as f64 - self.pos as f64) / (rate * 2) as f64;
        self.pos = at;
    }

    pub fn seek(&mut self, rt: &Handle, voice: &VoiceShared, to: Duration) -> Result<(), Failure> {
        self.next = None;
        self.decoder = None;
        let load = Load::spawn(rt, self.series.clone().fetch(self.series.at(to)));
        self.land(load.wait(rt, voice)?, rt, voice, to)
    }

    fn land(
        &mut self,
        mut piece: Piece,
        rt: &Handle,
        voice: &VoiceShared,
        to: Duration,
    ) -> Result<(), Failure> {
        let index = self.series.at(to);
        // Decoding can advance into the following piece, never the preceding one.
        if index < piece.index || index > piece.index + 1 {
            piece = Load::spawn(rt, self.series.clone().fetch(index)).wait(rt, voice)?;
        }
        loop {
            let start = self.decode(rt, piece)?;
            let offset = (to.as_secs_f64() + self.shift - start.as_secs_f64()).max(0.0);
            let frames = (offset * f64::from(self.rate.get())).round() as u64;
            self.pos = frames.min(self.samples.len() as u64 / 2) as usize * 2;
            if self.pos < self.samples.len() {
                return Ok(());
            }
            let Some(load) = self.next.take() else {
                return Ok(());
            };
            piece = load.wait(rt, voice)?;
        }
    }

    fn decode(&mut self, rt: &Handle, mut piece: Piece) -> Result<Duration, Failure> {
        let index = piece.index;
        let segment = &self.series.parts[index];
        let expected = segment.start;
        let start = unpack(&mut piece.bytes)
            .ok_or_else(invalid)?
            .unwrap_or(expected);
        if start.abs_diff(expected) > Duration::from_secs(1) {
            return Err(invalid());
        }
        let mut pcm = live::aac::packed(&mut self.decoder, piece.bytes).ok_or_else(invalid)?;
        let rate = SampleRate::new(live::RATE).unwrap();
        let span = Duration::from_secs_f64(pcm.len() as f64 / (2 * live::RATE) as f64);
        if span.abs_diff(segment.span) > Duration::from_millis(100) {
            return Err(invalid());
        }
        if index == 0 && self.samples.is_empty() {
            self.shift = priming(&pcm);
        }
        // Only the last packet can contain encoder padding. Never trim
        // internal boundaries, where EXTINF can round to a video frame.
        if index + 1 == self.series.parts.len() {
            let end = (expected + segment.span).as_secs_f64() + self.shift;
            let frames = ((end - start.as_secs_f64()) * f64::from(live::RATE)).round() as usize;
            if frames > 0 && (1..AAC_FRAMES).contains(&(pcm.len() / 2).saturating_sub(frames)) {
                pcm.truncate(frames * 2);
            }
        }
        self.samples = if rate == self.rate {
            pcm
        } else {
            let mut converter = Resampled::new(pcm.into_iter(), rate, self.rate);
            std::iter::from_fn(|| converter.next()).flatten().collect()
        };
        self.pos = 0;
        self.next = (index + 1 < self.series.parts.len())
            .then(|| Load::spawn(rt, self.series.clone().fetch(index + 1)));
        Ok(start)
    }

    pub fn fill(
        &mut self,
        rt: &Handle,
        voice: &VoiceShared,
        out: &mut Vec<f32>,
    ) -> Result<bool, Failure> {
        while out.len() < super::BATCH {
            if self.pos == self.samples.len() {
                let Some(next) = self.next.take() else {
                    return Ok(false);
                };
                self.decode(rt, next.wait(rt, voice)?)?;
            }
            let end = (self.pos + super::BATCH - out.len()).min(self.samples.len());
            out.extend_from_slice(&self.samples[self.pos..end]);
            self.pos = end;
        }
        Ok(true)
    }
}

// Two encoders can trim different amounts at the start. Compare the last
// 20 ms of file audio with nearby stereo frames, staying on the clock if
// there's silence or no clear match. Only done once, on the decoder thread.
fn aligned(file: &[f32], piece: &[f32], pos: usize, rate: usize) -> usize {
    let len = (rate / 50) * 2;
    if file.len() < len || piece.len() < len {
        return pos;
    }
    let file = &file[file.len() - len..];
    let energy: f32 = file.iter().step_by(13).map(|x| x * x).sum();
    if energy < 0.0001 {
        return pos;
    }
    let mut best = pos;
    let mut score = 0.8;
    let radius = (rate / 10) * 2;
    let first = pos.saturating_sub(radius).max(len);
    for end in (first..=(pos + radius).min(piece.len())).step_by(2) {
        let mut other = 0.0;
        let mut dot = 0.0;
        for (x, y) in file.iter().zip(&piece[end - len..end]).step_by(13) {
            dot += x * y;
            other += y * y;
        }
        let similarity = 2.0 * dot / (energy + other);
        let value = similarity - 0.01 * end.abs_diff(pos) as f32 / radius as f32;
        if value > score {
            score = value;
            best = end;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn seeking_back_during_startup_keeps_the_earlier_piece() {
        let rt = crate::stream_tests::one_worker_rt();
        let rt = rt.handle();
        let voice = VoiceShared::new(1, String::new());
        let load = Load::start(
            rt,
            crate::stream_tests::two_piece_playlist(),
            Duration::from_secs(7),
        );
        let rate = SampleRate::new(44_100).unwrap();
        let mut hls = Hls::start(load, rt, &voice, rate, Duration::from_secs(2)).unwrap();
        let mut out = Vec::new();
        let mut frames = 0;
        loop {
            out.clear();
            let more = hls.fill(rt, &voice, &mut out).unwrap();
            frames += out.len() / 2;
            if !more {
                break;
            }
        }
        assert!(frames.abs_diff(8 * 44_100) < 3_528, "{frames} frames");
    }

    #[test]
    fn hls_finds_the_same_sound_either_side_of_the_clock() {
        let signal: Vec<f32> = (0..50_000)
            .map(|i| (i as f32 * i as f32 * 0.000021).sin())
            .collect();
        let file = &signal[16_000..20_000];
        for pos in [14_000, 20_000, 26_000] {
            assert_eq!(aligned(file, &signal, pos, 48_000), 20_000);
            assert_eq!(aligned(&[0.0; 4096], &signal, pos, 48_000), pos);
        }
    }

    proptest! {
        #[test]
        fn hls_preserves_piece_order_and_rejects_foreign_hosts(
            spans in prop::collection::vec(1_u32..15_000, 1..16),
            at in any::<prop::sample::Index>(),
            bad in prop::sample::select(vec![
                "https://notgooglevideo.com/a", "https://x.googlevideo.com.evil.org/a",
                "http://x.googlevideo.com/a", "https://user@x.googlevideo.com/a",
                "https://x.googlevideo.com:8443/a", "file:///local", "https://127.0.0.1/a"
            ]),
            noise in ".{0,80}",
        ) {
            let i = at.index(spans.len());
            let mut list = "#EXTM3U\n".to_string();
            for (n, &span) in spans.iter().enumerate() {
                list.push_str(&format!("#EXTINF:{:.3},\nhttps://rr.googlevideo.com/{n}\n", f64::from(span) / 1000.));
            }
            list.push_str("#EXT-X-ENDLIST\n");
            let parsed = playlist(&list).expect("a finite playlist");
            prop_assert_eq!(parsed.len(), spans.len());
            let start: u32 = spans[..i].iter().sum();
            prop_assert_eq!(parsed[i].start, Duration::from_millis(start.into()));
            let target = format!("https://rr.googlevideo.com/{i}\n");
            let invalid = list.replace(&target, &format!("{bad}\n"));
            prop_assert!(playlist(&invalid).is_none());
            let _ = playlist(&noise);
            let mut segment = b"ID3\x04\0\0".to_vec();
            segment.extend_from_slice(noise.as_bytes());
            let _ = unpack(&mut segment);
        }
    }
}
