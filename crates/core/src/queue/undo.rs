//! Undo for the edits of Up next that add songs, take one away or move several. Beside the
//! queue goes one that never had the last edit. What is no edit happens to both, so that
//! Undo only has to put that one in place. Which input is an edit, and lets that one go, the
//! player decides (`Player::leaves_undo`).

use super::{Arc, EntryId, Queue, Track};

#[derive(Clone, Debug)]
pub(super) struct Undo {
    /// The revision the edit led to, which no other edit has.
    id: u64,
    /// The key the next new entry got then.
    next: u64,
    without: Box<Queue>,
}

impl Queue {
    /// A second play while the offer stands transfers it to the new queue.
    /// No earlier queue or entry keys come back with these songs.
    pub(crate) fn keep_picks(&mut self) {
        self.undo = None;
        if self.displaced.is_none() {
            let waiting = self.picked_ranges();
            if !waiting.is_empty() {
                let songs = waiting.into_iter().flat_map(|r| &self.upcoming()[r]);
                self.displaced = Some(Arc::new(songs.cloned().collect()));
            }
        }
    }

    pub fn displaced(&self) -> Option<&Arc<Vec<Track>>> {
        self.displaced.as_ref()
    }

    pub(crate) fn offer(&self) -> Option<u64> {
        self.undoable()
            .or_else(|| self.displaced.as_ref().map(|_| self.station))
    }

    /// Makes an edit that `undo` takes back, if it changes anything.
    pub fn undoably(&mut self, edit: impl FnOnce(&mut Self) -> bool) -> bool {
        self.no_undo();
        let without = Box::new(self.clone());
        let done = edit(self);
        self.undo = done.then(|| Undo {
            id: self.revision(),
            next: without.next_key,
            without,
        });
        done
    }

    /// Which edit `undo` takes back.
    pub fn undoable(&self) -> Option<u64> {
        self.undo.as_ref().map(|undo| undo.id)
    }

    /// The last edit is no longer taken back.
    pub(crate) fn no_undo(&mut self) {
        self.undo = None;
        self.displaced = None;
    }

    /// The same for the queue without the edit. The same new songs get the same keys there.
    pub(super) fn also(&mut self, what: impl FnOnce(&mut Self)) {
        if let Some(Undo { without, .. }) = &mut self.undo {
            self.next_key = self.next_key.max(without.next_key);
            without.next_key = self.next_key;
            what(without);
        }
    }

    /// The music is about to go on to `next`. The songs up to there have had their turn
    /// without the edit too. Round to the start again, or on to one that came after the
    /// edit, there is no telling where the queue would be.
    pub(super) fn went_on(&mut self, next: usize) {
        let Some(mut undo) = self.undo.take().filter(|_| next > self.index) else {
            return;
        };
        let played = &self.keys[self.index + 1..=next];
        if played.iter().all(|key| key.0 < undo.next) {
            for key in played {
                undo.without.play(key);
            }
            self.undo = Some(undo);
        }
    }

    /// Goes on to this entry, whatever is before it.
    fn play(&mut self, key: &EntryId) {
        if let [row] = self.rows(&[*key])[..] {
            self.reorder(self.index + 1, std::iter::once(row).chain(0..row).collect());
            self.promised.remove(key);
            self.index += 1;
        }
    }

    /// Makes the queue what it would be without the last edit. Returns whether there was one.
    pub fn undo(&mut self) -> bool {
        let Some(undo) = self.undo.take() else {
            return false;
        };
        let next_key = self.next_key.max(undo.without.next_key);
        *self = *undo.without;
        self.next_key = next_key;
        // The session is saved whole, also when only marks are others now.
        self.tracks.bump();
        true
    }
}
