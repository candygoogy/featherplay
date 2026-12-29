//! LRCLIB's JSON, from recorded responses: one `/api/get` record and the `/api/search`
//! answer for "Don't Stop The Music" by Rihanna (2026-10-30). Their lyrics were replaced
//! with placeholder lines before they were stored; the shape and metadata are LRCLIB's.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use featherplay_lyrics::Lyrics;
use featherplay_lyrics::lrclib::{
    Lookup, LrcLib, Query, Record, Via, best_match, parse_record, parse_search, same_artist,
    same_timing, same_title,
};

const GET: &str = include_str!("../fixtures/lrclib_get.json");
const SEARCH_DONT_STOP: &str = include_str!("../fixtures/lrclib_search_dont_stop.json");
/// "Aurora Vip" by Kirara Magic (2026-12-16), its words replaced with placeholder lines (the
/// same words, the same placeholder in every record): `/api/get`'s record, LRCLIB's answer
/// to `/api/search` for "Aurora" by the artist (the original's records and the VIP's, all
/// timed for the original), and the VIP's own timing (NetEase's) for its lines.
const GET_AURORA_VIP: &str = include_str!("../fixtures/lrclib_get_aurora_vip.json");
const SEARCH_AURORA: &str = include_str!("../fixtures/lrclib_search_aurora.json");
const AURORA_VIP_OWN_TIMING: &str = include_str!("../fixtures/aurora_vip_own_timing.lrc");

fn query(title: &str, artist: &str, seconds: Option<u64>) -> Query {
    Query {
        title: title.into(),
        artist: artist.into(),
        album: None,
        duration: seconds.map(Duration::from_secs),
    }
}

/// The track as YouTube Music gives it: its album isn't any of the search results' albums
/// that are 267 s long, and the stream is 267.4 s.
fn dont_stop() -> Query {
    Query {
        title: "Don't Stop The Music".into(),
        artist: "Rihanna".into(),
        album: Some("Good Girl Gone Bad: Reloaded".into()),
        duration: Some(Duration::from_millis(267_400)),
    }
}

#[test]
fn lrclib_records_should_give_synced_lines_and_search_should_pick_the_closest_length() {
    let record = parse_record(GET).expect("the recorded record parses");
    let Some(Lyrics::Synced(lines)) = record.lyrics() else {
        panic!("synced lyrics expected, got {:?}", record.lyrics());
    };
    assert_eq!(lines.len(), 24);
    assert_eq!(lines[0].start, Duration::from_millis(12_400));
    assert_eq!(lines[0].text, "Morning light on the harbour wall");
    assert_eq!(lines[4].text, "");

    // `/api/search` answers with an array of the same records. One a minute too long, one
    // without synced lyrics at the right length, and the recorded one: the synced record
    // of the right length wins, and nothing matches a length far from all of them.
    let mut long: serde_json::Value = serde_json::from_str(GET).expect("json");
    long["duration"] = 427.0.into();
    let mut plain = long.clone();
    plain["duration"] = 368.0.into();
    plain["syncedLyrics"] = serde_json::Value::Null;
    // Some records carry `null` where a flag is expected.
    plain["instrumental"] = serde_json::Value::Null;
    let search = format!("[{long}, {plain}, {GET}]");
    let found = parse_search(&search).expect("the search parses");
    assert_eq!(found.len(), 3);
    let get_lucky = |s| query("Get Lucky", "Daft Punk", Some(s));
    let best = best_match(found.clone(), &get_lucky(369)).expect("a match");
    assert!(matches!(best.lyrics(), Some(Lyrics::Synced(_))));
    assert_eq!(best.duration, Some(367.0));
    assert!(best_match(found, &get_lucky(200)).is_none());
}

#[test]
fn search_should_find_synced_lyrics_for_dont_stop_the_music_whatever_the_album() {
    let found = parse_search(SEARCH_DONT_STOP).expect("the recorded search parses");
    assert_eq!(found.len(), 20);
    let best = best_match(found, &dont_stop()).expect("a match");
    assert!(matches!(best.lyrics(), Some(Lyrics::Synced(_))));
    let off = (best.duration.expect("a length") - 267.4).abs();
    assert!(off <= 3.0, "{off} s from the track's length");
}

#[test]
fn search_should_never_pick_another_song_of_the_same_length() {
    // LRCLIB's search is loose: put another artist's song, synced and exactly as long as
    // the track, in front of the recorded results.
    let mut other: serde_json::Value = serde_json::from_str(GET).expect("json");
    other["trackName"] = "Don't Stop Me Now".into();
    other["artistName"] = "Queen".into();
    other["duration"] = 267.4.into();
    let mut stranger = other.clone();
    stranger["trackName"] = "Don't Stop The Music".into();
    stranger["artistName"] = "Jamie Cullum".into();
    let recorded = SEARCH_DONT_STOP.trim().trim_start_matches('[');
    let search = format!("[{other}, {stranger}, {recorded}");
    let found = parse_search(&search).expect("the search parses");
    let best = best_match(found, &dont_stop()).expect("a match");
    let artist = best.artist_name.unwrap_or_default().to_lowercase();
    assert!(artist.contains("rihanna"), "picked {artist}");
}

#[test]
fn titles_should_match_across_case_punctuation_apostrophes_and_feat_parts() {
    assert!(same_title("Don't Stop The Music", "Dont Stop the Music"));
    assert!(same_title(
        "Don't Stop The Music",
        "don\u{2019}t stop the music"
    ));
    assert!(same_title("Señorita", "SEÑORITA!"));
    for title in [
        "Stay (feat. Justin Bieber)",
        "Stay [ft. Justin Bieber]",
        "Stay feat. Justin Bieber",
        "Stay (ft Justin Bieber)",
        "Stay [ft Justin Bieber]",
        "Stay ft. Justin Bieber",
    ] {
        assert!(same_title(title, "Stay"), "{title}");
    }
    // Outside a guest credit, "ft" can be part of the title.
    assert!(!same_title("Left Alone", "Le"));
    assert!(!same_title("Ft Worth", "Worth"));
    assert!(!same_title("Six Ft Under", "Six"));
    assert!(!same_title(
        "Six Feet Under (2000 Ft Mix)",
        "Six Feet Under"
    ));
    assert!(!same_title("Don't Stop The Music", "Don't Stop Me Now"));
    assert!(!same_title("Stay", "Stay With Me"));
}

#[test]
fn artists_should_match_duplicated_and_joined_names() {
    for artist in [
        "Rihanna/Rihanna",
        "rihanna rihanna",
        "Rihanna feat. Jay-Z",
        "Rihanna ft. Jay-Z",
        "Rihanna, Jay-Z",
        "Rihanna & Jay-Z",
    ] {
        assert!(same_artist("Rihanna", artist), "{artist}");
    }
    assert!(same_artist("Beyoncé", "BEYONCE"));
    assert!(same_artist("Simon & Garfunkel", "Simon & Garfunkel"));
    assert!(!same_artist("Rihanna", "Jamie Cullum"));
}

fn stand_in(get_status: u16, search_body: &str, requests: usize) -> String {
    serve(
        (get_status, "{}".into()),
        (200, search_body.into()),
        requests,
    )
    .0
}

#[tokio::test]
async fn a_failed_exact_lookup_should_still_search() {
    let base = stand_in(503, SEARCH_DONT_STOP, 2);
    let lrclib = LrcLib::with_base(&base).expect("client");
    let found = lrclib.find(&dont_stop()).await.expect("the search answers");
    let Lookup::Found { lyrics, via, .. } = found else {
        panic!("lyrics expected, got {found:?}");
    };
    assert!(matches!(lyrics, Lyrics::Synced(_)));
    assert_eq!(via, Via::Search { results: 20 });

    // A playable alternative already arrived. A refusal ends the check.
    let (base, count) = serve((503, String::new()), (200, SEARCH_DONT_STOP.into()), 2);
    let client = LrcLib::with_base(&base).unwrap();
    assert!(
        client
            .find_with_retry(&dont_stop(), || false)
            .await
            .is_err()
    );
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_search_without_a_match_should_be_a_miss() {
    let base = stand_in(404, "[]", 2);
    let lrclib = LrcLib::with_base(&base).expect("client");
    let found = lrclib.find(&dont_stop()).await.expect("both answer");
    assert_eq!(found, Lookup::Missed { results: 0 });
}

#[tokio::test]
async fn a_failed_exact_lookup_and_an_empty_search_should_be_an_error() {
    // The exact record may exist: the miss isn't certain, so the caller asks again later.
    let base = stand_in(503, "[]", 2);
    let lrclib = LrcLib::with_base(&base).expect("client");
    assert!(lrclib.find(&dont_stop()).await.is_err());
}

#[tokio::test]
async fn a_text_search_should_list_every_record_with_words_and_its_first_line() {
    let base = stand_in(404, SEARCH_DONT_STOP, 1);
    let lrclib = LrcLib::with_base(&base).expect("client");
    let records = lrclib
        .search_text("Don't Stop The Music Rihanna")
        .await
        .expect("the search answers");
    assert_eq!(records.len(), 20);
    assert!(
        records
            .iter()
            .all(|r| r.id.is_some() && r.lyrics().is_some())
    );
    assert_eq!(records[0].album_name.as_deref(), Some("Greatest Hits"));
    assert_eq!(
        records[0].first_line().as_deref(),
        Some("Placeholder line 1")
    );
}

/// An answer that doesn't say its length is refused once it runs past the cap, without
/// waiting for the rest of it.
#[tokio::test]
async fn an_answer_of_no_stated_length_past_the_cap_should_be_refused() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let base = format!("http://{}/api/", listener.local_addr().expect("address"));
    std::thread::spawn(move || {
        let Some(Ok(mut stream)) = listener.incoming().next() else {
            return;
        };
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
            line.clear();
        }
        // No length: the body runs until the connection closes, and it stays open after
        // 2 MB, past the 1 MB cap.
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n[");
        let block = vec![b' '; 64 * 1024];
        for _ in 0..32 {
            if stream.write_all(&block).is_err() {
                return;
            }
        }
        std::thread::sleep(Duration::from_secs(30));
    });
    let lrclib = LrcLib::with_base(&base).expect("client");
    let e = lrclib.search_text("anything").await.expect_err("too large");
    assert!(e.to_string().contains("too large"), "{e}");
}

fn counting_stand_in(get: (u16, String), search: (u16, String)) -> (String, Arc<AtomicUsize>) {
    // Count even unexpected requests for as long as the test runs.
    serve(get, search, usize::MAX)
}

/// Reply to each local get or search with the given status and body.
fn serve(get: (u16, String), search: (u16, String), requests: usize) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let base = format!("http://{}/api/", listener.local_addr().expect("address"));
    let count = Arc::new(AtomicUsize::new(0));
    let served = count.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(requests) {
            let Ok(mut stream) = stream else { continue };
            let mut line = String::new();
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            reader.read_line(&mut line).expect("request line");
            let mut header = String::new();
            while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                header.clear();
            }
            served.fetch_add(1, Ordering::SeqCst);
            let (status, body) = if line.starts_with("GET /api/get") {
                &get
            } else {
                &search
            };
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (base, count)
}

/// An exact record can have the right length but unusable stamps. Search
/// may return the same bad record ahead of a good one.
#[tokio::test]
async fn impossible_times_do_not_win_the_exact_lookup_or_the_search() {
    let q = Query {
        album: Some("Album".into()),
        ..query("Song", "Artist", Some(200))
    };
    let record = |id: u64, text: &str| {
        serde_json::json!({
            "id": id, "trackName": "Song", "artistName": "Artist",
            "duration": 200, "syncedLyrics": text,
        })
    };
    let crowded: String = (0..35)
        .map(|i| {
            let ms = 1560 + i * 5700 / 34;
            format!("[01:{:02}.{:03}]Paper lantern {i}\n", ms / 1000, ms % 1000)
        })
        .collect();
    let good = record(2, "[00:27]Paper lantern\n[03:10]Paper bird");
    let mut other_cut = record(1, "[00:02]Paper bird");
    other_cut["duration"] = 220.into();
    let mut unknown = record(1, "[00:02]Paper bird");
    unknown["duration"] = 0.into();
    for bad in [
        other_cut,
        unknown,
        record(1, &crowded),
        record(
            1,
            "[03:30]Paper lantern\n[03:32]Paper bird\n[03:34]Paper moon",
        ),
        record(1, "[00:02]\n[00:03]   "),
    ] {
        let search = serde_json::json!([bad, good]);
        let (base, _) = serve((200, bad.to_string()), (200, search.to_string()), 2);
        let got = LrcLib::with_base(&base).unwrap().find(&q).await.unwrap();
        assert!(matches!(
            got,
            Lookup::Found {
                via: Via::Search { .. },
                id: Some(2),
                lyrics: Lyrics::Synced(_),
                ..
            }
        ));
    }
    let (base, _) = serve(
        (200, record(1, &crowded).to_string()),
        (200, "[]".into()),
        2,
    );
    let got = LrcLib::with_base(&base).unwrap().find(&q).await.unwrap();
    assert!(matches!(got, Lookup::Found {
        lyrics: Lyrics::Plain(text), copied_timing: None, ..
    } if text.lines().count() == 35));
}

#[tokio::test]
async fn a_wrong_exact_record_must_still_search_by_title_and_artist() {
    let q = Query {
        album: Some("Album".into()),
        ..query("Blue sky", "Mira", Some(200))
    };
    let record = |title, artist| {
        serde_json::json!({
            "trackName": title, "artistName": artist,
            "duration": 200, "syncedLyrics": "[00:05]Paper moon"
        })
    };
    let matching = record("Blue Sky (feat. River)", "Mira, River");
    for (title, artist) in [("Red sky", "Mira"), ("Blue sky", "River")] {
        let search = serde_json::json!([matching]);
        let (base, _) = serve(
            (200, record(title, artist).to_string()),
            (200, search.to_string()),
            2,
        );
        let got = LrcLib::with_base(&base).unwrap().find(&q).await.unwrap();
        assert!(matches!(
            got,
            Lookup::Found {
                via: Via::Search { .. },
                ..
            }
        ));
    }
    let (base, _) = serve((200, matching.to_string()), (404, String::new()), 1);
    let got = LrcLib::with_base(&base).unwrap().find(&q).await.unwrap();
    assert!(matches!(
        got,
        Lookup::Found {
            via: Via::Exact,
            ..
        }
    ));
}

/// A record asked for by its id, as a pick from before word timing is.
#[tokio::test]
async fn a_record_should_come_by_its_id_and_one_that_is_gone_as_none() {
    let (base, served) = counting_stand_in((200, GET.into()), (500, String::new()));
    let client = LrcLib::with_base(&base).expect("client");
    let record = client.record(3396226).await.expect("an answer");
    assert_eq!(record, Some(parse_record(GET).expect("the record")));
    assert_eq!(served.load(Ordering::SeqCst), 1);

    let (base, _) = counting_stand_in((404, "{}".into()), (500, String::new()));
    let client = LrcLib::with_base(&base).expect("client");
    assert_eq!(client.record(1).await.expect("an answer"), None);

    let (base, _) = counting_stand_in((503, "{}".into()), (500, String::new()));
    let client = LrcLib::with_base(&base).expect("client");
    assert!(client.record(1).await.is_err());
}

/// The track: "Aurora Vip", Kirara Magic, "Floating Star", 225 s.
fn aurora_vip() -> Query {
    Query {
        title: "Aurora Vip".into(),
        artist: "Kirara Magic".into(),
        album: Some("Floating Star".into()),
        duration: Some(Duration::from_millis(225_500)),
    }
}

/// The base search with one more record for the VIP, timed for it (NetEase's timing).
fn search_with_own_vip_record() -> String {
    let mut records: Vec<serde_json::Value> =
        serde_json::from_str(SEARCH_AURORA).expect("the recorded search");
    records.push(serde_json::json!({
        "id": 1,
        "trackName": "Aurora VIP",
        "artistName": "Kirara Magic",
        "albumName": "Floating Star",
        "duration": 225.0,
        "instrumental": false,
        "syncedLyrics": AURORA_VIP_OWN_TIMING,
    }));
    serde_json::Value::from(records).to_string()
}

fn lines(record: &Record) -> Vec<featherplay_lyrics::Line> {
    match record.lyrics() {
        Some(Lyrics::Synced(lines)) => lines,
        other => panic!("synced lines expected, got {other:?}"),
    }
}

#[test]
fn the_vips_records_should_be_timed_as_the_original_and_its_own_timing_not() {
    let records = parse_search(SEARCH_AURORA).expect("the recorded search");
    let by_id = |id| {
        let r = records
            .iter()
            .find(|r| r.id == Some(id))
            .expect("the record");
        lines(r)
    };
    let vip = lines(&parse_record(GET_AURORA_VIP).expect("the record"));
    // The original's records, the one with its own timing (0.06-0.55 s off) among them.
    for original in [10126911, 3742263, 6746406, 31049448] {
        assert!(same_timing(&by_id(original), &vip), "{original}");
    }
    let own = featherplay_lyrics::lrc::parse(AURORA_VIP_OWN_TIMING).expect("lines");
    assert!(!same_timing(&by_id(10126911), &own));
    assert!(!same_timing(&own, &vip));
}

#[tokio::test]
async fn a_versions_record_timed_for_the_original_should_show_its_words_untimed() {
    let (base, served) =
        counting_stand_in((200, GET_AURORA_VIP.into()), (200, SEARCH_AURORA.into()));
    let lrclib = LrcLib::with_base(&base).expect("client");
    let found = lrclib.find(&aurora_vip()).await.expect("an answer");
    let Lookup::Found {
        lyrics: Lyrics::Plain(text),
        companion: None,
        via: Via::Exact,
        id: Some(9268605),
        copied_timing: Some(copied),
        lyricsfile: None,
    } = &found
    else {
        panic!("the record's words untimed expected, got {found:?}");
    };
    assert!(text.starts_with("Placeholder line 1\n"), "{text}");
    assert_eq!(copied.len(), 27);
    assert!(
        found
            .to_string()
            .ends_with("its timing the original recording's")
    );
    // `/api/get`, then one search for the original.
    assert_eq!(served.load(Ordering::SeqCst), 2);

    // A copy without a plain field falls back to the same timed lines, gaps included.
    let mut record: serde_json::Value = serde_json::from_str(GET_AURORA_VIP).expect("record");
    record["plainLyrics"] = serde_json::Value::Null;
    let (base, served) = counting_stand_in((200, record.to_string()), (200, SEARCH_AURORA.into()));
    let client = LrcLib::with_base(&base).expect("client");
    let fallback = client.find(&aurora_vip()).await.expect("an answer");
    // Only the plain field has an extra break after line 20.
    assert!(text.contains("line 20\n\nPlaceholder line 21"));
    let expected = text.replace("line 20\n\n", "line 20\n");
    assert_eq!(
        fallback,
        Lookup::Found {
            lyrics: Lyrics::Plain(expected),
            companion: None,
            via: Via::Exact,
            id: Some(9268605),
            lyricsfile: None,
            copied_timing: Some(copied.clone()),
        }
    );
    assert_eq!(served.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_versions_record_with_its_own_timing_should_take_the_copys_place() {
    let (base, served) = counting_stand_in(
        (200, GET_AURORA_VIP.into()),
        (200, search_with_own_vip_record()),
    );
    let lrclib = LrcLib::with_base(&base).expect("client");
    let found = lrclib.find(&aurora_vip()).await.expect("an answer");
    let Lookup::Found {
        lyrics: Lyrics::Synced(lines),
        id: Some(1),
        copied_timing: None,
        ..
    } = &found
    else {
        panic!("the VIP's own record expected, got {found:?}");
    };
    assert_eq!(lines[0].start, Duration::from_millis(14_429));
    assert_eq!(served.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_versions_record_should_stay_timed_without_evidence_against_it() {
    // Its own timing (no record of the original timed alike), or the search for the
    // original failing: the record stays synced.
    let mut own: serde_json::Value = serde_json::from_str(GET_AURORA_VIP).expect("json");
    own["syncedLyrics"] = AURORA_VIP_OWN_TIMING.into();
    for (get, search) in [
        (own.to_string(), (200, SEARCH_AURORA.to_string())),
        (GET_AURORA_VIP.to_string(), (503, "{}".to_string())),
    ] {
        let (base, served) = counting_stand_in((200, get), search);
        let lrclib = LrcLib::with_base(&base).expect("client");
        let found = lrclib.find(&aurora_vip()).await.expect("an answer");
        assert!(
            matches!(
                found,
                Lookup::Found {
                    lyrics: Lyrics::Synced(_),
                    id: Some(9268605),
                    copied_timing: None,
                    ..
                }
            ),
            "{found:?}"
        );
        assert_eq!(served.load(Ordering::SeqCst), 2);
    }
}

#[tokio::test]
async fn a_remaster_or_a_song_naming_no_version_should_stay_timed_in_one_request() {
    // A remaster carries the original's timing rightly; a normal song isn't checked.
    let mut remaster: serde_json::Value = serde_json::from_str(GET_AURORA_VIP).expect("json");
    remaster["trackName"] = "Aurora - Remastered 2011".into();
    let remastered = Query {
        title: "Aurora - Remastered 2011".into(),
        ..aurora_vip()
    };
    let get_lucky = Query {
        title: "Get Lucky".into(),
        artist: "Daft Punk".into(),
        album: Some("Random Access Memories".into()),
        duration: Some(Duration::from_secs(367)),
    };
    for (record, q) in [
        (remaster.to_string(), remastered),
        (GET.to_string(), get_lucky),
    ] {
        let (base, served) = counting_stand_in((200, record), (200, SEARCH_AURORA.into()));
        let lrclib = LrcLib::with_base(&base).expect("client");
        let found = lrclib.find(&q).await.expect("an answer");
        assert!(
            matches!(
                found,
                Lookup::Found {
                    lyrics: Lyrics::Synced(_),
                    via: Via::Exact,
                    copied_timing: None,
                    ..
                }
            ),
            "{}: {found:?}",
            q.title
        );
        assert_eq!(served.load(Ordering::SeqCst), 1, "{}", q.title);
    }
}

/// A slowed song at 1.2530 of the original's length (2026-12-26): YouTube Music's lines for it,
/// which start exactly when the original's do, and LRCLIB's records of the original, one of a
/// wrong length. Every word is swapped for a made-up one; the times are real.
const SLOWED_COPY: &str = include_str!("../fixtures/blackhole_slowed_copied_timing.lrc");
const SEARCH_SLOWED: &str = include_str!("../fixtures/lrclib_search_blackhole.json");

#[tokio::test]
async fn a_slowed_songs_lines_should_only_be_copied_when_they_run_on_the_originals_clock() {
    let copy = featherplay_lyrics::lrc::parse(SLOWED_COPY).expect("lines");
    let at_speed = |speed: f64| -> Vec<_> {
        (copy.iter().cloned())
            .map(|mut line| {
                line.start = line.start.mul_f64(speed);
                line
            })
            .collect()
    };
    // The speed measured from the audio of both, and one barely off the original's.
    let (own, near) = (at_speed(1.2530), at_speed(1.03));
    let lrc: String = (own.iter())
        .map(|l| {
            let ms = l.start.as_millis();
            let (min, s, ms) = (ms / 60_000, ms / 1000 % 60, ms % 1000);
            format!("[{min:02}:{s:02}.{ms:03}] {}\n", l.text)
        })
        .collect();
    // LRCLIB's records of the original, `original` of them, with one timed for the version.
    let with = |original: usize, title: &str, artist: &str, seconds: f64| {
        let mut records: Vec<serde_json::Value> =
            serde_json::from_str(SEARCH_SLOWED).expect("records");
        records.truncate(original);
        records.push(serde_json::json!({
            "id": 1, "trackName": title, "artistName": artist, "duration": seconds,
            "syncedLyrics": lrc,
        }));
        serde_json::Value::from(records).to_string()
    };
    let (song, slowed) = (
        "I'M A BLACKHOLE (STAR)",
        "I'M A BLACKHOLE (STAR) (Slowed & Reverbed)",
    );
    let label = ["A label".to_string(), "Odetari".to_string()];
    let artist = &label[1..];
    let known = SEARCH_SLOWED.to_string();
    // The title, its artists and length, the lines, LRCLIB's answer; the verdict and what it
    // cost.
    let cases = [
        (slowed, artist, 249, &copy, known.clone(), true, 1),
        // The label that put the version out comes first: the original is under the next name.
        (slowed, &label[..], 249, &copy, known.clone(), true, 2),
        (slowed, artist, 249, &own, known.clone(), false, 1),
        (slowed, artist, 205, &near, known.clone(), false, 1),
        // A record of the version's length under the original's title is the version's, and
        // says nothing against its lines.
        (
            slowed,
            artist,
            249,
            &own,
            with(9, song, "Odetari", 248.8),
            false,
            1,
        ),
        // One stray record against one of the original's: once, though it is both artists'.
        (
            slowed,
            &label,
            249,
            &own,
            with(1, song, "A label, Odetari", 225.0),
            false,
            2,
        ),
        // No other speed in the title: not asked about.
        (song, artist, 249, &copy, known.clone(), false, 0),
        (
            "I'M A BLACKHOLE (STAR) (Live)",
            artist,
            249,
            &copy,
            known,
            false,
            0,
        ),
    ];
    for (i, (title, artists, seconds, lines, answer, want, requests)) in
        cases.into_iter().enumerate()
    {
        let (base, served) = counting_stand_in((404, "{}".into()), (200, answer));
        let client = LrcLib::with_base(&base).expect("client");
        let length = Some(Duration::from_secs(seconds));
        let never = std::future::pending();
        let got = LrcLib::copied_times(Some(&client), title, artists, length, lines, never).await;
        assert_eq!(got, want, "case {i}");
        assert_eq!(served.load(Ordering::SeqCst), requests, "case {i}");
    }
}

#[tokio::test]
async fn a_romanized_exact_record_for_a_non_latin_title_checks_search_for_native_script() {
    let q = Query {
        album: Some("Album".into()),
        ..query("青い小包", "Artist", Some(200))
    };
    let romanized = serde_json::json!({
        "id": 1, "trackName": "青い小包", "artistName": "Artist",
        "duration": 200, "syncedLyrics": "[00:02.00]Aoi kozutsumi",
    });
    let native = serde_json::json!({
        "id": 2, "trackName": "青い小包", "artistName": "Artist",
        "duration": 201, "syncedLyrics": "[00:02.00]青い小包",
    });
    // Search has a native-script synced record: it wins over the romanized exact match.
    let search = serde_json::json!([romanized, native]);
    let (base, served) = serve((200, romanized.to_string()), (200, search.to_string()), 2);
    let got = LrcLib::with_base(&base).unwrap().find(&q).await.unwrap();
    assert!(matches!(
        got,
        Lookup::Found {
            via: Via::Search { .. },
            id: Some(2),
            lyrics: Lyrics::Synced(_),
            ..
        }
    ));
    assert_eq!(served.load(Ordering::SeqCst), 2);

    // Search only has another romanized record: keep the exact match.
    let other_rom = serde_json::json!({
        "id": 3, "trackName": "青い小包", "artistName": "Artist",
        "duration": 201, "syncedLyrics": "[00:02.00]Aoi kozutsumi",
    });
    let (base, served) = serve(
        (200, romanized.to_string()),
        (200, serde_json::json!([other_rom]).to_string()),
        2,
    );
    let got = LrcLib::with_base(&base).unwrap().find(&q).await.unwrap();
    assert!(matches!(
        got,
        Lookup::Found {
            via: Via::Exact,
            id: Some(1),
            lyrics: Lyrics::Synced(_),
            ..
        }
    ));
    assert_eq!(served.load(Ordering::SeqCst), 2);

    // Latin title & artist with an all-Latin exact match makes only the one exact request.
    let q_en = Query {
        album: Some("Album".into()),
        ..query("Blue sky", "Artist", Some(200))
    };
    let english = serde_json::json!({
        "id": 10, "trackName": "Blue sky", "artistName": "Artist",
        "duration": 200, "syncedLyrics": "[00:02.00]Blue sky",
    });
    let (base, served) = serve((200, english.to_string()), (500, String::new()), 1);
    let got = LrcLib::with_base(&base).unwrap().find(&q_en).await.unwrap();
    assert!(matches!(
        got,
        Lookup::Found {
            via: Via::Exact,
            id: Some(10),
            ..
        }
    ));
    assert_eq!(served.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn unknown_length_or_plain_search_respects_exact_length_and_script() {
    let q = Query {
        album: Some("Album".into()),
        ..query("青い小包", "Artist", Some(200))
    };
    let exact_rom_synced = serde_json::json!({
        "id": 1, "trackName": "青い小包", "artistName": "Artist",
        "duration": 200, "syncedLyrics": "[00:02.00]Aoi kozutsumi",
    });
    let unknown_nat_synced = serde_json::json!({
        "id": 2, "trackName": "青い小包", "artistName": "Artist",
        "duration": null, "syncedLyrics": "[00:20.00]青い小包",
    });
    // Unknown-duration native search result must not beat a known-duration exact synced match.
    let (base, served) = serve(
        (200, exact_rom_synced.to_string()),
        (200, serde_json::json!([unknown_nat_synced]).to_string()),
        2,
    );
    let got = LrcLib::with_base(&base).unwrap().find(&q).await.unwrap();
    assert!(
        matches!(
            got,
            Lookup::Found {
                via: Via::Exact,
                id: Some(1),
                lyrics: Lyrics::Synced(_),
                ..
            }
        ),
        "{got:?}"
    );
    assert_eq!(served.load(Ordering::SeqCst), 2);

    // Native plain search result of known duration replaces a romanized plain exact match.
    let exact_rom_plain = serde_json::json!({
        "id": 3, "trackName": "青い小包", "artistName": "Artist",
        "duration": 200, "plainLyrics": "Aoi kozutsumi",
    });
    let search_nat_plain = serde_json::json!({
        "id": 4, "trackName": "青い小包", "artistName": "Artist",
        "duration": 201, "plainLyrics": "青い小包",
    });
    let (base, served) = serve(
        (200, exact_rom_plain.to_string()),
        (200, serde_json::json!([search_nat_plain]).to_string()),
        2,
    );
    let got = LrcLib::with_base(&base).unwrap().find(&q).await.unwrap();
    assert!(
        matches!(
            got,
            Lookup::Found {
                via: Via::Search { .. },
                id: Some(4),
                lyrics: Lyrics::Plain(_),
                ..
            }
        ),
        "{got:?}"
    );
    assert_eq!(served.load(Ordering::SeqCst), 2);

    // Unknown-duration native plain search result must not replace a known-duration exact plain match.
    let unknown_nat_plain = serde_json::json!({
        "id": 5, "trackName": "青い小包", "artistName": "Artist",
        "duration": null, "plainLyrics": "青い小包",
    });
    let (base, served) = serve(
        (200, exact_rom_plain.to_string()),
        (200, serde_json::json!([unknown_nat_plain]).to_string()),
        2,
    );
    let got = LrcLib::with_base(&base).unwrap().find(&q).await.unwrap();
    assert!(
        matches!(
            got,
            Lookup::Found {
                via: Via::Exact,
                id: Some(3),
                lyrics: Lyrics::Plain(_),
                ..
            }
        ),
        "{got:?}"
    );
    assert_eq!(served.load(Ordering::SeqCst), 2);

    // A single stray native letter in /api/get must still search for a real native sheet.
    let stray_exact = serde_json::json!({
        "id": 6, "trackName": "青い小包", "artistName": "Artist",
        "duration": 200, "syncedLyrics": "[00:02.00]Aoi kozutsumi (青)",
    });
    let native_synced = serde_json::json!({
        "id": 7, "trackName": "青い小包", "artistName": "Artist",
        "duration": 201, "syncedLyrics": "[00:02.00]青い小包",
    });
    let (base, served) = serve(
        (200, stray_exact.to_string()),
        (200, serde_json::json!([native_synced]).to_string()),
        2,
    );
    let got = LrcLib::with_base(&base).unwrap().find(&q).await.unwrap();
    assert!(
        matches!(
            got,
            Lookup::Found {
                via: Via::Search { .. },
                id: Some(7),
                lyrics: Lyrics::Synced(_),
                ..
            }
        ),
        "{got:?}"
    );
    assert_eq!(served.load(Ordering::SeqCst), 2);

    // A mostly-English song with two native lines still settles in one exact request.
    let mixed_exact = serde_json::json!({
        "id": 8, "trackName": "青い小包", "artistName": "Artist",
        "duration": 200,
        "syncedLyrics": "[00:01.00]Placeholder morning\n[00:05.00]달빛 소포\n[00:09.00]Every light\n[00:13.00]파란 바다",
    });
    let (base, served) = serve((200, mixed_exact.to_string()), (500, String::new()), 1);
    let got = LrcLib::with_base(&base).unwrap().find(&q).await.unwrap();
    assert!(
        matches!(
            got,
            Lookup::Found {
                via: Via::Exact,
                id: Some(8),
                ..
            }
        ),
        "{got:?}"
    );
    assert_eq!(served.load(Ordering::SeqCst), 1);
}
