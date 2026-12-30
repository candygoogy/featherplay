use featherplay_lastfm::{OfflineQueue, PendingScrobble};
use proptest::prelude::*;

const DAY: i64 = 86_400;

fn pending(i: i64, timestamp: i64) -> PendingScrobble {
    PendingScrobble {
        artist: format!("Artist {i}"),
        track: format!("Track {i}"),
        album: None,
        timestamp,
        duration_s: Some(200),
        video_id: None,
        account: None,
    }
}

/// The file and the one kept beside it have the same listen, from before and after its
/// account's name was known.
#[test]
fn a_listen_in_both_files_is_kept_once() {
    let named = PendingScrobble {
        account: Some("ada".into()),
        ..pending(1, 100)
    };
    for (first, second) in [
        (named.clone(), pending(1, 100)),
        (pending(1, 100), named.clone()),
    ] {
        let mut queue = OfflineQueue::default();
        queue.push(first);
        let mut beside = OfflineQueue::default();
        beside.push(second);
        beside.push(pending(2, 100));
        queue.append(beside);
        let kept = queue.take_batch_any_age();
        assert_eq!(kept, [named.clone(), pending(2, 100)]);
    }
}

#[test]
fn offline_drops_old_and_batches_50() {
    let now = 1_800_000_000;
    let mut queue = OfflineQueue::default();
    for i in 0..120 {
        // Every 12th item is 15 days old: 10 in total.
        let age = if i % 12 == 0 { 15 * DAY } else { DAY };
        queue.push(pending(i, now - age));
    }

    // Round-trip through the file's JSON so the batches come from a loaded queue.
    let saved = serde_json::to_vec(&queue).unwrap();
    let (mut queue, skipped) = OfflineQueue::from_json(&saved).unwrap();
    assert_eq!(skipped, 0);
    assert_eq!(queue.len(), 120);

    // A damaged saved timestamp must expire without overflowing the age check.
    queue.push(pending(120, i64::MIN));
    let peeked = queue.peek_batch(now);
    queue.push(pending(121, i64::MIN));
    let first = queue.take_batch(now);
    assert_eq!(first, peeked);
    assert_eq!(first.len(), 50);

    let mut returned = first;
    loop {
        let batch = queue.take_batch(now);
        if batch.is_empty() {
            break;
        }
        assert!(batch.len() <= 50);
        returned.extend(batch);
    }
    assert_eq!(returned.len(), 110);
    assert!(returned.iter().all(|s| now - s.timestamp < 14 * DAY));
    assert!(queue.is_empty());
}

/// One entry a hand edit or another version left unreadable costs that entry, not the queue.
#[test]
fn an_entry_that_cannot_be_read_is_skipped() {
    let mut entries: Vec<_> = (0..300)
        .map(|i| serde_json::to_value(pending(i, 1_800_000_000)).unwrap())
        .collect();
    entries[7]["artist"] = 5.into();
    entries[8]["duration_s"] = (-1).into();
    entries[9]["timestamp"] = serde_json::json!(1e300);
    let saved = serde_json::to_vec(&entries).unwrap();
    let (queue, skipped) = OfflineQueue::from_json(&saved).unwrap();
    assert_eq!((queue.len(), skipped), (297, 3));
    assert!(OfflineQueue::from_json(&saved[..saved.len() / 2]).is_err());
}

#[test]
fn listenbrainz_batches_keep_old_listens_and_the_queue_is_capped() {
    let now = 1_800_000_000;
    let mut queue = OfflineQueue::default();
    queue.push(pending(0, now - 90 * DAY));
    assert_eq!(
        queue.take_batch_any_age().len(),
        1,
        "a 90-day-old listen is kept"
    );

    for i in 0..featherplay_lastfm::MAX_QUEUED as i64 + 5 {
        queue.push(pending(i, now));
    }
    assert_eq!(queue.len(), featherplay_lastfm::MAX_QUEUED);
    assert_eq!(
        queue.take_batch_any_age()[0],
        pending(5, now),
        "the oldest went"
    );
}

fn arb_scrobble() -> impl Strategy<Value = PendingScrobble> {
    (
        any::<String>(),
        any::<String>(),
        prop::option::of(any::<String>()),
        any::<i64>(),
        prop::option::of(any::<u32>()),
        prop::option::of(any::<String>()),
        prop::option::of(any::<String>()),
    )
        .prop_map(
            |(artist, track, album, timestamp, duration_s, video_id, account)| PendingScrobble {
                artist,
                track,
                album,
                timestamp,
                duration_s,
                video_id,
                account,
            },
        )
}

fn arb_bad_entry() -> impl Strategy<Value = serde_json::Value> {
    prop_oneof![
        Just(serde_json::Value::Null),
        any::<bool>().prop_map(serde_json::Value::Bool),
        any::<i64>().prop_map(|n| serde_json::json!(n)),
        any::<String>().prop_map(serde_json::Value::String),
        Just(serde_json::json!({})),
        Just(serde_json::json!({"artist": 5, "track": "x", "timestamp": 1})),
        Just(serde_json::json!({"artist": "a", "track": "b", "timestamp": 1, "duration_s": -1})),
        Just(serde_json::json!([1, 2, 3])),
    ]
}

proptest! {
    #[test]
    fn scrobble_queue_json_roundtrips_keeps_valid_entries_around_damage_and_never_panics(
        entries in prop::collection::vec(
            prop_oneof![
                arb_scrobble().prop_map(Ok),
                arb_bad_entry().prop_map(Err),
            ],
            0..25,
        ),
        raw in prop::collection::vec(any::<u8>(), 0..256),
    ) {
        let mut clean = OfflineQueue::default();
        let mut expected = Vec::new();
        let mut mixed = Vec::with_capacity(entries.len());
        let mut bad_count = 0usize;
        for entry in entries {
            match entry {
                Ok(s) => {
                    mixed.push(serde_json::to_value(&s).unwrap());
                    clean.push(s.clone());
                    expected.push(s);
                }
                Err(bad) => {
                    mixed.push(bad);
                    bad_count += 1;
                }
            }
        }

        let clean_bytes = serde_json::to_vec(&clean).unwrap();
        let (mut roundtripped, skipped) = OfflineQueue::from_json(&clean_bytes).unwrap();
        prop_assert_eq!(skipped, 0);
        prop_assert_eq!(roundtripped.take_batch_any_age(), expected.clone());
        prop_assert!(roundtripped.is_empty());

        let mixed_bytes = serde_json::to_vec(&mixed).unwrap();
        let (mut recovered, skipped) = OfflineQueue::from_json(&mixed_bytes).unwrap();
        prop_assert_eq!(skipped, bad_count);
        prop_assert_eq!(recovered.take_batch_any_age(), expected);
        prop_assert!(recovered.is_empty());

        if let Ok((queue, _)) = OfflineQueue::from_json(&raw) {
            prop_assert!(queue.len() <= featherplay_lastfm::MAX_QUEUED);
        }
    }
}
