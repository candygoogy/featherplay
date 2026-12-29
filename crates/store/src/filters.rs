//! The artists the user blocked (Settings › Playback › Blocked artists):
//! `{config}/filters.json`. Kept on this PC, for every account alike, as `lyrics.json` is:
//! it's a taste in what plays, not account data, and nothing is sent anywhere. "Skip
//! explicit songs" is a setting (`settings.toml`).
//!
//! Read leniently, as a hand-edited file or a newer featherplay's may hold anything: an
//! entry that can't be read, or has neither a channel id nor a name, is skipped; a file
//! that isn't JSON is no blocked artists. Never an error.

use std::io;
use std::path::PathBuf;

use featherplay_core::model::{ArtistId, ArtistRef};
use serde::{Deserialize, Serialize};

use crate::{Paths, atomic};

/// Artists kept at most; the ones blocked longest ago go first past it.
pub const CAP: usize = 500;

#[derive(Serialize, Deserialize)]
struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(default)]
    name: String,
}

#[derive(Serialize)]
struct File {
    artists: Vec<Entry>,
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(default)]
    artists: Vec<serde_json::Value>,
}

/// The blocked artists as saved, oldest first.
#[derive(Clone, Debug)]
pub struct BlockedArtists {
    path: PathBuf,
    pub artists: Vec<ArtistRef>,
}

impl BlockedArtists {
    /// The list saved last; empty if there's no file, or if it can't be used: then the next
    /// block doesn't overwrite it (`atomic::read_or_set_aside`). An entry that can't be read is skipped.
    pub fn load(paths: &Paths) -> BlockedArtists {
        let path = paths.config.join("filters.json");
        let artists = atomic::read_or_set_aside(&path, |b| {
            serde_json::from_slice::<RawFile>(b)
                .map(from_raw)
                .map_err(|e| crate::json_where(&e))
        })
        .unwrap_or_default();
        BlockedArtists { path, artists }
    }

    /// Writes the list (atomically, so a crash leaves the old file), or removes the file
    /// when it's empty.
    pub fn save(&self) -> io::Result<()> {
        if self.artists.is_empty() {
            return atomic::remove(&self.path);
        }
        atomic::write(&self.path, &write(&self.artists))
    }
}

/// The file's bytes for `artists`, the newest `CAP` of them.
pub fn write(artists: &[ArtistRef]) -> Vec<u8> {
    let skip = artists.len().saturating_sub(CAP);
    let file = File {
        artists: artists[skip..]
            .iter()
            .map(|a| Entry {
                id: a.id.as_ref().map(|i| i.0.clone()),
                name: a.name.clone(),
            })
            .collect(),
    };
    serde_json::to_vec(&file).unwrap_or_default()
}

/// The artists in a file's bytes, skipping what can't be read.
pub fn read(bytes: &[u8]) -> Vec<ArtistRef> {
    serde_json::from_slice::<RawFile>(bytes).map_or_else(|_| Vec::new(), from_raw)
}

fn from_raw(file: RawFile) -> Vec<ArtistRef> {
    let mut artists: Vec<ArtistRef> = file
        .artists
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Entry>(v).ok())
        .filter_map(|e| {
            let id = e.id.filter(|i| !i.trim().is_empty()).map(ArtistId);
            (id.is_some() || !e.name.trim().is_empty()).then_some(ArtistRef { id, name: e.name })
        })
        .collect();
    let over = artists.len().saturating_sub(CAP);
    artists.drain(..over);
    artists
}
