//! One watch queue and the choices supplied by its first page.
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::model::Track;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct RadioPage {
    pub tracks: Vec<Track>,
    pub tuning: Option<Arc<Tuning>>,
    pub continuation: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadioChoice {
    pub label: String,
    pub playlist: String,
    pub params: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tuning {
    pub choices: Arc<[RadioChoice]>,
    pub original: usize,
    pub selected: usize,
    pub continuation: Option<String>,
}

impl Tuning {
    pub fn valid(&self) -> bool {
        (2..=64).contains(&self.choices.len())
            && self.original < self.choices.len()
            && self.selected < self.choices.len()
            && self.choices.iter().all(|c| {
                !c.label.trim().is_empty()
                    && c.label.len() <= 512
                    && !c.playlist.trim().is_empty()
                    && c.playlist.len() <= 4096
                    && !c.params.trim().is_empty()
                    && c.params.len() <= 8192
            })
            && self
                .continuation
                .as_ref()
                .is_none_or(|t| !t.trim().is_empty() && t.len() <= 16384)
    }

    pub fn tuned(&self) -> bool {
        self.selected != self.original
    }
}

// Action logs must not include the opaque request parameters or continuation.
impl fmt::Debug for Tuning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tuning")
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for RadioPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RadioPage")
            .field("tracks", &self.tracks.len())
            .finish_non_exhaustive()
    }
}

impl From<Vec<Track>> for RadioPage {
    fn from(tracks: Vec<Track>) -> Self {
        Self {
            tracks,
            ..Self::default()
        }
    }
}
