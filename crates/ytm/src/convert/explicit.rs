//! Moving the explicit edition ahead of a clean edition when YouTube Music lists both
//! (search results, search suggestions, artist albums/singles, discography).
//!
//! Lists never drop a row and never touch video rows: matching editions are only reordered
//! within their own slots so the explicit edition comes first. Restricted accounts receive
//! no `MUSIC_EXPLICIT_BADGE` items, so clean-only lists stay untouched.

use std::collections::HashMap;
use std::time::Duration;

use featherplay_core::model::{ArtistRef, Track, VideoType};
use serde_json::Value;

use crate::{AlbumSummary, Release};

const EXPLICIT_ICON: &str = "MUSIC_EXPLICIT_BADGE";
/// Maximum difference between two tracks' lengths for them to count as clean/explicit
/// editions of the same recording.
const MAX_DURATION_DIFF: Duration = Duration::from_secs(2);

/// Whether `v[field]` holds an inline `MUSIC_EXPLICIT_BADGE` (`badges` on list rows and
/// watch-panel items, `subtitleBadges` on two-row cards).
pub(super) fn has_explicit_badge(v: &Value, field: &str) -> bool {
    v.get(field).and_then(Value::as_array).is_some_and(|list| {
        list.iter().any(|b| {
            b.pointer("/musicInlineBadgeRenderer/icon/iconType")
                .and_then(Value::as_str)
                == Some(EXPLICIT_ICON)
        })
    })
}

/// Normalises a title or artist name for matching two editions of the same work:
/// lowercased, trimmed, with internal whitespace collapsed.
fn norm(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for word in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word.to_lowercase());
    }
    out
}

/// Whether two artist lists refer to the same artist(s): compares `ArtistId`s when both
/// entries have one, otherwise normalised names. Empty artist lists never match.
fn artists_match(a: &[ArtistRef], b: &[ArtistRef]) -> bool {
    if a.is_empty() || a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).all(|(x, y)| match (&x.id, &y.id) {
        (Some(ix), Some(iy)) => ix == iy,
        _ => {
            let nx = norm(&x.name);
            !nx.is_empty() && nx == norm(&y.name)
        }
    })
}

/// Whether two optional durations are close enough (within `MAX_DURATION_DIFF`) when both
/// are known.
fn durations_match(a: Option<Duration>, b: Option<Duration>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x.abs_diff(y) <= MAX_DURATION_DIFF,
        _ => true,
    }
}

/// Bucket key for a catalogue song (`VideoType::Song` only; videos are never touched).
pub(super) fn song_bucket(t: &Track) -> Option<String> {
    if t.video_type != VideoType::Song || t.artists.is_empty() {
        return None;
    }
    let title = norm(&t.title);
    (!title.is_empty()).then_some(title)
}

/// Whether two catalogue songs (already in the same normalised-title bucket) are editions
/// of the same recording: matching artists (by id when both have one, else name) and
/// durations within 2 s when both have one.
pub(super) fn same_song_edition(a: &Track, b: &Track) -> bool {
    a.video_type == VideoType::Song
        && b.video_type == VideoType::Song
        && artists_match(&a.artists, &b.artists)
        && durations_match(a.duration, b.duration)
}

/// Bucket key for an album summary.
pub(super) fn album_bucket(a: &AlbumSummary) -> Option<String> {
    if a.artists.is_empty() {
        return None;
    }
    let title = norm(&a.title);
    (!title.is_empty()).then_some(title)
}

/// Whether two album summaries (already in the same normalised-title bucket) are editions
/// of the same album: matching artists (by id when both have one, else name) and `single`.
pub(super) fn same_album_edition(a: &AlbumSummary, b: &AlbumSummary) -> bool {
    a.single == b.single && artists_match(&a.artists, &b.artists)
}

/// Bucket key for a release on an artist's discography page (all cards belong to that
/// artist, so artist names may be omitted on cards).
pub(super) fn release_bucket(r: &Release) -> Option<(String, Option<String>)> {
    let title = norm(&r.album.title);
    (!title.is_empty()).then(|| (title, r.kind.as_deref().map(norm)))
}

/// Whether two releases in the same `(title, kind)` bucket are editions of the same
/// release: artists match when both list them, otherwise same artist page.
pub(super) fn same_release_edition(a: &Release, b: &Release) -> bool {
    if !a.album.artists.is_empty() && !b.album.artists.is_empty() {
        artists_match(&a.album.artists, &b.album.artists)
    } else {
        true
    }
}

/// Moves every explicit item (`explicit == true`) ahead of any earlier clean item
/// (`explicit == false`) in the same `bucket` that satisfies `same_edition`, shifting only
/// those matching clean items right across their own slots.
///
/// Pure permutation: no item is ever dropped, items without a matching counterpart never
/// move, and relative order among explicit items and among clean items is preserved.
pub(super) fn prefer_explicit<T, B>(
    mut items: Vec<(T, bool)>,
    mut bucket: impl FnMut(&T) -> Option<B>,
    mut same_edition: impl FnMut(&T, &T) -> bool,
) -> Vec<T>
where
    B: Eq + std::hash::Hash,
{
    let mut buckets: HashMap<B, Vec<usize>> = HashMap::new();
    for (i, (item, _)) in items.iter().enumerate() {
        if let Some(b) = bucket(item) {
            buckets.entry(b).or_default().push(i);
        }
    }
    for indices in buckets.into_values() {
        if indices.len() < 2 {
            continue;
        }
        let has_exp = indices.iter().any(|&i| items[i].1);
        let has_clean = indices.iter().any(|&i| !items[i].1);
        if !has_exp || !has_clean {
            continue;
        }
        for pos in 0..indices.len() {
            let exp_idx = indices[pos];
            if !items[exp_idx].1 {
                continue;
            }
            // Matching clean items sitting earlier in this bucket.
            let earlier_clean: Vec<usize> = indices[..pos]
                .iter()
                .copied()
                .filter(|&c| !items[c].1 && same_edition(&items[c].0, &items[exp_idx].0))
                .collect();
            if earlier_clean.is_empty() {
                continue;
            }
            // Rotate right across `[earlier_clean..., exp_idx]` so `exp_idx` lands in the
            // earliest matching clean slot and the clean items keep their relative order.
            let mut prev = exp_idx;
            for &clean_idx in earlier_clean.iter().rev() {
                items.swap(clean_idx, prev);
                prev = clean_idx;
            }
        }
    }
    items.into_iter().map(|(item, _)| item).collect()
}

/// Moves explicit catalogue songs ahead of matching clean catalogue songs without dropping
/// any rows or touching video rows.
pub(super) fn prefer_explicit_songs(items: Vec<(Track, bool)>) -> Vec<Track> {
    prefer_explicit(items, song_bucket, same_song_edition)
}

#[cfg(test)]
mod tests {
    use featherplay_core::model::{ArtistId, LikeStatus, TrackId};
    use proptest::prelude::*;

    use super::*;

    fn song(id: &str, title: &str, artist_id: Option<&str>, artist: &str, secs: u64) -> Track {
        Track {
            id: TrackId(id.into()),
            title: title.into(),
            artists: vec![ArtistRef {
                id: artist_id.map(|s| ArtistId(s.into())),
                name: artist.into(),
            }],
            album: None,
            duration: Some(Duration::from_secs(secs)),
            video_type: VideoType::Song,
            thumbnail: None,
            like: LikeStatus::Indifferent,
            like_known: false,
            episode: None,
            counterpart: None,
            explicit: false,
            library: None,
        }
    }

    #[test]
    fn clean_before_explicit_moves_explicit_first_without_dropping_any_row() {
        let items = vec![
            (
                song("clean", "Without Me", Some("UC1"), "Eminem", 291),
                false,
            ),
            (
                song("other", "Lose Yourself", Some("UC1"), "Eminem", 321),
                false,
            ),
            (song("exp", "Without Me", Some("UC1"), "Eminem", 290), true),
        ];
        let out = prefer_explicit_songs(items);
        let ids: Vec<&str> = out.iter().map(|t| t.id.0.as_str()).collect();
        assert_eq!(ids, ["exp", "other", "clean"]);
    }

    #[test]
    fn different_artist_ids_or_durations_over_2s_do_not_match() {
        let items = vec![
            (
                song("other_artist", "Track", Some("UC_A"), "Same", 200),
                false,
            ),
            (
                song("radio_edit", "Track", Some("UC_B"), "Same", 180),
                false,
            ),
            (
                song("clean_same", "Track", Some("UC_B"), "Same", 202),
                false,
            ),
            (song("exp_same", "Track", Some("UC_B"), "Same", 200), true),
        ];
        let out = prefer_explicit_songs(items);
        let ids: Vec<&str> = out.iter().map(|t| t.id.0.as_str()).collect();
        assert_eq!(
            ids,
            ["other_artist", "radio_edit", "exp_same", "clean_same"]
        );
    }

    proptest! {
        /// `prefer_explicit` never removes or duplicates a row, only permutes within a key,
        /// places every explicit item ahead of every clean item of the same key, and keeps
        /// relative order among explicit items and among clean items.
        #[test]
        fn prefer_explicit_is_a_within_key_permutation(
            input in prop::collection::vec((prop::option::of(0u8..6), any::<bool>()), 0..40)
        ) {
            let tagged: Vec<_> = input
                .iter()
                .enumerate()
                .map(|(i, &(k, exp))| ((i, k, exp), exp))
                .collect();
            let out = prefer_explicit(tagged, |&(_, k, _)| k, |a, b| a.1 == b.1);

            // Exact same length and exact same multiset of rows (a permutation).
            prop_assert_eq!(out.len(), input.len());
            let mut in_ids: Vec<usize> = (0..input.len()).collect();
            let mut out_ids: Vec<usize> = out.iter().map(|&(i, ..)| i).collect();
            out_ids.sort_unstable();
            in_ids.sort_unstable();
            prop_assert_eq!(out_ids, in_ids);

            // Key at every slot is unchanged: items only move within their own key's slots.
            for (slot, &(orig_i, k, exp)) in out.iter().enumerate() {
                prop_assert_eq!(k, input[slot].0);
                prop_assert_eq!(exp, input[orig_i].1);
                if k.is_none() {
                    prop_assert_eq!(orig_i, slot);
                }
            }

            // Within each key: all explicit items come before all clean items, preserving
            // relative order within each group.
            for key in 0u8..6 {
                let group: Vec<(usize, bool)> = out
                    .iter()
                    .filter_map(|&(i, k, exp)| (k == Some(key)).then_some((i, exp)))
                    .collect();
                let seen_clean_before_exp = group
                    .iter()
                    .skip_while(|&&(_, exp)| exp)
                    .any(|&(_, exp)| exp);
                prop_assert!(!seen_clean_before_exp, "explicit after clean for key {key}");
                let exp_indices: Vec<usize> =
                    group.iter().filter(|&&(_, e)| e).map(|&(i, _)| i).collect();
                let clean_indices: Vec<usize> =
                    group.iter().filter(|&&(_, e)| !e).map(|&(i, _)| i).collect();
                prop_assert!(exp_indices.windows(2).all(|w| w[0] < w[1]));
                prop_assert!(clean_indices.windows(2).all(|w| w[0] < w[1]));
            }
        }
    }
}
