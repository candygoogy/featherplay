//! One way to write a length and a moment, for every list, line and page.

use std::time::Duration;

use featherplay_core::tr;

/// "3:35", or "1:02:09" from an hour on.
pub(crate) fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Where a song is: the seconds that have passed.
pub(crate) fn moment(ms: u64) -> String {
    clock(ms / 1000)
}

/// How long a song is, to the nearest second.
pub(crate) fn length(time: Duration) -> String {
    clock((time.as_millis() as u64 + 500) / 1000)
}

pub(crate) fn length_ms(ms: u64) -> String {
    length(Duration::from_millis(ms))
}

/// How long some songs are together, to the nearest minute: hours and minutes.
/// It is never nothing.
pub(crate) fn whole(time: Duration) -> (u64, u64) {
    let minutes = ((time.as_secs() + 30) / 60).max(1);
    (minutes / 60, minutes % 60)
}

/// The same in short: "2 h 8 min".
pub(crate) fn minutes(time: Duration) -> String {
    match whole(time) {
        (0, m) => tr!("{} min", m).to_string(),
        (h, m) => tr!("{} h {} min", h, m).to_string(),
    }
}

pub(crate) fn episode_minutes(minutes: u64, compact: bool) -> String {
    let (h, m) = (minutes / 60, minutes % 60);
    match (compact, h, m) {
        (true, 0, _) => tr!("{} min", m),
        (true, _, 0) => tr!("{} h", h),
        (true, _, _) => tr!("{} h {} min", h, m),
        (false, 0, _) => tr!("{} min left", m),
        (false, _, 0) => tr!("{} h left", h),
        (false, _, _) => tr!("{} h {} min left", h, m),
    }
}

#[test]
fn podcast_progress_uses_hours_and_remaining_minutes() {
    assert_eq!(episode_minutes(59, false), "59 min left");
    assert_eq!(episode_minutes(60, false), "1 h left");
    assert_eq!(episode_minutes(212, false), "3 h 32 min left");
    assert_eq!(episode_minutes(212, true), "3 h 32 min");
}

#[test]
fn a_length_is_rounded_and_a_moment_is_not() {
    assert_eq!(length(Duration::from_millis(214_600)), "3:35");
    assert_eq!(moment(214_600), "3:34");
    assert_eq!(moment(3_599_999), "59:59");
    assert_eq!(length(Duration::from_millis(3_599_999)), "1:00:00");
    assert_eq!(whole(Duration::from_secs(2 * 3600 + 7 * 60 + 30)), (2, 8));
    assert_eq!(whole(Duration::from_secs(5)), (0, 1));
}
