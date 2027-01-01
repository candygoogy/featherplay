//! A media refusal belongs to this song and format alone. It never turns
//! off the signed-in client or changes anonymous client health.

use super::{Instant, Mutex, TrackId, VecDeque, listed, remember};
use featherplay_core::sync::LockExt;

#[derive(Default)]
pub(crate) struct Premium {
    opus_refused: Mutex<VecDeque<(TrackId, Instant)>>,
    aac_refused: Mutex<VecDeque<(TrackId, Instant)>>,
    high_refused: Mutex<VecDeque<(TrackId, Instant)>>,
}

impl Premium {
    pub(crate) fn refused(&self, id: &TrackId, itag: u32) {
        remember(
            match itag {
                774 => &self.opus_refused,
                141 => &self.aac_refused,
                251 => &self.high_refused,
                _ => return,
            },
            id,
        );
    }

    pub(crate) fn high_refused(&self, id: &TrackId) -> bool {
        listed(&self.high_refused, id)
    }

    pub(crate) fn formats(&self, id: &TrackId) -> &'static [u32] {
        if self.high_refused(id) || listed(&self.aac_refused, id) {
            &[]
        } else if listed(&self.opus_refused, id) {
            &[141]
        } else {
            &[774, 141]
        }
    }

    pub(crate) fn clear(&self) {
        self.opus_refused.lock_or_recover().clear();
        self.aac_refused.lock_or_recover().clear();
        self.high_refused.lock_or_recover().clear();
    }
}
