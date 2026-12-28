//! A station belongs to one queue, even when two radios have the same seed.
use super::{Arc, EntryId, HashSet, Queue};
use crate::radio::{RadioPage, Tuning};

impl Queue {
    pub fn station(&self) -> u64 {
        self.station
    }

    pub fn tuning(&self) -> Option<&Arc<Tuning>> {
        self.tuning
            .as_ref()
            .filter(|_| self.continues() && self.current().is_some())
    }

    pub(crate) fn saved_tuning(&self) -> Option<Arc<Tuning>> {
        self.tuning.clone()
    }

    pub(crate) fn set_tuning(&mut self, tuning: Option<Arc<Tuning>>) {
        if self.tuning != tuning {
            self.tuning = tuning;
            self.tracks.bump();
        }
    }

    /// The two sides of an ordinary edit get the same answer and cursor. After
    /// tuning, the old queue instead keeps its own station and next page.
    pub(crate) fn radio_page(&mut self, page: RadioPage, skipped: bool) {
        let tuning = self.tuning.clone();
        self.also(|old| {
            if old.tuning == tuning {
                old.radio_page(page.clone(), skipped);
            }
        });
        if let Some(tuning) = self.tuning.clone() {
            if tuning.tuned() {
                let before = self.tracks.len();
                let advanced = page.continuation != tuning.continuation;
                if page.continuation.is_none() || advanced {
                    self.append_new(page.tracks);
                }
                // A page skipped by the listener's filters can still have a
                // valid next page. Never follow a repeated or expired cursor.
                self.set_tuning(Some(Arc::new(Tuning {
                    continuation: page
                        .continuation
                        .filter(|_| advanced && (skipped || self.tracks.len() != before)),
                    ..(*tuning).clone()
                })));
                return;
            }
        } else {
            self.set_tuning(page.tuning);
        }
        self.append_new(page.tracks);
    }

    /// Build the candidate before taking the Undo slot. Reuse continuation
    /// deduplication against just history, the current song and retained picks.
    pub(crate) fn tune(&mut self, choice: usize, page: RadioPage) -> bool {
        let Some(tuning) = self.tuning().cloned() else {
            return false;
        };
        if choice >= tuning.choices.len() || choice == tuning.selected {
            return false;
        }
        let base = self.index + 1;
        let gone: Vec<_> = self.keys[base..]
            .iter()
            .enumerate()
            .filter_map(|(i, k)| {
                ((self.radio || self.continued.contains(k))
                    && !self.picked.contains(k)
                    && !self.promised.contains(k))
                .then_some(i)
            })
            .collect();
        let mut candidate = self.clone();
        candidate.no_undo();
        candidate.remove_items(&gone);
        let start = candidate.tracks.len();
        candidate.append_new(page.tracks);
        let count = candidate.tracks.len() - start;
        if count == 0 {
            return false;
        }
        // A standalone radio's first page belongs to its repeatable list.
        if self.radio {
            for key in &candidate.keys[start..] {
                candidate.continued.remove(key);
            }
        }
        let mut fresh: Vec<_> = (start - base..start - base + count).collect();
        if self.shuffle {
            let removed: HashSet<EntryId> = gone.iter().map(|i| self.keys[base + i]).collect();
            candidate.original = interleave(
                self.original
                    .iter()
                    .map(|k| (!removed.contains(k)).then_some(*k)),
                candidate.keys[start..].iter().copied(),
            );
            for i in (1..count).rev() {
                fresh.swap(
                    i,
                    (Self::next_random(&mut candidate.rng) % (i as u64 + 1)) as usize,
                );
            }
        }
        let mut kept = 0..;
        let slots = (0..self.upcoming().len()).map(|i| {
            if gone.binary_search(&i).is_ok() {
                None
            } else {
                kept.next()
            }
        });
        candidate.reorder(base, interleave(slots, fresh.into_iter()));
        candidate.set_tuning(Some(Arc::new(Tuning {
            selected: choice,
            continuation: page.continuation,
            ..(*tuning).clone()
        })));
        self.undoably(|q| {
            *q = candidate;
            true
        })
    }
}

/// Fill the outgoing slots first, then put the rest of the answer at the end.
fn interleave<T>(
    slots: impl Iterator<Item = Option<T>>,
    mut new: impl Iterator<Item = T>,
) -> Vec<T> {
    let mut result: Vec<_> = slots
        .filter_map(|slot| slot.or_else(|| new.next()))
        .collect();
    result.extend(new);
    result
}
