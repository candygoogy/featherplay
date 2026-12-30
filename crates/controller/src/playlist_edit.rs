//! Moving and removing songs within one of the account's own playlists (`Playlist::editable`),
//! one or several at once: the page's list changes at once (`move_rows`, `remove_rows`), the
//! write goes out in one request (`Source::move_in_playlist`, `Source::remove_from_playlist`),
//! and on Undo or failure the list goes back as it was (`Moved::put_back`, `Removed::put_back`).
//!
//! Moves and removals name entries, not songs (`EntryId`: a list may have a song twice): each
//! moved song goes right before the row it's dropped on, or to the end of the list with no
//! successor. Several songs are one move each, in the list's order, all before the same row,
//! so they arrive together and in their order whatever was between them.

use std::collections::HashMap;

use featherplay_core::model::TrackId;
use featherplay_ytm::{EntryId, PlaylistMove, PlaylistRemove};

/// A move made on the page's list: what to send, and how to put the list back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    /// One for each song moved, in the list's order (`Source::move_in_playlist`).
    pub moves: Vec<PlaylistMove>,
    /// The list after the move as the rows' places before it: row `i` came from `order[i]`.
    order: Vec<usize>,
}

impl Moved {
    /// Puts the list back as it was before the move, after the write failed. Rows added to
    /// its end since (a later page) stay where they are. `false`, changing nothing, for
    /// lists shorter than the moved one (it was loaded again meanwhile).
    pub fn put_back<T>(&self, rows: &mut Vec<T>, entries: &mut Vec<Option<EntryId>>) -> bool {
        let n = self.order.len();
        if rows.len() < n || entries.len() < n {
            return false;
        }
        let mut back = vec![0; n];
        for (now, &was) in self.order.iter().enumerate() {
            back[was] = now;
        }
        reorder(rows, &back);
        reorder(entries, &back);
        true
    }
}

/// Moves the rows at `picked` (places in the list, in any order) together, in the list's
/// order, to right before the row at `before`, or to the end of the list with `None` (or
/// a place past it). A `before` that's picked itself means the first row after it that
/// isn't. `rows` and `entries` are the page's songs and their entries
/// (`Playlist::entries`), changed alike.
///
/// `None`, changing nothing, when there's nothing to send: no rows picked, a place out of
/// range, lists of different lengths, a picked row or the one it goes before without an
/// entry, or the rows already where they would go.
pub fn move_rows<T>(
    rows: &mut Vec<T>,
    entries: &mut Vec<Option<EntryId>>,
    picked: &[usize],
    before: Option<usize>,
) -> Option<Moved> {
    let n = rows.len();
    if entries.len() != n {
        return None;
    }
    let mut picked = picked.to_vec();
    picked.sort_unstable();
    picked.dedup();
    if picked.is_empty() || picked.last().is_some_and(|&last| last >= n) {
        return None;
    }
    let is_picked = |i: usize| picked.binary_search(&i).is_ok();
    // The first row at or after `before` that stays put; past the end is the end.
    let successor = before.and_then(|b| (b..n).find(|&i| !is_picked(i)));
    let rest: Vec<usize> = (0..n).filter(|&i| !is_picked(i)).collect();
    let at = successor.map_or(rest.len(), |s| {
        rest.iter().position(|&i| i == s).unwrap_or(rest.len())
    });
    let order: Vec<usize> = rest[..at]
        .iter()
        .chain(&picked)
        .chain(&rest[at..])
        .copied()
        .collect();
    if order.iter().enumerate().all(|(i, &was)| i == was) {
        return None;
    }
    let successor = match successor {
        Some(s) => Some(entries[s].clone()?),
        None => None,
    };
    let moves = picked
        .iter()
        .map(|&i| {
            Some(PlaylistMove {
                entry: entries[i].clone()?,
                before: successor.clone(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    reorder(rows, &order);
    reorder(entries, &order);
    Some(Moved { moves, order })
}

/// Reorders the first `order.len()` items of `list` so that item `i` is the one that was
/// at `order[i]`; the rest stay. `order` is a permutation of `0..order.len()`.
fn reorder<T>(list: &mut Vec<T>, order: &[usize]) {
    let rest = list.split_off(order.len());
    let mut old: Vec<Option<T>> = std::mem::take(list).into_iter().map(Some).collect();
    list.extend(order.iter().filter_map(|&was| old[was].take()));
    list.extend(rest);
}

/// Rows removed together that stood side by side, with the rows kept around them.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Run<T> {
    /// The entry of the first kept row after the run, and of the last one before it (rows
    /// with an entry only): where the run goes back.
    next: Option<EntryId>,
    prev: Option<EntryId>,
    /// The kept rows without an entry (songs no longer available, which stay where they are)
    /// between the run and `next`, and between `prev` (or the list's start) and the run.
    gap_next: usize,
    gap_prev: usize,
    /// Each row, its entry and when it was added, in the list's order.
    rows: Vec<(T, EntryId, Option<u64>)>,
}

/// A removal taken from a playlist's list at once: what to send (`items`), and how to put
/// the rows back on Undo or a failed write (`put_back`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removed<T> {
    /// What `Source::remove_from_playlist` sends, in the list's order.
    pub items: Vec<PlaylistRemove>,
    runs: Vec<Run<T>>,
    /// The list carried `added` timestamps.
    had_added: bool,
}

impl<T> Removed<T> {
    /// Puts the removed rows back, each run right before the kept row that followed it, or
    /// right after the one before it when that one's gone or there was none (the list's
    /// end), or at the start where it was: found by entry, as places in the list may have
    /// changed since (another removal, a reorder, a later page), with the rows without an
    /// entry that stood between kept as they were. `false`, changing nothing, when a run
    /// finds neither row (the list was loaded again, or another removal took both): the
    /// page reads the playlist again.
    pub fn put_back(
        self,
        rows: &mut Vec<T>,
        entries: &mut Vec<Option<EntryId>>,
        added: &mut Vec<Option<u64>>,
    ) -> bool {
        if rows.len() != entries.len() || (self.had_added && added.len() != rows.len()) {
            return false;
        }
        // Each run's place among the rows there now, all found first, so a run that isn't
        // changes nothing; then they go in from the first place on in one pass.
        let index: Option<HashMap<&EntryId, usize>> = (self.runs.len() > 1).then(|| {
            let mut map = HashMap::with_capacity(entries.len());
            for (i, entry) in entries.iter().enumerate() {
                if let Some(id) = entry {
                    map.entry(id).or_insert(i);
                }
            }
            map
        });
        let find = |e: &EntryId| match &index {
            Some(map) => map.get(e).copied(),
            None => entries.iter().position(|x| x.as_ref() == Some(e)),
        };
        let at = |run: &Run<T>| {
            let from = match (&run.prev, run.next.as_ref().and_then(find)) {
                (None, _) => 0,
                (Some(_), Some(i)) => return Some(i.saturating_sub(run.gap_next)),
                (Some(prev), None) => find(prev)? + 1,
            };
            Some((from + run.gap_prev).min(entries.len()))
        };
        let Some(mut places) = self
            .runs
            .into_iter()
            .map(|run| at(&run).map(|i| (i, run)))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        if places.is_empty() {
            return true;
        }
        places.sort_by_key(|(i, _)| *i);
        let extra: usize = places.iter().map(|(_, run)| run.rows.len()).sum();
        let total = rows.len() + extra;
        let mut old_rows = std::mem::replace(rows, Vec::with_capacity(total)).into_iter();
        let mut old_entries = std::mem::replace(entries, Vec::with_capacity(total)).into_iter();
        let mut old_added = self
            .had_added
            .then(|| std::mem::replace(added, Vec::with_capacity(total)).into_iter());
        let mut cur = 0;
        for (at, run) in places {
            let take = at - cur;
            rows.extend(old_rows.by_ref().take(take));
            entries.extend(old_entries.by_ref().take(take));
            if let Some(iter) = &mut old_added {
                added.extend(iter.by_ref().take(take));
            }
            cur = at;
            for (row, entry, when) in run.rows {
                rows.push(row);
                entries.push(Some(entry));
                if self.had_added {
                    added.push(when);
                }
            }
        }
        rows.extend(old_rows);
        entries.extend(old_entries);
        if let Some(iter) = old_added {
            added.extend(iter);
        }
        true
    }
}

/// Removes the rows at `picked` (places in the list, in any order) at once from `rows`,
/// `entries`, and (when not empty) `added`, returning what to send and how to put them back.
///
/// `None`, changing nothing, when there's nothing to send: no rows picked, a place out of
/// range, lists of different lengths, or a picked row without an entry (`EntryId`).
pub fn remove_rows<T>(
    rows: &mut Vec<T>,
    entries: &mut Vec<Option<EntryId>>,
    added: &mut Vec<Option<u64>>,
    picked: &[usize],
    track_id: impl Fn(&T) -> TrackId,
) -> Option<Removed<T>> {
    let n = rows.len();
    let had_added = !added.is_empty();
    if entries.len() != n || (had_added && added.len() != n) || picked.is_empty() {
        return None;
    }
    let mut is_picked = vec![false; n];
    for &i in picked {
        if i >= n {
            return None;
        }
        is_picked[i] = true;
    }
    let mut items = Vec::new();
    for (i, &p) in is_picked.iter().enumerate() {
        if p {
            items.push(PlaylistRemove {
                entry: entries[i].clone()?,
                track: track_id(&rows[i]),
            });
        }
    }
    let mut nexts = Vec::new();
    let (mut next_kept, mut gap_next) = (None, 0);
    for i in (0..n).rev() {
        if is_picked[i] {
            if i + 1 == n || !is_picked[i + 1] {
                nexts.push((next_kept.and_then(|k: usize| entries[k].clone()), gap_next));
            }
        } else if entries[i].is_some() {
            next_kept = Some(i);
            gap_next = 0;
        } else {
            gap_next += 1;
        }
    }
    let kept_len = n - items.len();
    let old_rows = std::mem::replace(rows, Vec::with_capacity(kept_len));
    let old_entries = std::mem::replace(entries, Vec::with_capacity(kept_len));
    let mut old_added =
        had_added.then(|| std::mem::replace(added, Vec::with_capacity(kept_len)).into_iter());
    let mut runs: Vec<Run<T>> = Vec::with_capacity(nexts.len());
    let (mut prev, mut gap_prev) = (None, 0);
    for (i, (row, entry)) in old_rows.into_iter().zip(old_entries).enumerate() {
        let when = old_added.as_mut().and_then(Iterator::next).flatten();
        if is_picked[i] {
            let entry = entry.expect("checked above");
            if i == 0 || !is_picked[i - 1] {
                let (next, gap_next) = nexts.pop().expect("one per span");
                runs.push(Run {
                    next,
                    prev: prev.and_then(|p: usize| entries[p].clone()),
                    gap_next,
                    gap_prev,
                    rows: vec![(row, entry, when)],
                });
            } else {
                runs.last_mut()
                    .expect("active run")
                    .rows
                    .push((row, entry, when));
            }
        } else {
            if entry.is_some() {
                prev = Some(entries.len());
                gap_prev = 0;
            } else {
                gap_prev += 1;
            }
            rows.push(row);
            entries.push(entry);
            if had_added {
                added.push(when);
            }
        }
    }
    Some(Removed {
        items,
        runs,
        had_added,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(n: usize) -> Vec<Option<EntryId>> {
        (0..n).map(|i| Some(EntryId(format!("e{i}")))).collect()
    }

    fn mv(entry: usize, before: Option<usize>) -> PlaylistMove {
        PlaylistMove {
            entry: EntryId(format!("e{entry}")),
            before: before.map(|b| EntryId(format!("e{b}"))),
        }
    }

    #[test]
    fn one_song_goes_before_the_row_it_is_dropped_on_or_to_the_end() {
        let mut rows = vec!['a', 'b', 'c', 'd'];
        let mut ids = entries(4);
        let moved = move_rows(&mut rows, &mut ids, &[3], Some(1)).expect("moved");
        assert_eq!(rows, ['a', 'd', 'b', 'c']);
        assert_eq!(moved.moves, [mv(3, Some(1))]);
        assert_eq!(ids[1], Some(EntryId("e3".into())), "the entries move along");

        let mut rows = vec!['a', 'b', 'c'];
        let mut ids = entries(3);
        let moved = move_rows(&mut rows, &mut ids, &[0], None).expect("to the end");
        assert_eq!(rows, ['b', 'c', 'a']);
        assert_eq!(moved.moves, [mv(0, None)], "the end names no successor");
    }

    #[test]
    fn several_songs_keep_their_order_and_go_together() {
        let mut rows = vec!['a', 'b', 'c', 'd', 'e', 'f'];
        let mut ids = entries(6);
        // Picked in any order, dropped on a picked row: before the next one that isn't.
        let moved = move_rows(&mut rows, &mut ids, &[4, 0, 2], Some(2)).expect("moved");
        assert_eq!(rows, ['b', 'a', 'c', 'e', 'd', 'f']);
        assert_eq!(
            moved.moves,
            [mv(0, Some(3)), mv(2, Some(3)), mv(4, Some(3))]
        );
    }

    #[test]
    fn a_move_that_changes_nothing_or_cant_be_named_sends_nothing() {
        let mut rows = vec!['a', 'b', 'c', 'd'];
        let mut ids = entries(4);
        let before = rows.clone();
        assert_eq!(move_rows(&mut rows, &mut ids, &[1, 2], Some(3)), None);
        assert_eq!(move_rows(&mut rows, &mut ids, &[3], None), None);
        assert_eq!(move_rows(&mut rows, &mut ids, &[], Some(0)), None);
        assert_eq!(move_rows(&mut rows, &mut ids, &[4], Some(0)), None);
        ids[3] = None;
        assert_eq!(move_rows(&mut rows, &mut ids, &[3], Some(0)), None);
        assert_eq!(move_rows(&mut rows, &mut ids, &[0], Some(3)), None);
        assert_eq!(move_rows(&mut rows, &mut entries(3), &[0], None), None);
        assert_eq!(rows, before);
    }

    #[test]
    fn a_failed_move_puts_the_list_back_and_keeps_rows_added_since() {
        let mut rows = vec!['a', 'b', 'c', 'd', 'e'];
        let mut ids = entries(5);
        let (rows_before, ids_before) = (rows.clone(), ids.clone());
        let moved = move_rows(&mut rows, &mut ids, &[1, 3], None).expect("moved");
        assert_eq!(rows, ['a', 'c', 'e', 'b', 'd']);
        rows.push('f');
        ids.push(Some(EntryId("e5".into())));
        assert!(moved.put_back(&mut rows, &mut ids));
        assert_eq!(rows[..5], rows_before[..]);
        assert_eq!(ids[..5], ids_before[..]);
        assert_eq!(rows[5], 'f');
        assert!(
            !moved.put_back(&mut vec!['a'], &mut entries(1)),
            "a list loaded again"
        );
    }

    #[test]
    fn removing_rows_takes_them_in_list_order_and_put_back_restores_with_appended_tail() {
        let id = |s: &&str| TrackId((*s).into());
        let mut rows = vec!["v0", "v1", "v2", "v3", "v4"];
        let mut ids = entries(5);
        let mut added = vec![Some(10), Some(20), None, Some(40), Some(50)];
        let (rows_before, ids_before, added_before) = (rows.clone(), ids.clone(), added.clone());

        // Nothing picked, a place past the end, or a picked row without an entry: nothing.
        assert_eq!(remove_rows(&mut rows, &mut ids, &mut added, &[], id), None);
        assert_eq!(remove_rows(&mut rows, &mut ids, &mut added, &[5], id), None);
        ids[0] = None;
        assert_eq!(
            remove_rows(&mut rows, &mut ids, &mut added, &[0, 1], id),
            None
        );
        ids[0] = ids_before[0].clone();
        assert_eq!(rows, rows_before);

        let removed =
            remove_rows(&mut rows, &mut ids, &mut added, &[3, 1, 3], id).expect("removed");
        assert_eq!(rows, ["v0", "v2", "v4"]);
        assert_eq!(added, [Some(10), None, Some(50)]);
        let sent = |e: &str, t: &str| PlaylistRemove {
            entry: EntryId(e.into()),
            track: TrackId(t.into()),
        };
        assert_eq!(removed.items, [sent("e1", "v1"), sent("e3", "v3")]);

        // A later page arrived before Undo or the failure: it stays at the end.
        rows.push("v5");
        ids.push(Some(EntryId("e5".into())));
        added.push(Some(60));
        assert!(removed.put_back(&mut rows, &mut ids, &mut added));
        assert_eq!(&rows[..5], &rows_before[..]);
        assert_eq!(&ids[..5], &ids_before[..]);
        assert_eq!(&added[..5], &added_before[..]);
        assert_eq!((rows[5], added[5]), ("v5", Some(60)));
    }

    /// R1 is held, R2 sends it early and takes rows around it, then R1's write fails: R1's
    /// rows go back by entry, and an Undo of R2 after that puts every row in its place.
    #[test]
    fn a_failed_removal_overlapped_by_a_later_one_goes_back_in_place() {
        let id = |s: &&str| TrackId((*s).into());
        let mut rows = vec!["v0", "v1", "v2", "v3", "v4", "v5"];
        let mut ids = entries(6);
        let mut added = Vec::new();
        let r1 = remove_rows(&mut rows, &mut ids, &mut added, &[1, 2], id).expect("r1");
        let r2 = remove_rows(&mut rows, &mut ids, &mut added, &[0, 2], id).expect("r2");
        assert_eq!(rows, ["v3", "v5"]);
        assert!(r1.put_back(&mut rows, &mut ids, &mut added));
        assert_eq!(rows, ["v1", "v2", "v3", "v5"]);
        assert!(r2.put_back(&mut rows, &mut ids, &mut added));
        assert_eq!(rows, ["v0", "v1", "v2", "v3", "v4", "v5"]);
        assert_eq!(ids, entries(6));

        // R2 took both rows around R1's: R1 can't find its place, and the page reads the
        // playlist again.
        let r1 = remove_rows(&mut rows, &mut ids, &mut added, &[2], id).expect("r1");
        remove_rows(&mut rows, &mut ids, &mut added, &[1, 2], id).expect("r2");
        assert_eq!(rows, ["v0", "v4", "v5"]);
        assert!(!r1.put_back(&mut rows, &mut ids, &mut added));
        assert_eq!(rows, ["v0", "v4", "v5"]);
    }

    #[test]
    fn undo_puts_a_song_back_after_the_unavailable_rows_before_it() {
        // Row 0 unavailable (no entry); row 1 removed, then put back: after row 0, not before.
        let mut rows = vec!['u', 'a', 'b'];
        let mut ids = entries(3);
        ids[0] = None;
        let mut added = Vec::new();
        let removed = remove_rows(&mut rows, &mut ids, &mut added, &[1], |c| {
            TrackId(c.to_string())
        })
        .expect("a removal");
        assert_eq!(rows, ['u', 'b']);
        assert!(removed.put_back(&mut rows, &mut ids, &mut added));
        assert_eq!(rows, ['u', 'a', 'b']);
        // Two runs with an unavailable row between them and none after: each in its place.
        let mut rows = vec!['p', 'a', 'u', 'b', 'v'];
        let mut ids = entries(5);
        ids[2] = None;
        ids[4] = None;
        let removed = remove_rows(&mut rows, &mut ids, &mut added, &[1, 3], |c| {
            TrackId(c.to_string())
        })
        .expect("a removal");
        assert_eq!(rows, ['p', 'u', 'v']);
        assert!(removed.put_back(&mut rows, &mut ids, &mut added));
        assert_eq!(rows, ['p', 'a', 'u', 'b', 'v']);
    }

    #[test]
    fn non_adjacent_removal_and_put_back_handle_blanks_and_duplicate_entries() {
        let mut rows = vec!['a', 'b', 'u', 'c', 'd', 'e', 'f'];
        let mut ids = vec![
            Some(EntryId("e0".into())),
            Some(EntryId("dup".into())),
            None,
            Some(EntryId("e3".into())),
            Some(EntryId("dup".into())),
            Some(EntryId("e5".into())),
            Some(EntryId("e6".into())),
        ];
        let mut added = vec![Some(1), Some(2), None, Some(4), Some(5), Some(6), Some(7)];
        let (orig_rows, orig_ids, orig_added) = (rows.clone(), ids.clone(), added.clone());
        let removed = remove_rows(&mut rows, &mut ids, &mut added, &[5, 0, 3], |c| {
            TrackId(c.to_string())
        })
        .expect("removed");
        assert_eq!(rows, ['b', 'u', 'd', 'f']);
        assert_eq!(added, [Some(2), None, Some(5), Some(7)]);
        assert!(removed.put_back(&mut rows, &mut ids, &mut added));
        // Run for `c` anchors on `next = "dup"`, which resolves to the first `"dup"` at index 0.
        assert_eq!(rows, ['a', 'c', 'b', 'u', 'd', 'e', 'f']);
        assert_eq!(ids.len(), orig_ids.len());
        assert_eq!(added.len(), orig_added.len());
        // With unique entries, non-adjacent removal + put_back is an exact inverse.
        let (mut rows, mut ids, mut added) = (orig_rows.clone(), entries(7), orig_added.clone());
        ids[2] = None;
        let ids_before = ids.clone();
        let removed = remove_rows(&mut rows, &mut ids, &mut added, &[6, 4, 3, 1, 0], |c| {
            TrackId(c.to_string())
        })
        .expect("removed");
        assert_eq!(rows, ['u', 'e']);
        assert!(removed.put_back(&mut rows, &mut ids, &mut added));
        assert_eq!((rows, ids, added), (orig_rows, ids_before, orig_added));
    }

    proptest::proptest! {
        #[test]
        fn remove_then_put_back_is_an_exact_inverse_with_appended_tail(
            len in 1usize..20,
            picks in proptest::collection::vec(0usize..20, 1..15),
            tail in 0usize..5,
            with_added in proptest::bool::ANY,
            blanks in proptest::collection::vec(proptest::bool::weighted(0.25), 20),
        ) {
            let mut rows: Vec<usize> = (0..len).collect();
            // Some rows without an entry (unavailable songs), which can't be picked.
            let mut ids: Vec<Option<EntryId>> = (0..len)
                .map(|i| (!blanks[i]).then(|| EntryId(format!("e{i}"))))
                .collect();
            let mut added: Vec<Option<u64>> = if with_added {
                (0..len).map(|i| (i % 3 != 0).then_some(1_700_000_000 + i as u64)).collect()
            } else {
                Vec::new()
            };
            let picked: Vec<usize> = picks
                .into_iter()
                .map(|i| i % len)
                .filter(|&i| !blanks[i])
                .collect();
            proptest::prop_assume!(!picked.is_empty());
            let orig_rows = rows.clone();
            let orig_ids = ids.clone();
            let orig_added = added.clone();

            let removed = remove_rows(&mut rows, &mut ids, &mut added, &picked, |i| {
                TrackId(format!("t{i}"))
            })
            .expect("valid removal");

            let mut expected_picked = picked;
            expected_picked.sort_unstable();
            expected_picked.dedup();
            proptest::prop_assert_eq!(removed.items.len(), expected_picked.len());
            proptest::prop_assert_eq!(rows.len(), len - expected_picked.len());
            proptest::prop_assert_eq!(ids.len(), rows.len());
            if with_added {
                proptest::prop_assert_eq!(added.len(), rows.len());
            }

            for extra in 0..tail {
                rows.push(1000 + extra);
                ids.push(Some(EntryId(format!("tail{extra}"))));
                if with_added {
                    added.push(Some(1_800_000_000 + extra as u64));
                }
            }

            proptest::prop_assert!(removed.put_back(&mut rows, &mut ids, &mut added));
            proptest::prop_assert_eq!(&rows[..len], &orig_rows[..]);
            proptest::prop_assert_eq!(&ids[..len], &orig_ids[..]);
            if with_added {
                proptest::prop_assert_eq!(&added[..len], &orig_added[..]);
            }
            proptest::prop_assert_eq!(rows.len(), len + tail);
        }
    }
}
