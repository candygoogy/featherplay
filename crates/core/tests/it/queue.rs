use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use featherplay_core::model::{LikeStatus, RepeatMode, Track};
use featherplay_core::player::{Effect, Input, ListEnd, PlaybackPrefs, Player};
use featherplay_core::queue::{BackAction, EntryId, Queue};
use proptest::{prop_assert, prop_assert_eq};

use crate::support::{id, prefs, track, tracks, upcoming};

fn ids(tracks: &[Track]) -> Vec<&str> {
    tracks.iter().map(|t| t.id.0.as_str()).collect()
}

fn current_id(queue: &Queue) -> Option<&str> {
    queue.current().map(|t| t.id.0.as_str())
}

/// `advance` from near the end of a list, by repeat mode.
#[test]
fn advance_follows_the_repeat_mode() {
    // (mode, the current track's index, what each advance gives, then current, upcoming)
    type Case = (
        RepeatMode,
        usize,
        &'static [Option<&'static str>],
        &'static str,
        &'static [&'static str],
    );
    let cases: [Case; 3] = [
        // Off at the end: nothing, and the last track stays current, so a later
        // continuation can still follow it.
        (RepeatMode::Off, 1, &[Some("c"), None], "c", &[]),
        (RepeatMode::All, 2, &[Some("a")], "a", &["b", "c"]),
        (RepeatMode::One, 1, &[Some("b"), Some("b")], "b", &["c"]),
    ];
    for (mode, start, advances, current, upcoming) in cases {
        let mut q = Queue::new();
        q.replace(tracks(&["a", "b", "c"]), start, false);
        q.set_repeat(mode);
        for want in advances {
            assert_eq!(q.advance().map(|t| t.id.0.as_str()), *want, "{mode:?}");
        }
        assert_eq!(current_id(&q), Some(current), "{mode:?}");
        assert_eq!(ids(q.upcoming()), upcoming, "{mode:?}");
    }
}

/// The tracks that will play next, in the order `advance_past` would reach them.
#[test]
fn peek_ahead_follows_the_play_order() {
    let ahead = |q: &Queue, n| -> Vec<String> {
        q.peek_ahead_past(n, |t| t.id.0 == "c")
            .map(|t| t.id.0.clone())
            .collect()
    };
    let mut q = Queue::new();
    assert!(ahead(&q, 2).is_empty());
    q.replace(tracks(&["a", "b", "c", "d", "e"]), 2, false);
    assert_eq!(ahead(&q, 3), ["d", "e"], "the end of the list");
    q.set_repeat(RepeatMode::All);
    assert_eq!(ahead(&q, 3), ["d", "e", "a"], "round to the start, past c");
    q.replace(tracks(&["a", "b", "c"]), 0, false);
    assert_eq!(ahead(&q, 5), ["b", "a"], "one lap at most");
    q.set_repeat(RepeatMode::One);
    assert_eq!(ahead(&q, 3), ["a"], "the current track again");
    q.replace(tracks(&["c"]), 0, true);
    assert_eq!(ahead(&q, 3), ["c"], "repeat one ignores the filter");
    assert!(ahead(&q, 0).is_empty());
    q.set_repeat(RepeatMode::All);
    assert!(ahead(&q, 3).is_empty(), "every entry was passed over");
}

#[test]
fn back_after_3s_restarts() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 1, false);
    assert_eq!(q.back(Duration::from_millis(3001)), BackAction::Restart);
    assert_eq!(current_id(&q), Some("b"));
    assert_eq!(q.back(Duration::from_secs(2)), BackAction::Previous);
    assert_eq!(current_id(&q), Some("a"));
}

#[test]
fn shuffle_keeps_current_and_is_permutation() {
    let original = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
    let mut q = Queue::new();
    q.replace(tracks(&original), 2, false);

    q.set_shuffle(true, 42);
    assert_eq!(current_id(&q), Some("c"));
    let shuffled = ids(q.upcoming());
    assert_ne!(
        shuffled,
        &original[3..],
        "seed 42 should reorder the upcoming tracks"
    );
    let mut sorted = shuffled.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, &original[3..]);

    q.set_shuffle(false, 0);
    assert_eq!(current_id(&q), Some("c"));
    assert_eq!(ids(q.upcoming()), &original[3..]);
}

#[test]
fn move_and_remove_adjust_upcoming() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c", "d", "e"]), 0, false);
    assert_eq!(ids(q.upcoming()), ["b", "c", "d", "e"]);

    q.move_items(&[0], 2);
    assert_eq!(ids(q.upcoming()), ["c", "d", "b", "e"]);
    q.move_items(&[3], 0);
    assert_eq!(ids(q.upcoming()), ["e", "c", "d", "b"]);

    q.remove_items(&[1]);
    assert_eq!(ids(q.upcoming()), ["e", "d", "b"]);
    // Out-of-range indices are ignored.
    assert!(!q.remove_items(&[9]) && !q.move_items(&[0], 9));
    assert_eq!(ids(q.upcoming()), ["e", "d", "b"]);

    // Several go together, in the order they have.
    q.enqueue(tracks(&["f", "g"]));
    assert!(q.move_items(&[1, 3], 0));
    assert_eq!(ids(q.upcoming()), ["d", "f", "e", "b", "g"]);
    assert!(!q.move_items(&[0, 1], 4) && !q.move_items(&[3, 4], 3));
    assert!(q.remove_items(&[0, 2, 4]));
    assert_eq!(ids(q.upcoming()), ["f", "b"]);
    assert_eq!(current_id(&q), Some("a"));
}

#[test]
fn moves_count_only_the_rows_left_before_the_play_next_and_autoplay_boundaries() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c", "d", "e", "f", "g", "h"]), 1, false);
    q.restore_picks(&[2, 3], &[2, 3]);
    q.restore_continuation_indices(&[5, 6, 7]);
    let keys = q.entry_ids();
    // Drop both Play next rows just before autoplay. They no longer come first.
    assert!(q.move_items(&[0, 1], 1));
    assert_eq!(ids(q.upcoming()), ["e", "c", "d", "f", "g", "h"]);
    assert!(q.promised_indices().is_empty());
    assert_eq!(q.autoplay_start(), Some(3));

    // Bring a block spanning the divider to the front. Both autoplay rows
    // are now among the list's own, even though the block kept their order.
    assert!(q.move_items(&[2, 3, 4], 0));
    assert_eq!(ids(q.upcoming()), ["d", "f", "g", "e", "c", "h"]);
    assert_eq!(q.picked_indices(), [2, 3, 4, 6]);
    assert_eq!(q.continuation_indices(), [7]);

    assert!(q.move_items(&[0, 2, 5], 3));
    assert_eq!(ids(q.upcoming()), ["f", "e", "c", "d", "g", "h"]);
    let expected = [0, 1, 5, 4, 2, 3, 6, 7].map(|i| keys[i]);
    assert_eq!(q.entry_ids().as_slice(), expected);
    assert_eq!(q.continuation_indices(), [7]);
}

#[test]
fn needs_continuation_only_for_radio() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 0, false);
    assert!(!q.needs_continuation());

    q.replace(tracks(&["a", "b", "c", "d", "e", "f", "g"]), 0, true);
    assert!(!q.needs_continuation());
    q.advance();
    assert!(q.needs_continuation());
}

#[test]
fn append_continuation_skips_duplicates() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 1, true);
    let mut page = tracks(&["a", "c", "video", "d", "e", "d", "other"]);
    // The rejected video's other ID is already in history. Its own ID is
    // still free for a later entry, which then excludes the final duplicate.
    page[2].counterpart = Some(Box::new(track("a")));
    page[3].counterpart = Some(Box::new(track("video")));
    page[6].counterpart = Some(Box::new(track("video")));
    q.append_continuation(page);
    assert_eq!(ids(q.upcoming()), ["c", "d", "e"]);
    let revision = q.revision();
    q.append_continuation(tracks(&["a", "video", "e"]));
    assert_eq!(q.revision(), revision, "no fresh recordings");
}

/// A long playlist's later pages, arriving after a play from it started: they follow the
/// list's own upcoming tracks, before what autoplay added once the list ran short.
#[test]
fn a_list_extended_after_it_started_goes_on_before_autoplay() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b"]), 1, false);
    q.append_continuation(tracks(&["x", "y"]));
    q.extend_list(tracks(&["c", "d"]), None);
    assert_eq!(ids(q.upcoming()), ["c", "d", "x", "y"]);
    assert_eq!(q.autoplay_start(), Some(2));
}

/// An artist starts with so few songs that autoplay's are there before the others of the
/// artist, and some of those are among them.
#[test]
fn a_list_that_goes_on_takes_its_songs_back_from_autoplay() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b"]), 0, false);
    q.append_continuation(tracks(&["x", "d", "y"]));
    q.extend_list(tracks(&["c", "d"]), None);
    assert_eq!(ids(q.upcoming()), ["b", "c", "d", "x", "y"]);
    assert_eq!(q.autoplay_start(), Some(3));
}

/// Songs added to the queue while a long playlist's later pages still arrive go after the
/// whole list, as they would had it all been read: the pages go in before them. Play next
/// stays right after the current song, and autoplay after all of it.
#[test]
fn a_list_extended_after_songs_were_added_goes_on_before_them() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b"]), 0, false);
    q.enqueue(tracks(&["x"]));
    q.play_next(track("n"));
    q.append_continuation(tracks(&["auto"]));
    q.extend_list(tracks(&["c", "d"]), None);
    assert_eq!(ids(q.upcoming()), ["n", "b", "c", "d", "x", "auto"]);
}

/// The same with shuffle on: the pages are mixed in among the list's own songs, never
/// after a song added to the queue; turned off, the queued order has them before it too.
#[test]
fn a_shuffled_list_extended_after_songs_were_added_keeps_them_last() {
    let mut q = Queue::new();
    q.set_shuffle(true, 7);
    q.replace(tracks(&["a", "b", "c"]), 0, false);
    q.enqueue(tracks(&["x"]));
    q.extend_list(tracks(&["d", "e"]), None);
    assert_eq!(ids(q.upcoming()).last(), Some(&"x"));
    q.set_shuffle(false, 0);
    assert_eq!(ids(q.upcoming()).last(), Some(&"x"));
}

#[test]
fn a_removed_song_does_not_move_later_pages_past_the_end_of_a_shuffled_list() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b"]), 0, false);
    q.set_shuffle(true, 7);
    q.enqueue(tracks(&["keep", "remove"]));
    assert!(q.remove_items(&[2]));
    q.extend_list(tracks(&["c"]), None);
    q.set_shuffle(false, 0);
    assert_eq!(ids(q.upcoming()), ["b", "c", "keep"]);
}

/// Up next cleared while a long playlist's later pages still arrive: they don't fill it
/// again. A new play from a list takes them once more.
#[test]
fn a_list_cleared_after_it_started_takes_no_more_of_its_tracks() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 0, false);
    q.clear_upcoming();
    q.extend_list(tracks(&["d", "e"]), None);
    assert!(q.upcoming().is_empty(), "{:?}", ids(q.upcoming()));

    q.replace(tracks(&["a", "b"]), 0, false);
    q.extend_list(tracks(&["c"]), None);
    assert_eq!(ids(q.upcoming()), ["b", "c"]);
}

/// After Shuffle, the songs still to come are mixed in among the upcoming ones, never
/// before the current track nor after autoplay's.
#[test]
fn a_shuffled_list_extended_after_it_started_mixes_the_new_tracks_in() {
    let names = |prefix: &str| (0..20).map(|i| format!("{prefix}{i}")).collect::<Vec<_>>();
    let (first, more) = (names("a"), names("b"));
    let first: Vec<&str> = first.iter().map(String::as_str).collect();
    let more: Vec<&str> = more.iter().map(String::as_str).collect();
    let mut q = Queue::new();
    q.replace(tracks(&first), 0, false);
    q.append_continuation(tracks(&["x"]));
    q.extend_list(tracks(&more), Some(7));

    assert_eq!(current_id(&q), Some("a0"));
    let upcoming = ids(q.upcoming());
    assert_eq!(upcoming.last(), Some(&"x"), "autoplay stays last");
    let list = &upcoming[..upcoming.len() - 1];
    let mut got = list.to_vec();
    got.sort_unstable();
    let mut want: Vec<&str> = first[1..].iter().chain(&more).copied().collect();
    want.sort_unstable();
    assert_eq!(got, want);
    let old = |id: &&str| id.starts_with('a');
    assert!(
        !list[..19].iter().all(old),
        "the new tracks all went after the old ones: {list:?}"
    );
}

/// A whole page owns the same random draws as its individual entries. The old
/// shuffle order must also survive appended songs, a removed entry and duplicates.
#[test]
fn a_mixed_page_matches_inserting_each_track_in_turn() {
    for seed in [0, 1, 7, 42, u64::MAX] {
        let mut page = Queue::new();
        page.replace(tracks(&["a", "b", "c", "a", "d", "e"]), 1, false);
        page.set_shuffle(true, seed);
        page.remove_items(&[2]);
        page.enqueue(tracks(&["added"]));
        page.append_continuation(tracks(&["autoplay"]));
        let mut singles = page.clone();
        let more: Vec<_> = (0..100).map(|i| track(&format!("t{i}"))).collect();
        for t in &more {
            singles.extend_list(vec![t.clone()], None);
        }
        page.extend_list(more, None);
        assert_eq!(page.all(), singles.all());
        assert_eq!(page.continuation_indices(), singles.continuation_indices());
        page.set_shuffle(false, 0);
        singles.set_shuffle(false, 0);
        assert_eq!(page.all(), singles.all());
    }
}

#[test]
fn autoplay_starts_at_the_first_continued_track() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 0, true);
    assert!(q.is_radio());
    assert_eq!(q.autoplay_start(), None);

    q.append_continuation(tracks(&["d", "e"]));
    assert_eq!(ids(q.upcoming()), ["b", "c", "d", "e"]);
    assert_eq!(q.autoplay_start(), Some(2));

    // Play next goes before the radio; the divider moves down with it.
    q.play_next(track("x"));
    assert_eq!(q.autoplay_start(), Some(3));
    q.advance();
    q.advance();
    q.advance();
    assert_eq!(ids(q.upcoming()), ["d", "e"]);
    assert_eq!(q.autoplay_start(), Some(0));

    // A new queue has no continuation yet.
    q.replace(tracks(&["a", "b"]), 0, false);
    assert!(!q.is_radio());
    assert_eq!(q.autoplay_start(), None);
}

#[test]
fn dropping_autoplay_keeps_user_picks_below_the_divider() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 0, false);
    q.append_continuation(tracks(&["d", "e", "f"]));
    q.move_items(&[0], 4);
    q.move_items(&[0], 2);
    let (shown, from) = q.shared();
    assert!(q.drop_upcoming_continuation());
    assert_eq!(ids(q.upcoming()), ["c", "b"]);
    assert_eq!(ids(&shown[from..]), ["d", "e", "c", "f", "b"]);
    assert!(!q.drop_upcoming_continuation());
    assert_eq!(q.autoplay_start(), None);
}

#[test]
fn moving_an_autoplay_track_above_the_divider_promotes_it() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 0, true);
    q.append_continuation(tracks(&["d", "e"]));
    assert_eq!(ids(q.upcoming()), ["b", "c", "d", "e"]);
    assert_eq!(q.autoplay_start(), Some(2));

    // Moving an autoplay track above the user's queue keeps the divider above the rest.
    q.move_items(&[2], 0);
    assert_eq!(ids(q.upcoming()), ["d", "b", "c", "e"]);
    assert_eq!(q.autoplay_start(), Some(3));

    // Moving within autoplay when everything upcoming is autoplay keeps the divider at 0.
    q.replace(tracks(&["a"]), 0, true);
    q.append_continuation(tracks(&["d", "e"]));
    assert_eq!(q.autoplay_start(), Some(0));
    q.move_items(&[1], 0);
    assert_eq!(ids(q.upcoming()), ["e", "d"]);
    assert_eq!(q.autoplay_start(), Some(0));
}

/// Play next on an Up next row moves it to the top, without a copy, and makes it the user's
/// pick: Add to queue goes after it, even when every song to come was autoplay's.
#[test]
fn play_next_on_an_autoplay_row_moves_it_out_of_autoplay() {
    let mut q = Queue::new();
    q.replace(tracks(&["a"]), 0, true);
    q.append_continuation(tracks(&["d", "e", "f"]));
    assert_eq!(q.autoplay_start(), Some(0));

    q.play_next_upcoming(&[2]);
    assert_eq!(ids(q.upcoming()), ["f", "d", "e"]);
    assert_eq!(q.autoplay_start(), Some(1));
    q.enqueue(tracks(&["x"]));
    assert_eq!(ids(q.upcoming()), ["f", "x", "d", "e"]);
    // Both are the user's own doing, and Up next says so.
    assert_eq!(q.picked_ranges().first(), Some(&(0..2)));
    assert_eq!(q.picked_ranges().len(), 1);
    q.move_items(&[1], 3);
    assert_eq!(q.picked_ranges(), [0..1, 3..4]);
    q.move_items(&[3], 1);

    // Already on top, it still stops being autoplay's, and the session saves that.
    let revision = q.revision();
    q.play_next_upcoming(&[2]);
    q.play_next_upcoming(&[0]);
    assert_eq!(ids(q.upcoming()), ["d", "f", "x", "e"]);
    assert_eq!(q.autoplay_start(), Some(3));
    assert_ne!(q.revision(), revision);
    assert!(!q.play_next_upcoming(&[9]));

    // Two at once, one of them autoplay's.
    q.append_continuation(tracks(&["g"]));
    assert!(q.play_next_upcoming(&[1, 3]));
    assert_eq!(ids(q.upcoming()), ["f", "e", "d", "x", "g"]);
    assert_eq!(q.autoplay_start(), Some(4));
}

/// With shuffle on, Add to queue goes before autoplay's songs in queued order too, after the
/// songs queued before it, even with an autoplay song already played: turned off, the order
/// is still Play next's, then Add to queue's, then autoplay's.
#[test]
fn shuffled_queue_keeps_its_queued_order_around_autoplay() {
    let mut q = Queue::new();
    q.set_shuffle(true, 7);
    q.replace(tracks(&["a"]), 0, true);
    q.append_continuation(tracks(&["d", "e", "f"]));
    q.advance();
    assert_eq!(current_id(&q), Some("d"));
    q.play_next(track("p"));
    q.enqueue(tracks(&["x", "y"]));
    assert_eq!(ids(q.upcoming()), ["p", "x", "y", "e", "f"]);
    assert_eq!(q.autoplay_start(), Some(3));

    q.set_shuffle(false, 0);
    assert_eq!(ids(q.upcoming()), ["p", "x", "y", "e", "f"]);
    assert_eq!(q.autoplay_start(), Some(3));
}

/// The autoplay marks saved with a session come back on the same entries; marks past the
/// queue's end (a hand-edited file) are dropped.
#[test]
fn autoplay_marks_come_back_by_position() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b"]), 0, true);
    q.append_continuation(tracks(&["c", "d"]));
    q.advance();
    q.advance();
    let marks = q.continuation_indices();
    assert_eq!(marks, [2, 3]);

    let mut back = Queue::new();
    back.replace(q.all().0.to_vec(), 1, true);
    back.restore_continuation_indices(&[2, 3, 7, usize::MAX]);
    assert_eq!(back.autoplay_start(), Some(0));
    assert_eq!(back.continuation_indices(), [2, 3]);
}

/// The entries to come swap to their other version whole, and back, as
/// `Track::into_video_version` and `into_song_version` make them; a video that learns its
/// song version becomes the song.
#[test]
fn entries_swap_versions_whole() {
    use featherplay_core::model::VideoType;
    let video = |s: &str| Track {
        video_type: VideoType::MusicVideo,
        thumbnail: Some(format!("{s}.jpg")),
        ..track(s)
    };
    let song = |s: &str| Track {
        title: format!("Song {s}"),
        ..track(s)
    };
    let with_song = Track {
        counterpart: Some(Box::new(song("s"))),
        explicit: false,
        library: None,
        ..video("v")
    };
    let copy = with_song.clone();
    let storage = std::ptr::from_ref(copy.counterpart.as_deref().unwrap());
    let as_song = copy.into_song_version();
    assert!(std::ptr::eq(
        storage,
        as_song.counterpart.as_deref().unwrap()
    ));
    let mut q = Queue::new();
    q.replace(vec![track("a"), as_song.clone(), video("w")], 0, false);

    assert!(q.set_versions(false));
    assert_eq!(q.upcoming()[0], as_song.clone().into_video_version());
    assert_eq!(q.upcoming()[0], with_song);
    assert!(q.set_versions(true));
    assert_eq!(q.upcoming()[0], as_song);
    assert!(!q.set_versions(true), "nothing left to swap");

    assert!(q.set_song_version(&featherplay_core::model::TrackId("w".into()), &song("t")));
    let w = Track {
        counterpart: Some(Box::new(song("t"))),
        explicit: false,
        library: None,
        ..video("w")
    };
    assert_eq!(q.upcoming()[1], w.into_song_version());
}

/// The revision moves with every change to the entries and stays while only the current
/// track or the modes change, so the session's queue is written again only when it changed.
#[test]
fn the_revision_moves_with_the_entries_only() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 0, false);
    let mut other = Queue::new();
    other.replace(tracks(&["a", "b", "c"]), 0, false);
    assert_ne!(q.revision(), other.revision(), "two queues never share one");

    let replaced = q.revision();
    q.advance();
    q.back(Duration::ZERO);
    q.set_repeat(RepeatMode::All);
    assert_eq!(q.revision(), replaced, "moving through the queue, a mode");
    q.set_duration(|t| t.id.0 == "b", Duration::from_secs(1));
    let timed = q.revision();
    assert_ne!(timed, replaced, "a duration learnt");
    q.set_duration(|t| t.id.0 == "b", Duration::from_secs(1));
    q.set_like(&track("a").id, track("a").like);
    assert_eq!(q.revision(), timed, "nothing changed");

    q.enqueue(tracks(&["d"]));
    assert_ne!(q.revision(), timed);

    // What Play next put ahead no longer waits there, which the session has to know.
    q.play_next(track("e"));
    let promised = q.revision();
    q.advance();
    assert!(q.promised_indices().is_empty());
    assert_ne!(q.revision(), promised, "a promise kept");
}

/// The window's copy of up next shares the queue's entries (`shared`): moving through the
/// queue keeps them shared, a change copies them first and leaves the shared copy as it was,
/// and nothing that changes nothing copies them.
#[test]
fn shared_entries_are_copied_only_when_they_change() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c", "d"]), 0, false);
    let (shown, from) = q.shared();
    assert_eq!((ids(&shown[from..]), from), (vec!["b", "c", "d"], 1));
    q.advance();
    q.set_like(&track("a").id, track("a").like);
    q.set_versions(true);
    assert!(!q.set_current_song_version(&track("other").id, &track("song")));
    q.move_items(&[0], 0);
    let (still, from) = q.shared();
    assert!(std::sync::Arc::ptr_eq(&shown, &still), "nothing changed");
    assert_eq!(from, 2);

    q.remove_items(&[0]);
    assert_eq!(ids(q.upcoming()), ["d"]);
    assert_eq!(
        ids(&shown),
        ["a", "b", "c", "d"],
        "the shared copy as it was"
    );
    q.clear_upcoming();
    assert!(q.upcoming().is_empty());
    assert_eq!(shown.len(), 4);
}

#[test]
fn clearing_a_long_queue_releases_the_space_for_its_entry_ids() {
    for shared in [false, true] {
        let mut q = Queue::new();
        q.replace(vec![track("song"); 5000], 1, false);
        let first = q.entry_ids()[..2].to_vec();
        let shown = shared.then(|| q.entry_ids());
        q.clear_upcoming();
        let kept = q.entry_ids();
        assert_eq!(kept.as_slice(), first);
        if let Some(shown) = shown {
            assert_eq!(shown.len(), 5000);
        }
        assert!(
            kept.capacity() < 2500,
            "still holds {} IDs",
            kept.capacity()
        );
        q.clear_upcoming();
        assert!(std::sync::Arc::ptr_eq(&kept, &q.entry_ids()));
    }
}

#[test]
fn removing_all_but_two_upcoming_songs_releases_the_space_between_them() {
    let gone: Vec<_> = (0..4998).filter(|&i| i != 4 && i != 4997).collect();
    for shared in [false, true] {
        let mut q = Queue::new();
        let mut songs = vec![track("song"); 5000];
        songs[6] = track("next");
        songs[4999] = track("last");
        q.replace(songs, 1, false);
        let kept = [0, 1, 6, 4999].map(|i| q.entry_ids()[i]);
        let shown = shared.then(|| (q.shared().0, q.entry_ids()));

        assert!(q.remove_items(&gone));
        let (songs, from) = q.shared();
        let keys = q.entry_ids();
        assert_eq!(from, 2);
        assert_eq!(ids(&songs), ["song", "song", "next", "last"]);
        assert_eq!(keys.as_slice(), kept);
        if let Some((old_songs, old_keys)) = shown {
            assert_eq!(old_songs.len(), 5000);
            assert_eq!(old_keys.len(), 5000);
            assert_eq!(old_keys[4999], kept[3]);
        }
        assert!(
            songs.capacity() < 2500 && keys.capacity() < 2500,
            "still holds space for {} songs and {} IDs",
            songs.capacity(),
            keys.capacity()
        );
    }
}

/// What Play next put ahead stays next, in that order, when shuffle is turned off with
/// songs of the list unplayed before the current one, and when a later page of the list
/// comes. A song it took from the end is no longer one the list goes on before.
#[test]
fn what_was_put_next_stays_next() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c", "d", "e"]), 0, false);
    q.set_shuffle(true, 1);
    assert_eq!(ids(q.upcoming()), ["e", "d", "c", "b"]);
    q.advance();
    q.play_next_upcoming(&[1, 2]);
    q.set_shuffle(false, 0);
    assert_eq!(ids(q.upcoming()), ["c", "b", "d"]);

    for mix in [None, Some(3)] {
        q.replace(tracks(&["a", "b"]), 0, false);
        q.enqueue(tracks(&["x", "y", "z"]));
        q.play_next_upcoming(&[1, 2]);
        q.extend_list(tracks(&["c"]), mix);
        let coming = ids(q.upcoming());
        assert_eq!((&coming[..2], coming[4]), (&["x", "y"][..], "z"));
        assert!(mix.is_some() || coming[2..4] == ["b", "c"]);
    }
}

/// Songs the user moved in before it are no reason to let it go when it moves up itself.
#[test]
fn a_song_that_was_put_next_stays_so_as_it_moves_up() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c", "d", "e", "f"]), 0, false);
    q.play_next(track("x"));
    assert!(q.move_items(&[2, 3], 0));
    assert!(q.move_items(&[2], 1));
    assert_eq!(ids(q.upcoming()), ["c", "x", "d", "b", "e", "f"]);
    for seed in 1..9 {
        q.set_shuffle(true, seed);
        assert_eq!(ids(&q.upcoming()[..2]), ["c", "x"], "seed {seed}");
    }
}

/// The places in a list of `len` that `bits` picks.
fn rows(bits: u32, len: usize) -> Vec<usize> {
    (0..len.min(32)).filter(|i| bits >> i & 1 == 1).collect()
}

/// One word for what is done to a player, and then its rows of Up next or its songs. A page
/// answers the last request for more songs.
fn step(p: &mut Player, words: &str, asked: &mut Option<Input>) {
    let (what, with) = words.split_once(' ').unwrap_or((words, ""));
    let songs: Vec<_> = with.split_whitespace().collect();
    let rows = || songs.iter().map(|row| row.parse().unwrap()).collect();
    let input = match what {
        "add" => Input::Enqueue(tracks(&songs)),
        "clear" => Input::ClearUpcoming,
        "dislike" => Input::SetLike(id(with), LikeStatus::Dislike),
        "first" => Input::PlayNextUpcoming(rows()),
        "more" => Input::ExtendList {
            tracks: tracks(&songs),
            mix: false,
        },
        "move" => Input::MoveUpcoming {
            from: vec![songs[0].parse().unwrap()],
            to: songs[1].parse().unwrap(),
        },
        "next" => Input::Next,
        "page" => match asked.take() {
            Some(Input::ContinuationLoaded(seed, _)) => {
                Input::ContinuationLoaded(seed, tracks(&songs))
            }
            _ => panic!("no songs were asked for"),
        },
        "play" => Input::PlayNext(track(with)),
        "previous" => Input::Previous,
        "remove" => Input::RemoveUpcoming(rows()),
        "repeat" => Input::SetRepeat(RepeatMode::All),
        "repeat-off" => Input::SetRepeat(RepeatMode::Off),
        "restart" => Input::SetPrefs(PlaybackPrefs {
            list_end: ListEnd::Restart,
            ..prefs()
        }),
        "shuffle" => Input::SetShuffle(true),
        "shuffle-off" => Input::SetShuffle(false),
        "skip" => Input::SkipTo(with.parse().unwrap()),
        "undo" => Input::UndoUpcoming,
        _ => panic!("{what}"),
    };
    for effect in p.handle(input) {
        if let Effect::FetchContinuation(seed) = effect {
            *asked = Some(Input::ContinuationLoaded(seed, Vec::new()));
        }
    }
}

/// Undo makes the queue what it would be without the last edit, and is there only as long
/// as no other one was made.
#[test]
fn undo_takes_back_the_last_edit_or_nothing() {
    // (what plays, what is done, what is to come after Undo, the song after Next)
    let list = "list 0 1 2 3 4 5";
    let short = "list 0 1";
    let radio = "radio 0 1 2";
    let taken_back = [
        (list, "remove 0", "1 2 3 4 5", "1"),
        (list, "add x, play y, clear", "y 1 2 3 4 5 x", "y"),
        (list, "first 2 3", "1 2 3 4 5", "1"),
        (list, "remove 0, remove 0", "2 3 4 5", "2"),
        (list, "remove 3, shuffle-off", "1 2 3 4 5", "1"),
        // One that changes nothing is none.
        (
            list,
            "first 0, remove 3, first 0, remove 9",
            "1 2 3 4 5",
            "1",
        ),
        // The music goes on. What has played does not come back.
        (list, "remove 0, next", "1 3 4 5", "1"),
        (list, "first 2 3, next", "1 2 4 5", "1"),
        (list, "clear, next", "1 2 3 4 5", "1"),
        (list, "remove 0, dislike 2, next", "1 4 5", "1"),
        // More songs come by themselves, each where it would be.
        (list, "remove 0, more 6 7", "1 2 3 4 5 6 7", "1"),
        (list, "add x, clear, more 6, more 7", "1 2 3 4 5 6 7 x", "1"),
        (radio, "remove 1, page 2 3", "1 2 3", "1"),
        (radio, "clear, page 2 3 1", "1 2 3", "1"),
        (short, "page 2 3, remove 1 2, next, page 2 4", "2 3 4", "2"),
        // What is learned of a song that is away.
        (list, "remove 0, dislike 1", "1 2 3 4 5", "2"),
        (list, "clear, dislike 1, dislike 2", "1 2 3 4 5", "3"),
        // Songs that were added go out again, and what was cleared before them stays away.
        (list, "play x, add y", "x 1 2 3 4 5", "x"),
        (list, "play x, more 6", "1 2 3 4 5 6", "1"),
        (list, "add x, next", "2 3 4 5", "2"),
        (list, "clear, add x", "", "0"),
        (list, "play 7, clear, play 8", "", "0"),
    ];
    let gone = [
        (list, "first 2 3, first 1", "4 3 1 2 5", "4"),
        ("list 0 1 2 3", "first 1 2, first 2", "1 2 3", "1"),
        (list, "remove 0, move 0 2", "3 4 2 5", "3"),
        (list, "remove 3, first 0", "1 2 3 5", "1"),
        (list, "remove 0, repeat", "2 3 4 5", "2"),
        (list, "remove 0, repeat-off", "2 3 4 5", "2"),
        (list, "remove 0, restart", "2 3 4 5", "2"),
        (list, "shuffle, clear, shuffle-off", "", "0"),
        (list, "remove 0, skip 1", "4 5", "4"),
        (list, "next, remove 0, previous", "1 3 4 5", "1"),
        (list, "remove 0, undo", "1 2 3 4 5", "1"),
        // On to a song that came after it.
        (
            "radio 0 1 1 2",
            "remove 0 1, page 1 4, next, next",
            "4",
            "4",
        ),
        (radio, "remove 1, page 2 3, first 1", "2 1 3", "2"),
        // Round to the first song again.
        ("list 0 1 2", "repeat, remove 0, next, next", "2", "2"),
        (short, "repeat, remove 0, next", "", "0"),
        (short, "restart, remove 0, next", "", "0"),
    ];
    let mut wrong = Vec::new();
    let cases = taken_back.map(|case| (true, case)).into_iter();
    for (offered, (plays, done, want, after)) in cases.chain(gone.map(|case| (false, case))) {
        let mut p = Player::new(PlaybackPrefs {
            list_end: ListEnd::Autoplay,
            ..prefs()
        });
        let mut songs = plays.split(' ');
        let radio = songs.next() == Some("radio");
        let mut asked = None;
        for effect in p.handle(Input::PlayTracks {
            tracks: songs.map(track).collect(),
            start: 0,
            radio,
        }) {
            if let Effect::FetchContinuation(seed) = effect {
                asked = Some(Input::ContinuationLoaded(seed, Vec::new()));
            }
        }
        for words in done.split(", ") {
            step(&mut p, words, &mut asked);
        }
        let (offers, was) = (p.queue().undoable().is_some(), p.queue().revision());
        step(&mut p, "undo", &mut asked);
        // The session is written whole by that.
        let changed = p.queue().revision() > was;
        let now = upcoming(&p).join(" ");
        step(&mut p, "next", &mut asked);
        let next = current_id(p.queue()).unwrap_or_default();
        if (offers, changed, now.as_str(), next) != (offered, offered, want, after) {
            wrong.push(format!(
                "{plays}, {done}: {offers} {changed} {now}, then {next}, \
                 not {offered} {want}, then {after}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What is held by its number is the same song after Undo, also one of a page of which a
/// song is new to only one of the queues.
#[test]
fn a_song_keeps_its_number_when_an_edit_is_undone() {
    let mut p = Player::new(prefs());
    let mut asked = None;
    for effect in p.handle(Input::PlayTracks {
        tracks: tracks(&["0", "1", "2"]),
        start: 0,
        radio: true,
    }) {
        if let Effect::FetchContinuation(seed) = effect {
            asked = Some(Input::ContinuationLoaded(seed, Vec::new()));
        }
    }
    step(&mut p, "remove 0", &mut asked);
    step(&mut p, "page 1 3 4", &mut asked);
    let numbers = |p: &Player| p.queue().entry_ids()[1..].to_vec();
    let (before, songs) = (numbers(&p), upcoming(&p));
    assert_eq!(songs, ["2", "1", "3", "4"]);
    step(&mut p, "undo", &mut asked);
    let (after, now) = (numbers(&p), upcoming(&p));
    assert_eq!(now, ["1", "2", "3", "4"]);
    for (number, song) in before.iter().zip(&songs) {
        let at = after.iter().position(|n| n == number);
        assert!(at.is_none_or(|at| now[at] == *song), "{song}");
    }
    // A removal that was on its way.
    let gone = p.queue().rows(&[before[2]]);
    p.handle(Input::RemoveUpcoming(gone));
    assert_eq!(upcoming(&p), ["1", "2", "4"]);
}

/// After a restart Shuffle is on in the order that was saved. Turned off it's an edit, which
/// ends Undo: the songs go back to their own order, or stay where a session saved by 0.11.1,
/// which has none, leaves them.
#[test]
fn shuffle_off_after_a_restart_is_an_edit() {
    for older in [false, true] {
        let mut saved = Player::new(prefs());
        saved.handle(Input::PlayTracks {
            tracks: tracks(&["0", "3", "1", "2"]),
            start: 0,
            radio: false,
        });
        saved.handle(Input::SetShuffle(true));
        let mut session = saved.session();
        if older {
            session.queued = Vec::new();
        }
        let mut p = Player::new(prefs());
        p.handle(Input::Restore(session));
        assert_eq!(upcoming(&p), upcoming(&saved));
        p.handle(Input::RemoveUpcoming(vec![0]));
        assert!(p.queue().undoable().is_some());
        let mut left = upcoming(&p);
        if !older {
            left.sort_by_key(|id| ["3", "1", "2"].iter().position(|own| own == id));
        }
        let told = p.handle(Input::SetShuffle(false));
        assert!(told.contains(&Effect::StateChanged));
        assert_eq!(upcoming(&p), left);
        p.handle(Input::UndoUpcoming);
        assert_eq!((p.queue().undoable(), upcoming(&p)), (None, left));
    }
}

proptest::proptest! {
    /// Marks from a saved session name occurrences, even with repeated songs,
    /// duplicate positions and positions that no longer exist.
    #[test]
    fn saved_marks_stay_on_the_same_songs_through_repeat_all(
        songs in proptest::collection::vec(0..4u8, 0..24),
        start in 0..24usize,
        autoplay in proptest::collection::vec(0..32usize, 0..40),
        picks in proptest::collection::vec(0..32usize, 0..40),
    ) {
        let mut q = Queue::new();
        q.replace(songs.iter().map(|n| track(&n.to_string())).collect(), start, true);
        q.restore_continuation_indices(&autoplay);
        q.restore_picks(&picks, &[]);
        let original = q.shared();
        let entries = q.entry_ids();
        let marked = |rows: &[usize]| (0..songs.len()).filter(|i| rows.contains(i)).collect::<Vec<_>>();
        let kept: Vec<_> = (0..songs.len())
            .filter(|&i| i < original.1 || !autoplay.contains(&i))
            .map(|i| entries[i])
            .collect();
        q.set_repeat(RepeatMode::All);
        q.settle();
        let shown = q.entry_ids();
        q.set_repeat(RepeatMode::Off);
        q.settle();
        prop_assert_eq!(&*shown, &kept);
        prop_assert_eq!(q.entry_ids(), entries);
        prop_assert_eq!(q.shared(), original);
        prop_assert_eq!(q.continuation_indices(), marked(&autoplay));
        prop_assert_eq!(q.picked_indices(), marked(&picks));
    }

    /// A batch has the same final order as inserting the picks individually and moving
    /// each of them just past the anchor. Entry identity matters with duplicates, and
    /// shuffle remembers the insertion order even when the play order was moved.
    #[test]
    fn play_next_batch_matches_individual_edits(
        seed in 0..64u64, pick in 0..9usize, count in 0..12usize,
    ) {
        let mut batch = Queue::new();
        let mut initial = tracks(&["past", "now", "a", "b", "a", "c"]);
        initial[4].title = "the other copy".into();
        batch.replace(initial, 1, false);
        if seed % 2 == 1 {
            batch.set_shuffle(true, seed);
        }
        batch.append_continuation(tracks(&["d", "e"]));
        let mut first = track("first");
        first.counterpart = Some(Box::new(track("video")));
        batch.play_next(first);
        let anchor = ["video", "first", "a", "b", "c", "d", "e", "past", "gone"][pick];
        let mut individual = batch.clone();
        let at = individual.upcoming().iter().position(|t| {
            t.id.0 == anchor || t.counterpart.as_ref().is_some_and(|c| c.id.0 == anchor)
        });
        let more: Vec<_> = (0..count).map(|i| track(&format!("add{i}"))).collect();
        for t in more.iter().rev() {
            individual.play_next(t.clone());
        }
        if let Some(at) = at {
            for _ in 0..count {
                individual.move_items(&[0], at + count);
            }
        }
        batch.play_next_all(more, Some(&track(anchor).id));
        prop_assert_eq!(batch.all(), individual.all());
        prop_assert_eq!(batch.continuation_indices(), individual.continuation_indices());
        batch.set_shuffle(false, 0);
        individual.set_shuffle(false, 0);
        prop_assert_eq!(batch.all(), individual.all());
    }

    /// Whatever is done to a queue, no entry is lost or doubled, each keeps its identity
    /// with its song, and what Play next put ahead comes next in that order.
    #[test]
    fn entries_and_promises_survive_any_edits(
        edits in proptest::collection::vec((0..12u8, 0..=u32::MAX, 0..8usize), 0..40),
    ) {
        let mut q = Queue::new();
        // Autoplay's songs may only be there while the queue goes on by itself.
        q.set_list_end(ListEnd::Autoplay);
        q.replace(tracks(&["a", "b", "a", "c", "d", "e"]), 1, false);
        let mut songs: HashMap<EntryId, String> = HashMap::new();
        let mut next: Vec<EntryId> = Vec::new();
        let mut put: HashSet<EntryId> = HashSet::new();
        let made = Cell::new(0);
        let fresh = |n: usize| -> Vec<Track> {
            let first = made.replace(made.get() + n);
            (first..first + n).map(|i| track(&format!("t{i}"))).collect()
        };
        for (edit, bits, n) in edits {
            let before = q.entry_ids();
            let at = q.all().1 + 1;
            let coming = &before[at..];
            let picked = rows(bits, coming.len());
            let chosen: Vec<_> = picked.iter().map(|&i| coming[i]).collect();
            let known = made.get();
            let mut gone = 0;
            match edit {
                0 => {
                    q.play_next(fresh(1).remove(0));
                    next.insert(0, q.entry_ids()[at]);
                    put.insert(next[0]);
                }
                1 => {
                    q.play_next_all(fresh(n), None);
                    next.splice(0..0, q.entry_ids()[at..at + n].iter().copied());
                    put.extend(&next[..n]);
                }
                2 => {
                    if q.play_next_upcoming(&picked) {
                        next.retain(|k| !chosen.contains(k));
                        put.extend(&chosen);
                        next.splice(0..0, chosen);
                    }
                }
                3 => q.enqueue(fresh(n)),
                4 => q.extend_list(fresh(n), None),
                5 => q.extend_list(fresh(n), Some(bits.into())),
                6 => q.append_continuation(fresh(n)),
                7 => {
                    if q.move_items(&picked, n) {
                        // Those before them, and they themselves when they are still among
                        // those that come next.
                        let now = q.entry_ids();
                        let ahead = now[at..].iter();
                        let kept = ahead.take_while(|k| next.contains(k)).count();
                        next = now[at..at + kept].to_vec();
                    }
                }
                8 => {
                    prop_assert_eq!(q.rows(&chosen), picked.clone());
                    if q.remove_items(&picked) {
                        gone = picked.len();
                        next.retain(|k| !chosen.contains(k));
                    }
                }
                9 => {
                    if bits % 3 == 0 {
                        if q.back(Duration::ZERO) == BackAction::Previous && !next.is_empty() {
                            next.insert(0, before[at - 1]);
                        }
                    } else if q.advance().is_some() && !next.is_empty() {
                        next.remove(0);
                    }
                    // It has had its turn, also when the user goes back from it.
                    q.current_id().map(|k| put.remove(&k));
                }
                10 => {
                    let row = bits as usize % (coming.len() + 1);
                    q.insert(fresh(n), row);
                    let now = q.entry_ids();
                    let new = &now[at + row..at + row + n];
                    prop_assert!(new.iter().all(|k| !before.contains(k)));
                    prop_assert_eq!(&now[at + row + n..], &coming[row..]);
                    // Among those that come next they are some of those.
                    if row < next.len() {
                        next.splice(row..row, new.iter().copied());
                        put.extend(new);
                    }
                }
                _ => q.set_shuffle(bits % 2 == 0, bits.into()),
            }
            // One the user went back from comes next with them, not after them.
            while next.pop_if(|k| !put.contains(k)).is_some() {}
            let now = q.entry_ids();
            let coming = &now[q.all().1 + 1..];
            prop_assert!(coming.starts_with(&next), "{:?} after {:?}", ids(q.all().0), edit);
            prop_assert_eq!(now.len(), before.len() + made.get() - known - gone);
            prop_assert_eq!(now.iter().collect::<HashSet<_>>().len(), now.len());
            for (id, t) in now.iter().zip(q.all().0) {
                let song = songs.entry(*id).or_insert_with(|| t.id.0.clone());
                prop_assert_eq!(&*song, &t.id.0);
            }
        }
    }
    /// The order kept for a shuffled queue is read from a file. Whatever it says, no song is
    /// lost or doubled, and one that isn't an order of the queue changes nothing.
    #[test]
    fn a_queued_order_from_a_file_never_loses_a_song(
        len in 0..6usize, start in 0..6usize,
        queued in proptest::collection::vec(0..7usize, 0..7),
    ) {
        let mut q = Queue::new();
        q.replace((0..len).map(|i| track(&i.to_string())).collect(), start, false);
        let before = q.clone();
        q.restore_shuffle(&queued, 7);
        prop_assert_eq!(q.all(), before.all());
        let mut sorted = queued.clone();
        sorted.sort();
        let whole = len > 0 && sorted == (0..len).collect::<Vec<_>>();
        prop_assert_eq!(q.is_shuffled(), whole);
        prop_assert_eq!(q.queued_indices(), if whole { queued.clone() } else { Vec::new() });
        q.set_shuffle(false, 0);
        let (at, now) = (q.all().1, ids(q.all().0));
        if whole {
            let coming = queued.iter().filter(|&&i| i > at).map(|i| i.to_string());
            prop_assert_eq!(&now[at + 1..], coming.collect::<Vec<_>>());
            prop_assert_eq!(&now[..=at], &ids(before.all().0)[..=at]);
        } else {
            prop_assert_eq!(q.all(), before.all());
        }
    }

    /// After an edit, what happens by itself and Undo, a queue is as one that never had
    /// the edit.
    #[test]
    fn undo_leaves_what_there_would_be_without_the_edit(
        shuffle in 0..3u64,
        edit in (0..6u8, 0..=u32::MAX, 0..6usize),
        events in proptest::collection::vec((0..6u8, 0..=u32::MAX, 0..5usize), 0..12),
    ) {
        let page = |bits: u32, n: usize| -> Vec<Track> {
            // Some of them the queue has or had.
            (0..n).map(|i| track(&(bits as usize % 23 + i).to_string())).collect()
        };
        let mut q = Queue::new();
        q.set_list_end(ListEnd::Autoplay);
        q.replace((0..9).map(|i| track(&i.to_string())).collect(), 1, false);
        q.append_continuation(tracks(&["9", "10", "11"]));
        q.enqueue(tracks(&["add", "5"]));
        q.play_next_all(tracks(&["next", "6"]), None);
        if shuffle > 0 {
            q.set_shuffle(true, shuffle);
        }
        let mut twin = q.clone();
        let (what, bits, to) = edit;
        let picked = rows(bits, q.upcoming().len());
        let made = q.undoably(|q| match what {
            0 => q.play_next_upcoming(&picked),
            1 => q.move_items(&picked, to),
            2 => q.remove_items(&picked),
            3 => {
                q.insert(tracks(&["put", "5", "in"]), to);
                true
            }
            4 => {
                q.enqueue(tracks(&["put", "5", "in"]));
                true
            }
            _ => {
                q.clear_upcoming();
                true
            }
        });
        prop_assert_eq!(q.undoable().is_some(), made);
        let known: HashSet<_> = twin.entry_ids().iter().copied().collect();
        for (event, bits, n) in events {
            let song = id(&(bits % 23).to_string());
            match event {
                0 => for q in [&mut q, &mut twin] {
                    q.extend_list(page(bits, n), None);
                },
                1 => for q in [&mut q, &mut twin] {
                    q.extend_list(page(bits, n), Some(bits.into()));
                },
                2 => for q in [&mut q, &mut twin] {
                    q.append_continuation(page(bits, n));
                },
                3 => for q in [&mut q, &mut twin] {
                    q.set_like(&song, LikeStatus::Dislike);
                },
                4 => for q in [&mut q, &mut twin] {
                    q.set_duration(|t| t.id == song, Duration::from_secs(n as u64));
                },
                _ => {
                    // One of Autoplay's that jumps the line would be the user's own there.
                    let next = q.entry_ids().get(q.all().1 + 1).copied();
                    let row = next.and_then(|next| twin.rows(&[next]).first().copied());
                    let jumps = |row| row > 0 && twin.autoplay_ranges().iter().any(|r| r.contains(&row));
                    if row.is_some_and(jumps) {
                        continue;
                    }
                    let old = next.is_none_or(|next| known.contains(&next));
                    let offered = q.undoable().is_some();
                    q.advance();
                    prop_assert_eq!(q.undoable().is_some(), offered && old);
                    if !old {
                        break;
                    }
                    if let Some(row) = row {
                        twin.move_items(&[row], 0);
                        twin.advance();
                    }
                }
            }
        }
        if q.undoable().is_none() {
            return Ok(());
        }
        let revision = q.revision();
        let song = |q: &Queue| -> HashMap<EntryId, String> {
            let songs = q.all().0.iter().map(|t| t.id.0.clone());
            q.entry_ids().iter().copied().zip(songs).collect()
        };
        let before = song(&q);
        prop_assert!(q.undo() && !q.undo());
        prop_assert!(q.revision() > revision);
        // Songs that came after one that was put in have other numbers.
        if !matches!(what, 3 | 4) {
            prop_assert_eq!(q.entry_ids(), twin.entry_ids());
        }
        for (id, song) in song(&q) {
            prop_assert!(before.get(&id).is_none_or(|was| *was == song), "{:?}", id);
        }
        for _ in 0..2 {
            prop_assert_eq!(q.all(), twin.all());
            prop_assert_eq!(q.autoplay_ranges(), twin.autoplay_ranges());
            prop_assert_eq!(q.picked_ranges(), twin.picked_ranges());
            let ahead = |q: &Queue| {
                let mut ahead = q.promised_indices();
                ahead.retain(|&i| i > q.all().1);
                ahead
            };
            prop_assert_eq!(ahead(&q), ahead(&twin));
            let keys = q.entry_ids();
            prop_assert_eq!(keys.iter().collect::<HashSet<_>>().len(), keys.len());
            // What comes later goes to the same places, and so does what was queued.
            for q in [&mut q, &mut twin] {
                q.extend_list(tracks(&["late", "later"]), None);
                q.enqueue(tracks(&["last"]));
                q.set_shuffle(false, 0);
            }
        }
    }
}

#[test]
fn blocking_a_loaded_station_page_asks_with_the_next_cursor() {
    use featherplay_core::filters::ListenFilters;
    let mut p = Player::new(prefs());
    p.handle(Input::PlayRadio(
        station(&["now", "a", "b", "c", "d", "e", "f"]),
        0,
    ));
    p.handle(crate::support::ok("now"));
    p.handle(Input::AudioStarted);
    let mut first = station(&["first"]);
    first.tracks[0].explicit = true;
    first.continuation = Some("page2".into());
    p.handle(Input::TuneRadio(1, first));
    let mut page = station(&["x1", "x2", "x3", "x4", "x5", "x6"]);
    for t in &mut page.tracks {
        t.explicit = true;
    }
    page.continuation = Some("page3".into());
    p.handle(Input::RadioLoaded(id("first"), page));
    let mut fx = p.handle(Input::SetFilters(ListenFilters {
        skip_explicit: true,
        ..Default::default()
    }));
    fx.extend(p.handle(Input::AudioEnded));
    assert!(fx.contains(&Effect::FetchContinuation(id("x6"))), "{fx:?}");
    let station = p.queue().tuning().unwrap();
    assert!(station.tuned());
    assert_eq!(station.continuation.as_deref(), Some("page3"));
    p.handle(Input::RadioLoaded(id("x6"), vec![track("next")].into()));
    assert_eq!(current_id(p.queue()), Some("next"));
}

#[test]
fn a_new_station_cursor_survives_a_wholly_filtered_page() {
    use featherplay_core::filters::ListenFilters;
    let mut p = Player::new(prefs());
    p.handle(Input::PlayRadio(
        station(&["now", "a", "b", "c", "d", "e", "f"]),
        0,
    ));
    p.handle(crate::support::ok("now"));
    p.handle(Input::AudioStarted);
    let mut page = station(&["a", "b", "c", "d", "e", "f"]);
    for song in &mut page.tracks {
        song.explicit = true;
    }
    page.continuation = Some("page2".into());
    p.handle(Input::TuneRadio(1, page));
    p.handle(Input::SetFilters(ListenFilters {
        skip_explicit: true,
        ..Default::default()
    }));
    p.handle(Input::AudioEnded);
    let mut page = station(&["blocked"]);
    page.tracks[0].explicit = true;
    page.continuation = Some("page3".into());
    let fx = p.handle(Input::RadioLoaded(id("f"), page));
    assert!(fx.contains(&Effect::SongsSkipped));
    assert_eq!(
        p.queue().tuning().unwrap().continuation.as_deref(),
        Some("page3")
    );

    p.handle(Input::SetFilters(ListenFilters::default()));
    let fx = p.handle(Input::Next);
    assert_eq!(current_id(p.queue()), Some("a"));
    assert!(fx.contains(&Effect::FetchContinuation(id("f"))));
}

fn station(ids: &[&str]) -> featherplay_core::radio::RadioPage {
    use featherplay_core::radio::{RadioChoice, RadioPage, Tuning};
    RadioPage {
        tracks: tracks(ids),
        tuning: Some(
            Tuning {
                choices: ["All", "Discover"]
                    .map(|name| RadioChoice {
                        label: name.into(),
                        playlist: format!("RD{name}"),
                        params: "params".into(),
                    })
                    .into(),
                selected: 0,
                original: 0,
                continuation: None,
            }
            .into(),
        ),
        continuation: None,
    }
}

#[test]
fn tuning_keeps_picks_and_undo_does_not_inherit_the_new_page() {
    let mut p = Player::new(prefs());
    p.handle(Input::PlayRadio(
        station(&["past", "now", "a", "b", "c", "d", "e", "f", "g"]),
        1,
    ));
    let now = p.queue().current_id();
    p.handle(Input::PlayNextUpcoming(vec![1]));
    p.handle(Input::Insert {
        tracks: tracks(&["mine", "mine"]),
        row: Some(2),
    });
    let before = p.session();
    let undo = p.queue().undoable();
    p.handle(Input::TuneRadio(1, station(&["now", "mine", "past", "b"])));
    assert_eq!(p.queue().undoable(), undo);
    let mut answer = station(&["new", "new", "a", "other"]);
    answer.continuation = Some("next".into());
    let out = p.handle(Input::TuneRadio(1, answer));
    assert_eq!(now, p.queue().current_id());
    assert_eq!(
        ids(p.queue().upcoming()),
        ["b", "new", "mine", "mine", "a", "other"]
    );
    assert!(
        !out.iter()
            .any(|e| matches!(e, Effect::Pause | Effect::Load { .. }))
    );
    p.handle(Input::Next);
    let mut more = station(&["extra"]);
    more.continuation = Some("later".into());
    p.handle(Input::RadioLoaded(id("other"), more));
    assert_eq!(p.queue().upcoming().last().unwrap().id, id("extra"));
    p.handle(Input::UndoUpcoming);
    assert_eq!(p.session().queue, before.queue);
    assert_eq!(p.session().tuning, before.tuning);
    assert_eq!(current_id(p.queue()), Some("b"));
}

#[test]
fn tuning_autoplay_protects_the_list_through_shuffle_repeat_and_restart() {
    let mut p = Player::new(PlaybackPrefs {
        list_end: ListEnd::Autoplay,
        ..prefs()
    });
    p.handle(Input::PlayTracks {
        tracks: tracks(&["now", "list"]),
        start: 0,
        radio: false,
    });
    p.handle(Input::RadioLoaded(
        id("list"),
        station(&["a", "b", "c", "d", "e", "f"]),
    ));
    p.handle(Input::SetShuffle(true));
    p.handle(Input::TuneRadio(
        1,
        station(&["one", "two", "three", "four", "five", "six"]),
    ));
    p.handle(Input::SetShuffle(false));
    assert_eq!(
        ids(p.queue().upcoming()),
        ["list", "one", "two", "three", "four", "five", "six"]
    );
    p.handle(Input::SetRepeat(RepeatMode::All));
    assert!(p.queue().tuning().is_none());
    assert_eq!(ids(p.queue().upcoming()), ["list"]);
    let saved = p.session();
    let out = p.handle(Input::Restore(saved));
    assert!(
        !out.iter()
            .any(|e| matches!(e, Effect::FetchContinuation(_)))
    );
    p.handle(Input::SetRepeat(RepeatMode::One));
    assert!(p.queue().tuning().unwrap().tuned());
    assert_eq!(p.queue().upcoming().len(), 7);
    p.handle(Input::SetPrefs(PlaybackPrefs {
        list_end: ListEnd::Stop,
        ..prefs()
    }));
    assert!(p.queue().tuning().is_none());
    assert_eq!(ids(p.queue().upcoming()), ["list"]);
}

#[test]
fn tuning_filters_automatic_songs_and_retries_a_stuck_cursor_only_on_request() {
    use featherplay_core::{
        filters::ListenFilters,
        model::{ArtistRef, VideoType},
        player::More,
    };
    let mut p = Player::new(prefs());
    p.handle(Input::PlayRadio(
        station(&["now", "a", "b", "c", "d", "e", "f"]),
        0,
    ));
    let blocked = ArtistRef {
        id: None,
        name: "Blocked".into(),
    };
    p.handle(Input::SetFilters(ListenFilters {
        artists: vec![blocked.clone()],
        skip_explicit: true,
    }));
    let mut page = station(&["upload", "blocked", "explicit", "dislike", "video", "song"]);
    page.tracks[0].video_type = VideoType::UserVideo;
    page.tracks[1].artists.push(blocked);
    page.tracks[2].explicit = true;
    page.tracks[3].like = LikeStatus::Dislike;
    page.tracks[4].video_type = VideoType::MusicVideo;
    page.tracks[4].counterpart = Some(Box::new(track("song")));
    page.continuation = Some("stuck".into());
    let out = p.handle(Input::TuneRadio(1, page));
    assert_eq!(ids(p.queue().upcoming()), ["song"]);
    assert!(out.contains(&Effect::FetchContinuation(id("song"))));
    let mut repeated = station(&["wrong"]);
    repeated.continuation = Some("stuck".into());
    let out = p.handle(Input::RadioLoaded(id("song"), repeated));
    assert_eq!(ids(p.queue().upcoming()), ["song"]);
    assert_eq!(p.more(), More::Failed);
    assert!(
        !out.iter()
            .any(|e| matches!(e, Effect::FetchContinuation(_)))
    );
    assert!(p.queue().tuning().unwrap().continuation.is_none());
    assert!(
        p.handle(Input::RetryContinuation)
            .contains(&Effect::FetchContinuation(id("song")))
    );
    p.handle(Input::Next);
    p.handle(Input::Next);
    p.handle(Input::Toggle);
    p.handle(Input::TuneRadio(0, station(&["back"])));
    assert_eq!(current_id(p.queue()), Some("back"));
    assert!(!p.wants_play());
}
