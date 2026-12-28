use std::borrow::Cow;
use std::fs;
use std::io;
use std::path::PathBuf;

use featherplay_core::model::{RepeatMode, Session, SessionPosition, Track, VideoType};
use serde::{Deserialize, Serialize};

use crate::stats::Source;
use crate::{Paths, atomic};

fn file(p: &Paths) -> PathBuf {
    p.config.join("session.json")
}

/// The position (`SessionPosition`) saved after `session.json` was, for the queue with the
/// same `queue_tag`. 0.7.0 and before read `session.json` alone, with its older position.
fn position_file(p: &Paths) -> PathBuf {
    p.config.join("session-position.json")
}

/// The session as loaded, and the tag of its queue (`None` in a file 0.7.0 or before
/// wrote): a position saved later for it goes with this tag (`save_session_position`).
#[derive(Debug, PartialEq, Eq)]
pub struct SavedSession {
    pub session: Session,
    pub queue_tag: Option<u64>,
    /// Opaque, per-queue comparison value for the controller. Older files lack it.
    pub rating_owner: Option<[u8; 32]>,
    /// "Playing from …"; `None` when it wasn't known, and in a file 0.11.1 or before wrote.
    pub playing_from: Option<PlayedFrom>,
}

/// Where the saved queue came from: what "Playing from …" calls it, and its page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayedFrom {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<Source>,
}

/// `session.json` as written: the session, then the tag that ties the position file to it.
#[derive(Serialize)]
struct SessionOut<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    tuning: Option<&'a featherplay_core::radio::Tuning>,
    queue: Rows<'a>,
    /// The places of a room's songs (`VideoType::Room`), saved as songs in `queue`: 0.11.1 and
    /// before set a whole file aside for a kind they don't know.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    room: Vec<usize>,
    #[serde(skip_serializing_if = "<[usize]>::is_empty")]
    continued: &'a [usize],
    #[serde(skip_serializing_if = "<[usize]>::is_empty")]
    picked: &'a [usize],
    #[serde(skip_serializing_if = "<[usize]>::is_empty")]
    promised: &'a [usize],
    #[serde(skip_serializing_if = "<[usize]>::is_empty")]
    queued: &'a [usize],
    #[serde(flatten)]
    position: SessionPosition,
    queue_tag: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    rating_owner: Option<[u8; 32]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    playing_from: Option<&'a PlayedFrom>,
}

/// The queue in the writer, at most one changed row alive: a pending save shares the entire
/// queue, also for a temporary login (not `owned`), whose rows are written without account
/// data.
struct Rows<'a> {
    queue: &'a [Track],
    owned: bool,
}

impl Serialize for Rows<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.queue.iter().map(|track| {
            let mut row = Cow::Borrowed(track);
            if !self.owned && track.has_account_data() {
                row.to_mut().clear_account_data();
            }
            if track.video_type == VideoType::Room {
                row.to_mut().video_type = VideoType::Song;
            }
            row
        }))
    }
}

/// `session.json` as read. The session's fields again rather than a flattened `Session`,
/// which serde would read into a tree first (the whole queue, twice).
#[derive(Deserialize)]
struct SessionIn {
    tuning: Option<serde_json::Value>,
    queue: Vec<Track>,
    #[serde(default, deserialize_with = "marks")]
    room: Vec<usize>,
    #[serde(default, deserialize_with = "marks")]
    continued: Vec<usize>,
    #[serde(default, deserialize_with = "marks")]
    picked: Vec<usize>,
    #[serde(default, deserialize_with = "marks")]
    promised: Vec<usize>,
    #[serde(default, deserialize_with = "marks")]
    queued: Vec<usize>,
    index: usize,
    position_ms: u64,
    radio: bool,
    shuffle: bool,
    repeat: RepeatMode,
    #[serde(default, deserialize_with = "tag")]
    queue_tag: Option<u64>,
    // A malformed or newer marker must not discard an otherwise playable queue.
    #[serde(default)]
    rating_owner: Option<serde_json::Value>,
    #[serde(default)]
    playing_from: Option<serde_json::Value>,
}

/// Without a valid tag, keep the queue but ignore any later position file.
fn tag<'de, D: serde::Deserializer<'de>>(read: D) -> Result<Option<u64>, D::Error> {
    Ok(serde_json::Value::deserialize(read)?.as_u64())
}

/// Broken marks are none. The queue is worth more than they are.
fn marks<'de, D: serde::Deserializer<'de>>(read: D) -> Result<Vec<usize>, D::Error> {
    let marks = serde_json::Value::deserialize(read)?;
    Ok(serde_json::from_value(marks).unwrap_or_default())
}

#[derive(Serialize, Deserialize)]
struct PositionFile {
    queue_tag: u64,
    #[serde(flatten)]
    position: SessionPosition,
}

/// Loads the saved session from `config/session.json`, with the newer position from
/// `config/session-position.json` when that was saved for the same queue (and fits it). A
/// missing `session.json` gives `None`, and so does one that can't be used, which the next
/// save doesn't overwrite (`atomic::read_or_set_aside`); a missing, corrupt or stale position
/// file leaves `session.json`'s position.
pub fn load_session(p: &Paths) -> Option<SavedSession> {
    let mut read: SessionIn = atomic::read_or_set_aside(&file(p), |bytes| {
        serde_json::from_slice(bytes).map_err(|e| crate::json_where(&e))
    })?;
    // The parsed vector can have thousands of unused slots. The player
    // and its saved snapshot share this allocation for the life of the queue.
    read.queue.shrink_to_fit();
    for i in read.room {
        if let Some(track) = read.queue.get_mut(i) {
            track.video_type = VideoType::Room;
        }
    }
    let mut session = Session {
        tuning: read
            .tuning
            .and_then(|v| serde_json::from_value::<featherplay_core::radio::Tuning>(v).ok())
            .filter(|t| t.valid())
            .map(Into::into),
        queue: read.queue.into(),
        continued: read.continued,
        picked: read.picked,
        promised: read.promised,
        queued: read.queued,
        index: read.index,
        position_ms: read.position_ms,
        radio: read.radio,
        shuffle: read.shuffle,
        repeat: read.repeat,
    };
    if let Some(tag) = read.queue_tag
        && let Some(position) = load_position(p, tag, session.queue.len())
    {
        session.set_position(position);
    }
    Some(SavedSession {
        session,
        queue_tag: read.queue_tag,
        rating_owner: read
            .rating_owner
            .and_then(|v| serde_json::from_value(v).ok()),
        playing_from: read
            .playing_from
            .and_then(|v| serde_json::from_value(v).ok()),
    })
}

fn load_position(p: &Paths, tag: u64, len: usize) -> Option<SessionPosition> {
    let bytes = fs::read(position_file(p)).ok()?;
    let read: PositionFile = serde_json::from_slice(&bytes).ok()?;
    (read.queue_tag == tag && read.position.index < len).then_some(read.position)
}

/// Writes the whole session to `config/session.json` (atomically), tagged `queue_tag`.
pub fn save_session(s: &Session, queue_tag: u64, p: &Paths) -> io::Result<()> {
    write_session(s, true, queue_tag, None, None, p)
}

/// Keep the ratings' owner marker in the same atomic write as the queue it describes.
/// Without a persistent owner, write the queue without ratings or library actions.
pub fn save_session_with_owner(
    s: &Session,
    queue_tag: u64,
    rating_owner: Option<[u8; 32]>,
    playing_from: Option<&PlayedFrom>,
    p: &Paths,
) -> io::Result<()> {
    let owned = rating_owner.is_some();
    write_session(s, owned, queue_tag, rating_owner, playing_from, p)
}

fn write_session(
    s: &Session,
    owned: bool,
    queue_tag: u64,
    rating_owner: Option<[u8; 32]>,
    playing_from: Option<&PlayedFrom>,
    p: &Paths,
) -> io::Result<()> {
    let room = s.queue.iter().enumerate();
    let out = SessionOut {
        tuning: s.tuning.as_deref(),
        queue: Rows {
            queue: &s.queue,
            owned,
        },
        room: room
            .filter(|(_, t)| t.video_type == VideoType::Room)
            .map(|(i, _)| i)
            .collect(),
        continued: &s.continued,
        picked: &s.picked,
        promised: &s.promised,
        queued: &s.queued,
        position: s.position(),
        queue_tag,
        rating_owner,
        playing_from,
    };
    atomic::stage_json(&file(p), true, &out, None)?.commit()
}

/// Writes the position of the queue saved with `queue_tag` to `config/session-position.json`
/// (atomically). Loaded over `session.json`'s only while that has the same tag.
pub fn save_session_position(
    position: &SessionPosition,
    queue_tag: u64,
    p: &Paths,
) -> io::Result<()> {
    if atomic::is_held(&file(p)) {
        // The queue on the disk isn't this one: it keeps its own position.
        return Ok(());
    }
    let out = PositionFile {
        queue_tag,
        position: *position,
    };
    let bytes = serde_json::to_vec(&out).map_err(io::Error::other)?;
    atomic::write(&position_file(p), &bytes)
}

/// The queue was cleared: the next save replaces the session on the disk even if this run
/// couldn't read it, and the copies kept of damaged ones go now.
pub fn replace_held_session(p: &Paths) {
    atomic::let_go(&file(p));
    if let Err(e) = atomic::remove_aside(&file(p)) {
        log::warn!("removing a damaged session failed: {}", e.kind());
    }
}

fn version_file(p: &Paths) -> PathBuf {
    p.cache.join("client-version.txt")
}

/// The web client version the last sign-in read (`1.20261106.01.00`), so the next start can
/// sign in without reading it again (`YtMusic::resume`). The same for every account.
pub fn load_client_version(p: &Paths) -> Option<String> {
    let text = fs::read_to_string(version_file(p)).ok()?;
    let version = text.trim();
    (!version.is_empty()).then(|| version.to_string())
}

pub fn save_client_version(p: &Paths, version: &str) -> io::Result<()> {
    atomic::write(&version_file(p), version.as_bytes())
}
