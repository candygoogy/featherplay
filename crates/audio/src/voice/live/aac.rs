//! Each fragment initializes an MP4 reader. The AAC decoder (and its overlap
//! between frames) survives until a verified discontinuity.
use super::{Fault, RATE};
use std::io::{Cursor, ErrorKind};
use symphonia::core::{
    audio::{AudioBufferRef, Signal},
    codecs::{CODEC_TYPE_AAC, Decoder},
    errors::Error,
    io::MediaSourceStream,
    probe::Hint,
    units::TimeBase,
};
use symphonia::default::codecs::AacDecoder;

// Symphonia gives each fresh MP4 reader a local timeline. Also check the
// absolute decode time carried by the fragment, in 44.1 kHz ticks.
fn atom<'a>(mut data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    while data.len() >= 8 {
        let size = u32::from_be_bytes(data[..4].try_into().ok()?) as usize;
        let payload = data.get(8..size)?;
        if &data[4..8] == kind {
            return Some(payload);
        }
        data = &data[size..];
    }
    None
}

pub(super) fn timestamp(data: &[u8]) -> Option<u64> {
    let traf = atom(atom(data, b"moof")?, b"traf")?;
    let tfdt = atom(traf, b"tfdt")?;
    // Bound `trun`'s sample count before handing the fragment to Symphonia:
    // without per-sample flags, Symphonia loops `sample_count` times with no cap.
    if let Some(trun) = atom(traf, b"trun") {
        let count = u32::from_be_bytes(trun.get(4..8)?.try_into().ok()?);
        if count > 6 * RATE {
            return None;
        }
    }
    match tfdt.first()? {
        1 => Some(u64::from_be_bytes(tfdt.get(4..12)?.try_into().ok()?)),
        0 => Some(u32::from_be_bytes(tfdt.get(4..8)?.try_into().ok()?).into()),
        _ => None,
    }
}

/// Whether the sizes stated in the boxes of `data` are at most `most`, the fragment's own.
/// Symphonia sets that much memory aside for a sample, a handler name or a tag before it
/// reads it, and memory the system can't give ends the process.
fn sizes_fit(mut data: &[u8], most: usize, tags: bool, depth: u8) -> bool {
    let be = |b: &[u8], at: usize| {
        let word = b.get(at..).and_then(|b| b.first_chunk());
        word.map_or(0, |w| u32::from_be_bytes(*w) as usize)
    };
    while data.len() >= 8 && depth < 8 {
        let kind = &data[4..8];
        let Some(body) = data.get(8..be(data, 0)) else {
            // Audio can run to the end, or be cut off. Its samples are read one by one.
            return kind == b"mdat";
        };
        let inside = |body, tags| sizes_fit(body, most, tags, depth + 1);
        let flags = be(body, 0);
        let bit = |n: usize| flags >> n & 1;
        let fits = match kind {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"mvex" | b"udta" | b"moof"
            | b"traf" => inside(body, false),
            b"meta" => inside(body.get(4..).unwrap_or_default(), false),
            b"ilst" => inside(body, true),
            b"trex" => be(body, 16) <= most,
            b"tfhd" => bit(4) == 0 || be(body, 8 + 8 * bit(0) + 4 * (bit(1) + bit(3))) <= most,
            b"stsz" => body[4.min(body.len())..]
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                // The second word counts the samples.
                .all(|(i, size)| i == 1 || be(size, 0) <= most),
            b"trun" => {
                let entry = 4 * (bit(8) + bit(9) + bit(10) + bit(11));
                let first = 8 + 4 * (bit(0) + bit(2)) + 4 * bit(8);
                let count = be(body, 4);
                // Without entries Symphonia goes through `count` samples with no end.
                count <= 6 * RATE as usize
                    && (bit(9) == 0 || (0..count).all(|i| be(body, first + i * entry) <= most))
            }
            _ => !tags || inside(body, false),
        };
        if !fits {
            return false;
        }
        data = &data[8 + body.len()..];
    }
    depth < 8
}

#[derive(Default)]
pub(super) struct Aac {
    decoder: Option<AacDecoder>,
    pub start: u64,
    next_time: Option<u64>,
}

impl Aac {
    pub fn followed_by(&self, bytes: &[u8]) -> bool {
        self.next_time.is_some() && self.next_time == timestamp(bytes)
    }

    pub fn decode(&mut self, bytes: Vec<u8>) -> Result<Vec<f32>, Fault> {
        let start = timestamp(&bytes).ok_or(Fault::Unsupported)?;
        if !crate::decoder::mp4_tables_fit(&bytes) || !sizes_fit(&bytes, bytes.len(), false, 0) {
            return Err(Fault::Unsupported);
        }
        if self.next_time.is_some_and(|t| t != start) {
            return Err(Fault::Gap);
        }
        // Symphonia's MP4 reader can panic on malformed atoms (e.g. unchecked descriptor
        // length subtraction in `esds`). Catch unwinds so a damaged fragment returns
        // `Fault::Unsupported` without corrupting decoder state or unwinding the live loop.
        let mut decoder = self.decoder.take();
        let (decoder, fresh) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let pcm = decode_inner(&mut decoder, bytes, "m4a", 6)?;
            Ok((decoder, pcm))
        }))
        .map_err(|_| Fault::Unsupported)??;
        let frames = fresh.len() / 2;
        // Boundaries can move by several packets. Still require a full live fragment.
        if frames < 4 * RATE as usize {
            return Err(Fault::Unsupported);
        }
        let next = start.checked_add(frames as u64).ok_or(Fault::Unsupported)?;
        self.decoder = decoder;
        self.start = start;
        self.next_time = Some(next);
        Ok(fresh)
    }
}

pub(in crate::voice) fn packed(
    decoder: &mut Option<AacDecoder>,
    bytes: Vec<u8>,
) -> Option<Vec<f32>> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        decode_inner(decoder, bytes, "aac", 17)
    }))
    .ok()?
    .ok()
    .filter(|pcm| !pcm.is_empty())
}

fn decode_inner(
    decoder: &mut Option<AacDecoder>,
    bytes: Vec<u8>,
    ext: &str,
    seconds: usize,
) -> Result<Vec<f32>, Fault> {
    let source = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut reader = symphonia::default::get_probe()
        .format(
            Hint::new().with_extension(ext),
            source,
            &Default::default(),
            &Default::default(),
        )
        .map_err(|_| Fault::Unsupported)?
        .format;
    let track = reader.default_track().ok_or(Fault::Unsupported)?;
    let params = &track.codec_params;
    if params.codec != CODEC_TYPE_AAC || params.time_base != Some(TimeBase::new(1, RATE)) {
        return Err(Fault::Unsupported);
    }
    if decoder.is_none() {
        *decoder =
            Some(AacDecoder::try_new(params, &Default::default()).map_err(|_| Fault::Unsupported)?);
    }
    let codec = decoder.as_mut().ok_or(Fault::Unsupported)?;
    if codec.codec_params().extra_data != params.extra_data {
        return Err(Fault::Unsupported);
    }
    let mut fresh = Vec::with_capacity(12 * RATE as usize);
    loop {
        let packet = match reader.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(_) => return Err(Fault::Unsupported),
        };
        let AudioBufferRef::F32(buf) = codec.decode(&packet).map_err(|_| Fault::Unsupported)?
        else {
            return Err(Fault::Unsupported);
        };
        if buf.spec().rate != RATE
            || buf.spec().channels.count() != 2
            || packet.ts() != (fresh.len() / 2) as u64
            || packet.dur() != buf.frames() as u64
            || fresh.len() / 2 + buf.frames() > seconds * RATE as usize
        {
            return Err(Fault::Unsupported);
        }
        for (&l, &r) in buf.chan(0).iter().zip(buf.chan(1)) {
            if !l.is_finite() || !r.is_finite() {
                return Err(Fault::Unsupported);
            }
            fresh.extend_from_slice(&[l, r]);
        }
    }
    Ok(fresh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn boxed(kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
        let size = (8 + bytes.len() as u32).to_be_bytes();
        [size.as_slice(), kind, bytes].concat()
    }

    const STATION: &[u8] = include_bytes!("../../../tests/fixtures/station.m4a");
    const FRAGMENTS: &[&[u8]] = &[
        STATION,
        include_bytes!("../../../tests/fixtures/overs.m4a"),
        include_bytes!("../../../tests/fixtures/sweep-a.m4a"),
        include_bytes!("../../../tests/fixtures/sweep-b.m4a"),
        include_bytes!("../../../tests/fixtures/tone-10s-frag.m4a"),
    ];
    const STATION_SAMPLES: usize = 2 * 216 * 1024;

    fn decode_proptest_config() -> ProptestConfig {
        let mut cfg = ProptestConfig::default();
        if std::env::var_os("PROPTEST_CASES").is_none() {
            cfg.cases = 32;
        }
        cfg
    }

    #[test]
    fn unchanged_fixture_decodes_consistently_and_oversized_table_counts_are_refused() {
        let mut aac = Aac::default();
        let pcm = aac.decode(STATION.to_vec()).unwrap();
        assert_eq!(pcm.len(), STATION_SAMPLES);
        assert!(pcm.iter().all(|s| s.is_finite()));

        // A huge count in any sample table or `trun` must be refused without allocating or looping.
        for (tag, count_offset) in [
            (b"stts", 12usize),
            (b"stsc", 12),
            (b"stsz", 16),
            (b"stco", 12),
            (b"trun", 12),
        ] {
            let mut bad = STATION.to_vec();
            let pos = bad.windows(4).position(|w| w == tag).unwrap() - 4;
            bad[pos + count_offset..pos + count_offset + 4]
                .copy_from_slice(&u32::MAX.to_be_bytes());
            assert_eq!(
                Aac::default().decode(bad),
                Err(Fault::Unsupported),
                "tag {}",
                std::str::from_utf8(tag).unwrap()
            );
        }
    }

    #[test]
    fn a_stated_size_above_the_fragments_own_is_refused() {
        for whole in FRAGMENTS {
            assert!(sizes_fit(whole, whole.len(), false, 0));
        }
        let words = |w: &[u32]| w.iter().flat_map(|w| w.to_be_bytes()).collect::<Vec<_>>();
        let fits = |path: &[&[u8; 4]], body: &[u32]| {
            let inner = path.iter().rfold(words(body), |b, kind| boxed(kind, &b));
            sizes_fit(&inner, 100, false, 0)
        };
        for (size, fine) in [(100, true), (101, false), (u32::MAX, false)] {
            assert_eq!(
                fits(&[b"moov", b"mvex", b"trex"], &[0, 1, 1, 0, size, 0]),
                fine
            );
            // Behind a base offset, a description and a duration.
            let tfhd = [0x1b, 1, 0, 0, 1, 1024, size];
            assert_eq!(fits(&[b"moof", b"traf", b"tfhd"], &tfhd), fine);
            // The second sample, behind an offset, the first one's flags and a duration.
            let trun = [0x305, 2, 0, 0, 1024, 9, 1024, size];
            assert_eq!(fits(&[b"moof", b"traf", b"trun"], &trun), fine);
            let stbl: [&[u8; 4]; 5] = [b"moov", b"trak", b"mdia", b"minf", b"stbl"];
            let stsz = [stbl.as_slice(), &[b"stsz"]].concat();
            assert_eq!(fits(&stsz, &[0, size, 7_000]), fine);
            assert_eq!(fits(&stsz, &[0, 0, 2, 9, size]), fine);
        }
        assert!(!fits(&[b"moof", b"traf", b"trun"], &[0, 6 * RATE + 1]));

        // A name or a tag longer than the box round it.
        let mut name = boxed(
            b"moov",
            &boxed(b"trak", &boxed(b"mdia", &boxed(b"hdlr", &[0; 24]))),
        );
        let mut tag = boxed(b"ilst", &boxed(b"\xa9nam", &boxed(b"data", &[0; 8])));
        tag = boxed(
            b"moov",
            &boxed(b"udta", &boxed(b"meta", &[&[0; 4], &*tag].concat())),
        );
        for (bytes, kind) in [(&mut name, b"hdlr"), (&mut tag, b"data")] {
            assert!(sizes_fit(bytes, 100, false, 0));
            let at = bytes.windows(4).position(|w| w == kind).unwrap() - 4;
            bytes[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
            assert!(!sizes_fit(bytes, 100, false, 0));
        }
    }

    proptest! {
        #[test]
        fn absolute_time_survives_roundtrip_but_not_truncation(
            time in any::<u64>(), wide in any::<bool>(), prefix in prop::collection::vec(any::<u8>(),0..120)
        ) {
            let ticks = if wide { time } else { time & u64::from(u32::MAX) };
            let mut payload = vec![u8::from(wide), 0, 0, 0];
            payload.extend_from_slice(&ticks.to_be_bytes()[if wide { 0 } else { 4 }..]);
            let data = [boxed(b"free",&prefix),boxed(b"moof", &boxed(b"traf", &boxed(b"tfdt", &payload)))].concat();
            prop_assert_eq!(timestamp(&data), Some(ticks));
            for cut in 0..data.len() { prop_assert_eq!(timestamp(&data[..cut]), None); }
        }
    }

    proptest! {
        #![proptest_config(decode_proptest_config())]

        #[test]
        fn mutated_or_truncated_fragments_never_panic_or_overallocate(
            which in 0usize..FRAGMENTS.len(),
            cut in prop::option::of(0usize..90_000),
            edits in prop::collection::vec((any::<usize>(), any::<u8>()), 0..6),
            word_edit in prop::option::of((
                any::<usize>(),
                prop_oneof![
                    Just(0u32),
                    Just(1u32),
                    Just(0x00ff_ffffu32),
                    Just(0x7fff_ffffu32),
                    Just(u32::MAX),
                ],
            )),
        ) {
            let orig = FRAGMENTS[which];
            let mut bytes = orig.to_vec();
            if let Some((at, word)) = word_edit
                && bytes.len() >= 4
            {
                let i = at % (bytes.len() - 3);
                bytes[i..i + 4].copy_from_slice(&word.to_be_bytes());
            }
            for (at, byte) in edits {
                let len = bytes.len();
                bytes[at % len] = byte;
            }
            if let Some(len) = cut {
                bytes.truncate(len % (bytes.len() + 1));
            }
            let unchanged_station = which == 0 && bytes == STATION;
            let got = Aac::default().decode(bytes);
            if let Ok(pcm) = got {
                prop_assert_eq!(pcm.len() % 2, 0);
                // Damage near the end can leave a shorter part. The next one then starts afresh.
                prop_assert!((4 * RATE as usize..=6 * RATE as usize).contains(&(pcm.len() / 2)));
                prop_assert!(pcm.iter().all(|s| s.is_finite()));
                if unchanged_station {
                    prop_assert_eq!(pcm.len(), STATION_SAMPLES);
                }
            } else {
                prop_assert!(!unchanged_station);
            }
        }
    }
}
