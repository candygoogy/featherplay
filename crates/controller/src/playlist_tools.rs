//! Finding, sorting and selecting a playlist's loaded rows. The page keeps the rows and
//! selection. `visible_order` tells it which rows to show and in what order. `clicked` handles
//! selection and `repick` carries it over when the order changes. Removal and the other bulk
//! actions are controller `Action`s (`PlaylistAction`, `QueueAction`).

use std::cmp::Ordering;

use featherplay_core::model::Track;
use featherplay_core::text::{folded, holds};

/// How a playlist's loaded rows are ordered on the page (the view only, never the playlist).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PlaylistSort {
    /// The playlist's own order as loaded (and reordered).
    #[default]
    Custom,
    Title,
    Artist,
    /// When each song was added (`Playlist::added`), offered when any row has it. Rows
    /// without it always sort last.
    DateAdded,
}

/// Sort direction for [`PlaylistSort`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SortDirection {
    #[default]
    Ascending,
    Descending,
}

/// What `query` looks for in a playlist: each of its words, `folded`.
pub fn words(query: &str) -> Vec<Vec<char>> {
    let words = query.split_whitespace();
    words.map(|w| folded(w).collect()).collect()
}

/// The rows that show, as indices into `tracks`: those that hold every word of `query`
/// in their title (as shown or as written), an artist or the album, as Library's filter
/// compares (`text::folded`: styled letters as they show, any case), in `sort`'s order.
/// Rows alike keep the playlist's order. `added` is `Playlist::added` (may be empty).
pub fn visible_order<T: std::borrow::Borrow<Track>>(
    tracks: &[T],
    added: &[Option<u64>],
    query: &str,
    sort: PlaylistSort,
    dir: SortDirection,
) -> Vec<usize> {
    let words = words(query);
    let mut shown: Vec<usize> = (0..tracks.len())
        .filter(|&i| words.iter().all(|w| holds_word(tracks[i].borrow(), w)))
        .collect();
    let by_dir = |o: Ordering| match dir {
        SortDirection::Ascending => o,
        SortDirection::Descending => o.reverse(),
    };
    match sort {
        PlaylistSort::Custom if dir == SortDirection::Descending => shown.reverse(),
        PlaylistSort::Custom => {}
        PlaylistSort::Title => {
            let mut keyed: Vec<(usize, String)> = shown
                .into_iter()
                .map(|i| (i, folded(&tracks[i].borrow().display_title()).collect()))
                .collect();
            keyed.sort_by(|a, b| by_dir(a.1.cmp(&b.1)));
            return keyed.into_iter().map(|(i, _)| i).collect();
        }
        PlaylistSort::Artist => {
            let mut keyed: Vec<(usize, String, String)> = shown
                .into_iter()
                .map(|i| {
                    let t = tracks[i].borrow();
                    (i, folded_artists(t), folded(&t.display_title()).collect())
                })
                .collect();
            fn artist(a: &str) -> Option<&str> {
                (!a.is_empty()).then_some(a)
            }
            keyed.sort_by(|a, b| {
                last_if_none(artist(&a.1), artist(&b.1), by_dir).then_with(|| a.2.cmp(&b.2))
            });
            return keyed.into_iter().map(|(i, ..)| i).collect();
        }
        PlaylistSort::DateAdded => {
            let when = |i: usize| added.get(i).copied().flatten();
            shown.sort_by(|&a, &b| last_if_none(when(a), when(b), by_dir));
        }
    }
    shown
}

fn folded_artists(t: &Track) -> String {
    let mut out = String::new();
    for a in &t.artists {
        let name = a.name.trim();
        if name.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.extend(folded(name));
    }
    out
}

/// Whether the page shows the playlist's own order, whole: only then can its rows be moved.
pub fn shows_own_order(query: &str, sort: PlaylistSort, dir: SortDirection) -> bool {
    sort == PlaylistSort::Custom && dir == SortDirection::Ascending && query.trim().is_empty()
}

/// Which rows are picked after a click on row `i` of `picked`, with Ctrl or Shift held, and
/// where a later Shift+click's range starts. Ctrl+Shift adds the range to the rows picked.
pub fn clicked(
    picked: &[bool],
    anchor: Option<usize>,
    i: usize,
    ctrl: bool,
    shift: bool,
) -> (Vec<bool>, Option<usize>) {
    let n = picked.len();
    if i >= n {
        return (picked.to_vec(), anchor);
    }
    match anchor.filter(|&a| shift && a < n) {
        Some(a) => {
            let range = a.min(i)..=a.max(i);
            let now = (0..n)
                .map(|k| range.contains(&k) || (ctrl && picked[k]))
                .collect();
            (now, Some(a))
        }
        None if ctrl => {
            let mut now = picked.to_vec();
            now[i] = !now[i];
            (now, Some(i))
        }
        None => ((0..n).map(|k| k == i).collect(), Some(i)),
    }
}

/// The picks of rows shown in order `before` (`visible_order`), for the rows shown in order
/// `after`: a sort keeps the same songs picked, and a filter drops the ones it hides, so
/// bulk actions never reach a row that doesn't show.
pub fn repick(before: &[usize], picked: &[bool], after: &[usize]) -> Vec<bool> {
    if !picked.iter().any(|&p| p) {
        return vec![false; after.len()];
    }
    let was: std::collections::HashSet<usize> = before
        .iter()
        .zip(picked)
        .filter_map(|(&row, &p)| p.then_some(row))
        .collect();
    after.iter().map(|row| was.contains(row)).collect()
}

fn holds_word(t: &Track, word: &[char]) -> bool {
    holds(&t.display_title(), word)
        || holds(&t.title, word)
        || t.artists.iter().any(|a| holds(&a.name, word))
        || t.album.as_ref().is_some_and(|a| holds(&a.title, word))
}

/// `a` and `b` in order `by`, with `None` after any value either way.
fn last_if_none<T: Ord>(a: Option<T>, b: Option<T>, by: impl Fn(Ordering) -> Ordering) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => by(a.cmp(&b)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use featherplay_core::model::{AlbumId, AlbumRef, ArtistRef, LikeStatus, TrackId, VideoType};

    use super::*;
    use PlaylistSort::*;
    use SortDirection::*;

    fn track(id: &str, title: &str, artist: &str, album: Option<&str>) -> Track {
        Track {
            id: TrackId(id.into()),
            title: title.into(),
            artists: (!artist.is_empty())
                .then(|| ArtistRef {
                    id: None,
                    name: artist.into(),
                })
                .into_iter()
                .collect(),
            album: album.map(|a| AlbumRef {
                id: AlbumId(format!("alb_{a}")),
                title: a.into(),
            }),
            duration: None,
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

    fn sample() -> (Vec<Track>, Vec<Option<u64>>) {
        let tracks = vec![
            track("t0", "Zebra", "Beta Band", Some("Moonlight")),
            track("t1", "alpha", "Alpha Duo", Some("Sunrise")),
            track("t2", "Middle", "", None),
            track("t3", "Echoes", "alpha duo", Some("Discovery")),
            track("t4", "𝐁𝐫𝐢𝐠𝐡𝐭", "Gamma", None),
        ];
        (
            tracks,
            vec![Some(300), Some(100), None, Some(200), Some(400)],
        )
    }

    #[test]
    fn find_matches_every_word_in_title_artist_or_album_as_shown() {
        let (tracks, added) = sample();
        let find = |q: &str| visible_order(&tracks, &added, q, Custom, Ascending);
        assert_eq!(find("ALPHA"), [1, 3]);
        assert_eq!(find("discovery"), [3]);
        assert_eq!(find("alpha sunrise"), [1]);
        assert_eq!(find("bright"), [4], "a styled title matches as it shows");
        assert_eq!(find("   "), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn sort_orders_the_view_and_puts_missing_values_last() {
        let (tracks, added) = sample();
        let sorted = |s, d| visible_order(&tracks, &added, "", s, d);
        assert_eq!(sorted(Title, Ascending), [1, 4, 3, 2, 0]);
        assert_eq!(sorted(Title, Descending), [0, 2, 3, 4, 1]);
        // Alpha Duo (alpha, Echoes), Beta Band, Gamma, no artist last.
        assert_eq!(sorted(Artist, Ascending), [1, 3, 0, 4, 2]);
        assert_eq!(sorted(Artist, Descending), [4, 0, 1, 3, 2]);
        assert_eq!(sorted(DateAdded, Ascending), [1, 3, 0, 4, 2]);
        assert_eq!(sorted(DateAdded, Descending), [4, 0, 3, 1, 2]);
        assert_eq!(sorted(Custom, Descending), [4, 3, 2, 1, 0]);
        assert!(shows_own_order(" ", Custom, Ascending));
        assert!(!shows_own_order("", Title, Ascending));
        assert!(!shows_own_order("", Custom, Descending));
        assert!(!shows_own_order("a", Custom, Ascending));
    }

    fn rows(picked: &[usize], n: usize) -> Vec<bool> {
        (0..n).map(|i| picked.contains(&i)).collect()
    }

    #[test]
    fn a_click_picks_one_ctrl_adds_or_drops_and_shift_picks_a_range() {
        let none = rows(&[], 6);
        assert_eq!(
            clicked(&none, None, 2, false, false),
            (rows(&[2], 6), Some(2))
        );
        let (now, anchor) = clicked(&rows(&[2], 6), Some(2), 4, true, false);
        assert_eq!((now, anchor), (rows(&[2, 4], 6), Some(4)));
        let (now, _) = clicked(&rows(&[2, 4], 6), Some(4), 2, true, false);
        assert_eq!(now, rows(&[4], 6), "Ctrl+click drops a picked row");
        // Shift: from the row clicked last, in either direction; it stays the start.
        assert_eq!(
            clicked(&rows(&[4], 6), Some(4), 1, false, true),
            (rows(&[1, 2, 3, 4], 6), Some(4))
        );
        assert_eq!(
            clicked(&rows(&[0], 6), Some(4), 5, true, true).0,
            rows(&[0, 4, 5], 6),
            "Ctrl+Shift adds the range"
        );
        // Shift with nothing clicked yet picks the one row; a row past the end changes nothing.
        assert_eq!(clicked(&none, None, 3, false, true).0, rows(&[3], 6));
        assert_eq!(
            clicked(&rows(&[1], 6), Some(1), 9, false, false).0,
            rows(&[1], 6)
        );
    }

    #[test]
    fn a_sort_keeps_the_picked_songs_and_a_filter_drops_hidden_ones() {
        let (tracks, added) = sample();
        let custom = visible_order(&tracks, &added, "", Custom, Ascending);
        // t0 and t1 picked, then sorted by title: [t1, t4, t3, t2, t0].
        let picked = rows(&[0, 1], 5);
        let by_title = visible_order(&tracks, &added, "", Title, Ascending);
        let picked = repick(&custom, &picked, &by_title);
        assert_eq!(picked, rows(&[0, 4], 5));
        // "alpha" hides t0: only t1 stays picked.
        let found = visible_order(&tracks, &added, "alpha", Title, Ascending);
        assert_eq!(found, [1, 3]);
        assert_eq!(repick(&by_title, &picked, &found), [true, false]);
    }

    proptest::proptest! {
        #[test]
        fn find_and_sort_show_each_matching_row_once_and_picks_follow_their_rows(
            specs in proptest::collection::vec(
                ("[a-zA-Z0-9 ]{1,12}", "[a-zA-Z ]{0,10}", proptest::option::of(1u64..10_000)),
                0..25
            ),
            query in "[a-z ]{0,6}",
            sort in proptest::sample::select(vec![Custom, Title, Artist, DateAdded]),
            desc in proptest::bool::ANY,
            picks in proptest::collection::vec(proptest::bool::ANY, 25),
        ) {
            let tracks: Vec<Track> = specs
                .iter()
                .enumerate()
                .map(|(i, (title, artist, _))| track(&format!("t{i}"), title, artist, None))
                .collect();
            let added: Vec<Option<u64>> = specs.iter().map(|(_, _, at)| *at).collect();
            let dir = if desc { Descending } else { Ascending };
            let all = visible_order(&tracks, &added, "", Custom, Ascending);
            let shown = visible_order(&tracks, &added, &query, sort, dir);

            // Each matching row once, whatever the order.
            let mut seen = shown.clone();
            seen.sort_unstable();
            let matching = visible_order(&tracks, &added, &query, Custom, Ascending);
            proptest::prop_assert_eq!(&seen, &matching);
            proptest::prop_assert_eq!(visible_order(&tracks, &added, &query, sort, dir), shown.clone());

            // A row picked in the whole list is picked where it shows, and only then.
            let picked = &picks[..tracks.len()];
            let now = repick(&all, picked, &shown);
            proptest::prop_assert_eq!(now.len(), shown.len());
            for (k, &row) in shown.iter().enumerate() {
                proptest::prop_assert_eq!(now[k], picked[row]);
            }
        }
    }
}
