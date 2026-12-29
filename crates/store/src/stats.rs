//! The play record: one JSON line per song heard 5 s (`player::Effect::Listened`), appended
//! to `{config}/stats/plays-YYYY-MM.jsonl` (the UTC month of its start) when the song is
//! left. Kept for the stats page; nothing is sent anywhere. The song playing has its line in
//! a file of its own until then ([`keep_playing`]), for a start after a crash or a power cut.
//!
//! Reading is tolerant: a line that isn't a record (damaged, cut short by a crash, without an
//! id) is skipped, unknown fields are ignored, and so is a line of a newer layout (`v` above
//! [`VERSION`]). An unknown `type`, `end` or `from.kind` reads as `Other`, so adding a value
//! needs no new `v`.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use featherplay_core::model::VideoType;
use featherplay_core::scrobble::play_threshold;
use serde::{Deserialize, Serialize};

use crate::{Paths, atomic};

/// The layout this build writes. Raise it only for a change older builds would misread.
pub const VERSION: u32 = 1;

/// One song heard, as it was left.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayRecord {
    pub v: u32,
    /// When it started, in seconds since 1970 (UTC).
    pub start: i64,
    /// The local time's offset from UTC then, in minutes, so hours stay right across DST
    /// and travel.
    pub tz: i16,
    /// The queue entry's id.
    pub id: String,
    /// The id that played, when another (a music video's song version).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play: Option<String>,
    /// The id the list showed, when another (the video a song version plays for).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<String>,
    pub title: String,
    pub artists: Vec<Artist>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<Album>,
    /// The song's length in seconds, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<u32>,
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
    /// Seconds listened: seeks, pauses and stalls not counted. (Lines from before `song`
    /// have the seconds of the song here, whatever the speed.)
    pub heard: u32,
    /// Seconds of the song heard, when another than `heard`: it played at another speed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub song: Option<u32>,
    pub end: End,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Source>,
    /// The account's identity key when signed in ("" for the cookies' own); none signed out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    /// Where a line brought in came from ([`BROUGHT_IN`]): none for featherplay's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
}

/// `src` of a listen brought in from ListenBrainz.
pub const BROUGHT_IN: &str = "lb";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Artist {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Album {
    pub id: String,
    pub title: String,
}

/// Where the queue came from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub kind: FromKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FromKind {
    Album,
    Playlist,
    Artist,
    History,
    SavedSongs,
    Radio,
    Autoplay,
    #[default]
    #[serde(other)]
    Other,
}

/// The track's video type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Song,
    MusicVideo,
    UserVideo,
    Episode,
    #[default]
    #[serde(other)]
    Other,
}

impl From<VideoType> for Kind {
    fn from(t: VideoType) -> Kind {
        match t {
            VideoType::Song => Kind::Song,
            VideoType::MusicVideo => Kind::MusicVideo,
            VideoType::UserVideo => Kind::UserVideo,
            VideoType::Episode => Kind::Episode,
            VideoType::Other | VideoType::Room => Kind::Other,
        }
    }
}

/// How the song was left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Ended,
    Next,
    Previous,
    Picked,
    Stopped,
    Quit,
    #[default]
    #[serde(other)]
    Other,
}

impl PlayRecord {
    /// The song's key for the tops: the id that played.
    pub fn song_key(&self) -> &str {
        self.play.as_deref().unwrap_or(&self.id)
    }

    /// Counts as a play: 30 s of the song heard, or nine tenths of a shorter one
    /// (`scrobble::play_threshold`). A listen brought in is one.
    pub fn is_play(&self) -> bool {
        if self.src.is_some() {
            return true;
        }
        let length = self.duration.map(|d| Duration::from_secs(d.into()));
        Duration::from_secs(self.song.unwrap_or(self.heard).into()) >= play_threshold(length)
    }

    /// The record as one line, without its newline.
    pub fn to_line(&self) -> String {
        // Plain data with string keys: serialising can't fail.
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The records' folder.
pub fn dir(paths: &Paths) -> PathBuf {
    paths.config.join("stats")
}

/// Minimal fields of a play record needed to build the all-time index without materialising
/// titles, thumbnails, sources or other display fields.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct IndexRecord {
    pub v: u32,
    pub start: i64,
    pub tz: i16,
    pub id: String,
    pub play: Option<String>,
    pub artists: Vec<Artist>,
    pub album: Option<IndexAlbum>,
    pub duration: Option<u32>,
    pub heard: u32,
    pub song: Option<u32>,
    pub src: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct IndexAlbum {
    pub id: String,
}

impl IndexRecord {
    /// The song's key for the tops: the id that played.
    pub fn song_key(&self) -> &str {
        self.play.as_deref().unwrap_or(&self.id)
    }

    /// Counts as a play (`PlayRecord::is_play`).
    pub fn is_play(&self) -> bool {
        if self.src.is_some() {
            return true;
        }
        let length = self.duration.map(|d| Duration::from_secs(d.into()));
        Duration::from_secs(self.song.unwrap_or(self.heard).into()) >= play_threshold(length)
    }
}

/// Upper line-buffer capacity kept across files after an unusually long line.
const LINE_BUF_MAX_RETAIN: usize = 64 * 1024;

// Month filenames have four-digit UTC years. An impossible first play
// would make All time try to build a bar for every year since then.
fn readable(version: u32, id: &str, start: i64) -> bool {
    (1..=VERSION).contains(&version) && !id.is_empty() && (0..=9999).contains(&month_of(start).0)
}

/// Reads one line into a lean `IndexRecord`: `None` for anything that isn't a valid record.
pub fn parse_index_line(line: &str) -> Option<IndexRecord> {
    let r: IndexRecord = serde_json::from_str(line).ok()?;
    readable(r.v, &r.id, r.start).then_some(r)
}

/// Streams every readable record in `dir` (oldest month first) into `visit` using a single
/// reused line buffer, avoiding loading multi-year history into RAM.
pub fn visit_index(dir: &Path, mut visit: impl FnMut(IndexRecord)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut months: Vec<(i64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let (y, m) = month_in_name(name.to_str()?)?;
            let start = days_from_civil(y, m, 1) * 86_400;
            Some((start, e.path()))
        })
        .collect();
    months.sort();
    let mut buf = Vec::new();
    for (_, path) in months {
        let Ok(file) = File::open(path) else {
            continue;
        };
        let mut reader = BufReader::new(file);
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    if let Ok(line) = std::str::from_utf8(&buf)
                        && let Some(rec) = parse_index_line(line)
                    {
                        visit(rec);
                    }
                }
                Err(_) => break,
            }
        }
        if buf.capacity() > LINE_BUF_MAX_RETAIN {
            buf = Vec::new();
        }
    }
}

/// Reads one line: `None` for anything that isn't a record this build can read.
pub fn parse_line(line: &str) -> Option<PlayRecord> {
    let r: PlayRecord = serde_json::from_str(line).ok()?;
    readable(r.v, &r.id, r.start).then_some(r)
}

/// The records in a month file's bytes, in their order, past any that can't be read.
pub fn parse(bytes: &[u8]) -> Vec<PlayRecord> {
    bytes
        .split(|&b| b == b'\n')
        .filter_map(|l| std::str::from_utf8(l).ok())
        .filter_map(parse_line)
        .collect()
}

/// Appends `r` to its month's file. A file left without its last newline (a crash mid-line)
/// gets one first, so the damage stays on that line.
pub fn append(dir: &Path, r: &PlayRecord) -> io::Result<()> {
    append_all(dir, std::slice::from_ref(r))
}

/// Streams every readable record in `dir` that started in `[from, to)` (UTC seconds),
/// oldest month first, reusing a single line buffer. Months that can't be read give none.
pub fn visit_range(dir: &Path, from: i64, to: i64, mut visit: impl FnMut(PlayRecord)) {
    if from >= to {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut months: Vec<(i64, PathBuf, bool)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let (y, m) = month_in_name(name.to_str()?)?;
            let start = days_from_civil(y, m, 1) * 86_400;
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            let end = days_from_civil(ny, nm, 1) * 86_400;
            let partial = start < from || end > to;
            (start < to && end > from).then(|| (start, e.path(), partial))
        })
        .collect();
    months.sort();
    let mut buf = Vec::new();
    for (_, path, partial) in months {
        let Ok(file) = File::open(path) else {
            continue;
        };
        let mut reader = BufReader::new(file);
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    if partial && skip_by_prefix(&buf, from, to) {
                        continue;
                    }
                    if let Ok(line) = std::str::from_utf8(&buf)
                        && let Some(rec) = parse_line(line)
                        && (from..to).contains(&rec.start)
                    {
                        visit(rec);
                    }
                }
                Err(_) => break,
            }
        }
        if buf.capacity() > LINE_BUF_MAX_RETAIN {
            buf = Vec::new();
        }
    }
}

/// Fast path for the exact prefix written by PlayRecord::to_line. Only inspect
/// the timestamp, bounded by the longest i64 and its comma. Leave all other
/// layouts to Serde, including positional records. Serde rejects duplicate
/// start fields, so no later value can put a skipped record back in range.
fn skip_by_prefix(line: &[u8], from: i64, to: i64) -> bool {
    let Some(rest) = line.strip_prefix(br#"{"v":1,"start":"#) else {
        return false;
    };
    let Some(end) = rest.iter().take(21).position(|&b| b == b',') else {
        return false;
    };
    std::str::from_utf8(&rest[..end])
        .ok()
        .and_then(|s| s.parse::<i64>().ok())
        .is_some_and(|start| !(from..to).contains(&start))
}

/// The records that started in `[from, to)` (UTC seconds), oldest month first. Months that
/// can't be read give none.
pub fn load(dir: &Path, from: i64, to: i64) -> Vec<PlayRecord> {
    let mut out = Vec::new();
    visit_range(dir, from, to, |r| out.push(r));
    out
}

/// The month files in `dir`. A folder that can't be listed is not an empty one.
fn month_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut months = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_str().and_then(month_in_name).is_some() {
            months.push(entry.path());
        }
    }
    Ok(months)
}

/// Removes every record ("Clear listening stats"), the playing song's with them. A file that
/// can't be removed doesn't keep the others from going; the first such error is returned.
pub fn clear(dir: &Path) -> io::Result<()> {
    let playing = forget_playing(dir);
    let removed = month_files(dir)?.into_iter().map(fs::remove_file);
    removed.fold(playing, |all, one| all.and(one))
}

/// The most of `playing.json` that's read: one line.
const PLAYING_MAX: usize = 64 * 1024;

/// The line of the song playing now.
fn playing_file(dir: &Path) -> PathBuf {
    dir.join("playing.json")
}

/// Keeps `r`, the song playing now as if it were left here, in place of the last one kept.
pub fn keep_playing(dir: &Path, r: &PlayRecord) -> io::Result<()> {
    crate::write_atomic(&playing_file(dir), r.to_line().as_bytes())
}

/// The song that was playing when it was last kept; `None` for a missing file, for one that
/// isn't a record and for a start no month's file has (a four-digit year, `month_in_name`).
pub fn playing(dir: &Path) -> Option<PlayRecord> {
    kept(&crate::read_cache(&playing_file(dir), PLAYING_MAX).ok()?)
}

fn kept(bytes: &[u8]) -> Option<PlayRecord> {
    parse_line(std::str::from_utf8(bytes).ok()?)
}

/// `playing` for the start, which waits for another program that has the file open, as the
/// session's load does. An error when it didn't let go: this run then leaves the file alone.
pub fn playing_at_start(dir: &Path) -> io::Result<Option<PlayRecord>> {
    let path = playing_file(dir);
    let read = || match crate::read_cache(&path, PLAYING_MAX) {
        // Too long for a record, so none.
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(Vec::new()),
        read => read,
    };
    let r = atomic::parse_or_set_aside(
        &path,
        atomic::PATIENCE,
        atomic::held_by_another,
        read,
        |bytes| Ok(kept(bytes)),
    );
    if atomic::is_held(&path) {
        return Err(io::ErrorKind::ResourceBusy.into());
    }
    Ok(r.flatten())
}

/// The song playing is no longer kept.
pub fn forget_playing(dir: &Path) -> io::Result<()> {
    match fs::remove_file(playing_file(dir)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

impl PlayRecord {
    /// `other` is the same listen, whatever was heard of it by then: one song starts at a time.
    pub fn same_listen(&self, other: &PlayRecord) -> bool {
        self.start == other.start && self.id == other.id && self.src == other.src
    }
}

/// Rewrites each month without the lines `drop` picks (atomically, a file at a time); a month
/// left empty goes. Lines this build can't read stay as they are.
pub fn retain(dir: &Path, drop: impl Fn(&PlayRecord) -> bool) -> io::Result<()> {
    for path in month_files(dir)? {
        let bytes = fs::read(&path)?;
        let mut kept = Vec::with_capacity(bytes.len());
        let mut dropped = false;
        for line in bytes.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            if std::str::from_utf8(line)
                .ok()
                .and_then(parse_line)
                .is_some_and(|r| drop(&r))
            {
                dropped = true;
            } else {
                kept.extend_from_slice(line);
                kept.push(b'\n');
            }
        }
        if kept.is_empty() {
            fs::remove_file(&path)?;
        } else if dropped {
            crate::write_atomic(&path, &kept)?;
        }
    }
    Ok(())
}

/// Appends `rows` to their months' files, each month in one write (as `append`).
pub fn append_all(dir: &Path, rows: &[PlayRecord]) -> io::Result<()> {
    let mut months: HashMap<(i64, u32), String> = HashMap::new();
    for r in rows {
        let text = months.entry(month_of(r.start)).or_default();
        text.push_str(&r.to_line());
        text.push('\n');
    }
    fs::create_dir_all(dir)?;
    for ((y, m), text) in months {
        let path = dir.join(format!("plays-{y:04}-{m:02}.jsonl"));
        let mut f = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(path)?;
        let mut needs_newline = false;
        if f.seek(SeekFrom::End(0))? > 0 {
            f.seek(SeekFrom::End(-1))?;
            let mut last = [0u8];
            f.read_exact(&mut last)?;
            needs_newline = last[0] != b'\n';
        }
        if needs_newline {
            f.write_all(b"\n")?;
        }
        f.write_all(text.as_bytes())?;
    }
    Ok(())
}

/// Plays and seconds heard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub plays: u32,
    pub heard: u64,
}

/// `plays-YYYY-MM.jsonl`'s year and month.
fn month_in_name(name: &str) -> Option<(i64, u32)> {
    let ym = name.strip_prefix("plays-")?.strip_suffix(".jsonl")?;
    let (y, m) = ym.split_once('-')?;
    if y.len() != 4 || m.len() != 2 {
        return None;
    }
    let (y, m) = (y.parse::<i64>().ok()?, m.parse::<u32>().ok()?);
    (1..=12).contains(&m).then_some((y, m))
}

/// The UTC year and month of `secs` since 1970.
fn month_of(secs: i64) -> (i64, u32) {
    let (y, m, _) = civil(secs.div_euclid(86_400));
    (y, m)
}

/// The date of `days` since 1970-01-01: year, month, day (Howard Hinnant's
/// `civil_from_days`).
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        yoe + era * 400 + i64::from(month <= 2),
        month as u32,
        day as u32,
    )
}

/// Days since 1970-01-01 of a date (`days_from_civil`).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn text() -> impl Strategy<Value = String> {
        prop_oneof![
            "[a-zA-Z0-9 _-]{0,12}",
            any::<String>().prop_map(|s| s.chars().take(12).collect()),
        ]
    }

    fn opt_text() -> impl Strategy<Value = Option<String>> {
        proptest::option::of(text())
    }

    fn record() -> impl Strategy<Value = PlayRecord> {
        let artist = (text(), opt_text()).prop_map(|(name, id)| Artist { name, id });
        let album = (text(), text()).prop_map(|(id, title)| Album { id, title });
        let from = (0..8u8, opt_text()).prop_map(|(k, id)| Source {
            kind: [
                FromKind::Album,
                FromKind::Playlist,
                FromKind::Artist,
                FromKind::History,
                FromKind::SavedSongs,
                FromKind::Radio,
                FromKind::Autoplay,
                FromKind::Other,
            ][usize::from(k)],
            id,
        });
        (
            (
                -10_000_000_000i64..10_000_000_000,
                any::<i16>(),
                "[a-zA-Z0-9_-]{1,11}",
                opt_text(),
                opt_text(),
                text(),
                proptest::collection::vec(artist, 0..3),
                proptest::option::of(album),
            ),
            (
                proptest::option::of(any::<u32>()),
                0..5usize,
                opt_text(),
                any::<u32>(),
                0..7usize,
                proptest::option::of(from),
                opt_text(),
                opt_text(),
                proptest::option::of(any::<u32>()),
            ),
        )
            .prop_map(
                |((start, tz, id, play, list, title, artists, album), rest)| {
                    let (duration, kind, thumb, heard, end, from, who, src, song) = rest;
                    PlayRecord {
                        v: VERSION,
                        start,
                        tz,
                        id,
                        play,
                        list,
                        title,
                        artists,
                        album,
                        duration,
                        kind: [
                            Kind::Song,
                            Kind::MusicVideo,
                            Kind::UserVideo,
                            Kind::Episode,
                            Kind::Other,
                        ][kind],
                        thumb,
                        heard,
                        song,
                        end: [
                            End::Ended,
                            End::Next,
                            End::Previous,
                            End::Picked,
                            End::Stopped,
                            End::Quit,
                            End::Other,
                        ][end],
                        from,
                        who,
                        src,
                    }
                },
            )
    }

    proptest! {
        /// A written line reads back as the record, and no part of it cut short reads at all.
        #[test]
        fn a_line_round_trips_and_a_cut_one_is_skipped(r in record()) {
            let line = r.to_line();
            prop_assert!(!line.contains('\n'));
            prop_assert_eq!(parse_line(&line), Some(r));
            for (cut, _) in line.char_indices().skip(1) {
                prop_assert_eq!(parse_line(&line[..cut]), None);
            }
        }

        /// Between junk, cut lines and stray bytes, a file gives exactly its whole records.
        #[test]
        fn junk_between_records_is_skipped(
            rs in proptest::collection::vec(record(), 0..6),
            junk in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..40), 0..6),
        ) {
            let mut bytes = Vec::new();
            for (i, r) in rs.iter().enumerate() {
                if let Some(j) = junk.get(i) {
                    // Junk never holds a whole record: no closing brace.
                    bytes.extend(j.iter().filter(|&&b| b != b'}'));
                    bytes.push(b'\n');
                }
                bytes.extend(r.to_line().as_bytes());
                bytes.push(b'\n');
            }
            if let Some(r) = rs.first() {
                let line = r.to_line();
                bytes.extend(&line.as_bytes()[..line.len() / 2]);
            }
            prop_assert_eq!(parse(&bytes), rs);
        }

        /// Any bytes at all read without a panic.
        #[test]
        fn any_bytes_read_without_a_panic(bytes in proptest::collection::vec(any::<u8>(), 0..400)) {
            let _ = parse(&bytes);
        }

        #[test]
        fn months_and_days_agree(days in -1_000_000i64..1_000_000) {
            let (y, m) = month_of(days * 86_400);
            let first = days_from_civil(y, m, 1);
            prop_assert!(first <= days && days - first < 31);
        }

        #[test]
        fn skip_by_prefix_never_drops_a_matching_record(
            r in record(),
            offset in -1_000_000i64..1_000_000,
        ) {
            let from = r.start + offset;
            let to = from + 500_000;
            let line = r.to_line();
            for (lo, hi) in [(from, to), (r.start, r.start + 1), (r.start - 1, r.start)] {
                prop_assert_eq!(
                    skip_by_prefix(line.as_bytes(), lo, hi),
                    !(lo..hi).contains(&r.start),
                );
            }
        }

        #[test]
        fn the_index_reads_the_same_fields_as_the_full_record(r in record()) {
            let line = r.to_line();
            let idx = parse_index_line(&line).expect("index record");
            prop_assert_eq!(
                (
                    idx.v,
                    idx.start,
                    idx.tz,
                    idx.id,
                    idx.play,
                    idx.artists,
                    idx.album.map(|a| a.id),
                    idx.duration,
                    idx.heard,
                    idx.song,
                    idx.src,
                ),
                (
                    r.v,
                    r.start,
                    r.tz,
                    r.id,
                    r.play,
                    r.artists,
                    r.album.map(|a| a.id),
                    r.duration,
                    r.heard,
                    r.song,
                    r.src,
                )
            );
        }
    }

    /// A newer layout, a line without an id and unknown values: only the last is read.
    #[test]
    fn newer_or_idless_lines_are_skipped_and_unknown_values_read_as_other() {
        assert_eq!(parse_line(r#"{"v":2,"id":"a","start":1}"#), None);
        assert_eq!(parse_line(r#"{"v":1,"start":1}"#), None);
        let r = parse_line(
            r#"{"v":1,"id":"a","type":"hologram","end":"x","from":{"kind":"y"},"new":[1]}"#,
        )
        .expect("a record");
        assert_eq!((r.kind, r.end), (Kind::Other, End::Other));
        assert_eq!(r.from.map(|f| f.kind), Some(FromKind::Other));
    }

    /// Duplicate keys, reordered keys, escapes, boundary integers, null/empty fields and
    /// whitespace quirks match `serde_json` and never let `skip_by_prefix` drop a valid line.
    #[test]
    fn prefix_skip_and_parsers_handle_duplicates_and_fallbacks() {
        let cases: &[(&[u8], i64, i64)] = &[
            (br#"{"v":1,"start":5,"id":"a","start":50}"#, 40, 60),
            (br#"{"v":1,"start":50,"id":"a","start":5}"#, 40, 60),
            (br#"{"v":2,"start":50,"id":"a","v":1}"#, 40, 60),
            (br#"{"v":1,"start":50,"id":"a","v":1}"#, 40, 60),
            (br#"{"id":"a","v":1,"start":50}"#, 40, 60),
            (br#"{"\u0076":1,"start":50,"id":"a"}"#, 40, 60),
            (br#"{"v":1,"id":"a"}"#, -10, 10),
            (br#"{"v":1,"start":-0,"id":"a"}"#, -10, 10),
            (br#"{"v":1,"start":1.0,"id":"a"}"#, 0, 10),
            (br#"{"v":1,"start":1e1,"id":"a"}"#, 0, 20),
            (br#"{"v":1,"start":01,"id":"a"}"#, 0, 10),
            (
                br#"{"v":1,"start":-9223372036854775808,"id":"a"}"#,
                i64::MIN,
                0,
            ),
            (
                br#"{"v":1,"start":9223372036854775807,"id":"a"}"#,
                0,
                i64::MAX,
            ),
            (br#"{"v":1,"start":50,"id":"a","artists":null}"#, 40, 60),
            (br#"[1,50,0,"a"]"#, 40, 60),
            (br#"[1,50,0,"a"]"#, 60, 80),
            (b"\x0c{\"v\":1,\"start\":50,\"id\":\"a\"}", 40, 60),
            (b"\xef\xbb\xbf{\"v\":1,\"start\":50,\"id\":\"a\"}", 40, 60),
            (b"{\"v\":1,\"start\":5,\"id\":\"bad\xff\"}", 40, 60),
            (b"{\"v\":1,\"start\":50,\"id\":\"bad\xff\"}", 40, 60),
            (b"", 0, 100),
            (b"   \r\n", 0, 100),
        ];
        for &(raw, from, to) in cases {
            if skip_by_prefix(raw, from, to) {
                let in_range = std::str::from_utf8(raw)
                    .ok()
                    .and_then(parse_line)
                    .is_some_and(|r| (from..to).contains(&r.start));
                assert!(!in_range, "prefix check lost a valid record: {raw:?}");
            }
        }
    }

    fn row(id: &str, start: i64, tz: i16, heard: u32, artist: &str) -> PlayRecord {
        PlayRecord {
            v: VERSION,
            start,
            tz,
            id: id.into(),
            artists: vec![Artist {
                name: artist.into(),
                id: None,
            }],
            duration: Some(200),
            heard,
            ..PlayRecord::default()
        }
    }

    #[test]
    fn both_stats_readers_skip_starts_outside_a_four_digit_year() {
        let first = days_from_civil(0, 1, 1) * 86_400;
        let end = days_from_civil(10_000, 1, 1) * 86_400;
        for start in [i64::MIN, first - 1, first, -1, 0, end - 1, end, i64::MAX] {
            let line = row("song", start, -60, 120, "X").to_line();
            let valid = (first..end).contains(&start);
            assert_eq!(
                (
                    parse_line(&line).is_some(),
                    parse_index_line(&line).is_some()
                ),
                (valid, valid),
                "{start}"
            );
        }
    }

    /// An append after a line cut short starts a line of its own; `load` reads both months.
    #[test]
    fn an_append_after_a_cut_line_keeps_the_new_record() {
        let Some(base) = std::env::var_os("FEATHERPLAY_HOME") else {
            return;
        };
        let dir = PathBuf::from(base).join(format!("test-stats-append-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let nov = days_from_civil(2026, 11, 30) * 86_400;
        let a = row("a", nov, 0, 40, "X");
        append(&dir, &a).expect("append");
        let file = dir.join("plays-2026-11.jsonl");
        let mut bytes = fs::read(&file).expect("the file");
        bytes.extend(b"{\"v\":1,\"id\":\"cut");
        fs::write(&file, bytes).expect("a cut line");
        let b = row("b", nov + 100, 0, 40, "X");
        let c = row("c", nov + 86_400, 0, 40, "X");
        append(&dir, &b).expect("append");
        append(&dir, &c).expect("append into December");
        assert_eq!(load(&dir, nov, nov + 2 * 86_400), [a.clone(), b, c]);
        assert_eq!(load(&dir, nov, nov + 1), [a]);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Multi-month scans handle empty files, older files, long lines across buffer bounds,
    /// CRLF, missing final newline, corruption, invalid UTF-8, reordered keys and exact
    /// range boundaries in stable oldest-month-first order.
    #[test]
    fn visit_index_and_visit_range_handle_boundaries_long_lines_and_corruption() {
        let Some(base) = std::env::var_os("FEATHERPLAY_HOME") else {
            return;
        };
        let dir = PathBuf::from(base).join(format!("test-stats-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");

        // Empty directory yields nothing.
        let mut seen_empty = 0usize;
        visit_index(&dir, |_| seen_empty += 1);
        visit_range(&dir, i64::MIN, i64::MAX, |_| seen_empty += 1);
        assert_eq!(seen_empty, 0);

        // Non-stats files and an empty month file are ignored cleanly.
        fs::write(dir.join("notes.txt"), b"ignore me\n").expect("write notes");
        fs::write(dir.join("plays-2021-01.jsonl"), b"").expect("write empty month");

        let mut expected_all = Vec::new();

        // Positional JSON sequence accepted by serde in a partial-month range query.
        let pos_json = r#"[1,50,0,"a"]"#;
        let pos_rec = parse_line(pos_json).expect("positional record");
        fs::write(dir.join("plays-1970-01.jsonl"), format!("{pos_json}\n")).expect("write 1970-01");
        expected_all.push(pos_rec.clone());

        // Older 2022 month with CRLF, a >70 KiB line and a >300 KiB line (exceeds retain cap)
        // plus invalid UTF-8 and malformed/truncated lines and no trailing newline on the last row.
        let t2022 = days_from_civil(2022, 3, 15) * 86_400;
        let r_old1 = row("old1", t2022, 0, 120, "OldA");
        let mut r_long = row("long70k", t2022 + 10, 60, 180, "LongA");
        r_long.title = "T".repeat(70_000);
        let mut r_huge = row("huge300k", t2022 + 20, -60, 200, "HugeA");
        r_huge.title = "H".repeat(300_000);
        let r_old2 = row("old2", t2022 + 30, 0, 90, "OldB");
        let mut m2022 = Vec::new();
        m2022.extend_from_slice(r_old1.to_line().as_bytes());
        m2022.extend_from_slice(b"\r\n");
        m2022.extend_from_slice(b"{\"v\":2,\"start\":1,\"id\":\"future\"}\n");
        m2022.extend_from_slice(b"{\"v\":1,\"start\":1,\"id\":\"bad\xff\"}\n");
        m2022.extend_from_slice(r_long.to_line().as_bytes());
        m2022.push(b'\n');
        m2022.extend_from_slice(b"{\"v\":1,\"id\":\"cut-short");
        m2022.push(b'\n');
        m2022.extend_from_slice(r_huge.to_line().as_bytes());
        m2022.push(b'\n');
        m2022.extend_from_slice(r_old2.to_line().as_bytes()); // intentionally no trailing '\n'
        fs::write(dir.join("plays-2022-03.jsonl"), &m2022).expect("write 2022-03");
        expected_all.extend([r_old1, r_long, r_huge, r_old2]);

        // 14 months across 2025-11..2026-12 with exact boundary timestamps, reordered keys and
        // duplicate-key corrupt lines inside partial months.
        let mut y = 2025i64;
        let mut m = 11u32;
        for idx in 0..14u32 {
            let m_start = days_from_civil(y, m, 1) * 86_400;
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            let m_end = days_from_civil(ny, nm, 1) * 86_400;
            let mut bytes = Vec::new();
            let a = row(&format!("m{idx}_a"), m_start, 0, 100, "A");
            let b = row(&format!("m{idx}_b"), m_start + 10 * 86_400, 60, 150, "B");
            let c = row(&format!("m{idx}_c"), m_end - 1, -120, 200, "C");
            bytes.extend_from_slice(a.to_line().as_bytes());
            bytes.push(b'\n');
            bytes.extend_from_slice(b.to_line().as_bytes());
            bytes.push(b'\n');
            // Reordered key line (non-canonical prefix) inside the month:
            let reordered_ts = m_start + 15 * 86_400;
            let reordered_json = format!(
                r#"{{"id":"m{idx}_reord","title":"Reord","v":1,"start":{reordered_ts},"heard":60}}"#
            );
            let reordered = parse_line(&reordered_json).expect("reordered");
            bytes.extend_from_slice(reordered_json.as_bytes());
            bytes.push(b'\n');
            // Duplicate `start` line: must be skipped by both prefix filter and serde_json.
            bytes.extend_from_slice(
                format!(
                    r#"{{"v":1,"start":{},"id":"dup","start":{}}}"#,
                    m_start + 1,
                    m_start + 2
                )
                .as_bytes(),
            );
            bytes.push(b'\n');
            bytes.extend_from_slice(c.to_line().as_bytes());
            bytes.push(b'\n');
            fs::write(dir.join(format!("plays-{y:04}-{m:02}.jsonl")), &bytes).expect("write month");
            expected_all.extend([a, b, reordered, c]);
            y = ny;
            m = nm;
        }

        // Full `visit_index` ordering & field equivalence.
        let mut idx_ids = Vec::new();
        visit_index(&dir, |r| idx_ids.push((r.id, r.start, r.heard)));
        let expected_idx: Vec<_> = expected_all
            .iter()
            .map(|r| (r.id.clone(), r.start, r.heard))
            .collect();
        assert_eq!(idx_ids, expected_idx);

        // Full `visit_range` equivalence.
        assert_eq!(load(&dir, i64::MIN, i64::MAX), expected_all);

        // Exact half-open boundary checks `[from, to)` including positional JSON and
        // reordered-key line inside a partial month and adjacent month edges.
        assert_eq!(load(&dir, 40, 60), [pos_rec]);
        let feb_start = days_from_civil(2026, 2, 1) * 86_400;
        let mar_start = days_from_civil(2026, 3, 1) * 86_400;
        for (from, to) in [
            (feb_start, feb_start),               // empty range
            (mar_start, feb_start),               // inverted range
            (feb_start - 1, feb_start),           // last second of Jan only
            (feb_start, feb_start + 1),           // first second of Feb only
            (feb_start + 10 * 86_400, mar_start), // mid-Feb through end of Feb (includes reordered)
            (feb_start - 1, mar_start + 1),       // spans Jan boundary + Feb + Mar boundary
        ] {
            let expected: Vec<PlayRecord> = expected_all
                .iter()
                .filter(|r| (from..to).contains(&r.start))
                .cloned()
                .collect();
            assert_eq!(load(&dir, from, to), expected, "range [{from}, {to})");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    /// What another program holds stays and is an error; everything else is cleared.
    #[cfg(windows)]
    #[test]
    fn a_held_file_keeps_none_of_the_others_from_being_cleared() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir =
            std::env::temp_dir().join(format!("featherplay-stats-held-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let r = |start| PlayRecord {
            v: VERSION,
            start,
            id: "a".into(),
            heard: 20,
            end: End::Quit,
            ..PlayRecord::default()
        };
        let months = [1_764_000_000, 1_767_000_000, 1_770_000_000].map(r);
        let left = || {
            let mut names: Vec<_> = fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        for held in ["playing.json", "plays-2025-12.jsonl"] {
            append_all(&dir, &months).unwrap();
            keep_playing(&dir, &r(1_770_000_300)).unwrap();
            assert_eq!(left().len(), 4);
            let open = OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(dir.join(held))
                .unwrap();
            assert!(clear(&dir).is_err(), "{held}");
            assert_eq!(left(), [held]);
            drop(open);
            clear(&dir).unwrap();
            assert!(left().is_empty());
        }
        // Nothing is said to be gone from a folder that can't be listed.
        append_all(&dir, &months).unwrap();
        let folder = OpenOptions::new()
            .read(true)
            .share_mode(0)
            // FILE_FLAG_BACKUP_SEMANTICS, which opens a folder.
            .custom_flags(0x0200_0000)
            .open(&dir)
            .unwrap();
        assert!(clear(&dir).is_err());
        drop(folder);
        assert_eq!(left().len(), 3);
        let _ = fs::remove_dir_all(&dir);
    }

    /// The song playing is one line that each save replaces, no month's file, and gone with
    /// the rest; a damaged one reads as none.
    #[test]
    fn the_song_playing_is_kept_once_and_cleared() {
        let dir =
            std::env::temp_dir().join(format!("featherplay-stats-playing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let r = |heard| PlayRecord {
            v: VERSION,
            start: 1_764_000_000,
            id: "a".into(),
            heard,
            end: End::Quit,
            ..PlayRecord::default()
        };
        assert_eq!(playing(&dir), None);
        keep_playing(&dir, &r(10)).unwrap();
        keep_playing(&dir, &r(20)).unwrap();
        assert_eq!(playing(&dir), Some(r(20)));
        assert!(load(&dir, i64::MIN, i64::MAX).is_empty());
        clear(&dir).unwrap();
        assert_eq!(playing(&dir), None);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);

        // Cut short, not text, empty, and a start no month has.
        let line = r(20).to_line();
        let far = PlayRecord {
            start: i64::MAX,
            ..r(20)
        };
        for bytes in [
            &line.as_bytes()[..30],
            b"\xff\xfe",
            b"",
            far.to_line().as_bytes(),
        ] {
            fs::write(playing_file(&dir), bytes).unwrap();
            assert_eq!(playing(&dir), None);
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
