//! The last try for a song with the account, after the anonymous refusals. One the account
//! refuses isn't repeated for that sign-in.

use std::collections::HashSet;
use std::sync::Mutex;

use featherplay_core::model::TrackId;
use featherplay_core::sync::LockExt;

/// The sign-in, and its songs whose turn is taken.
pub(super) type LastTries = (u64, HashSet<TrackId>);

/// A song's turn. It's given back when this drops unless an answer `spent` it, so a listener
/// who skips while the account is asked can come back to the song.
pub(super) struct Turn<'a> {
    tries: &'a Mutex<LastTries>,
    session: u64,
    id: &'a TrackId,
    pub(super) spent: bool,
}

impl<'a> Turn<'a> {
    pub(super) fn take(tries: &'a Mutex<LastTries>, session: u64, id: &'a TrackId) -> Option<Self> {
        let mut last = tries.lock_or_recover();
        if session > last.0 {
            *last = (session, HashSet::new());
        }
        (session == last.0 && last.1.insert(id.clone())).then(|| Self {
            tries,
            session,
            id,
            spent: false,
        })
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut last = self.tries.lock_or_recover();
        if !self.spent && self.session == last.0 {
            last.1.remove(self.id);
        }
    }
}
