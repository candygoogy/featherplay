//! Unison against a local stand-in with invented lyrics.

use std::sync::mpsc;
use std::time::Duration;

use featherplay_lyrics::unison::{Lookup, SongQuery, Unison};

/// A server at the returned base that answers each request with `answer(request line)` (a
/// status and a body) and sends each request line down the channel.
fn stand_in(answer: fn(&str) -> (u16, String)) -> (String, mpsc::Receiver<String>) {
    let (tx, rx) = mpsc::channel();
    let base = crate::serve(usize::MAX, move |line| {
        let (status, body) = answer(line);
        // Told before the answer goes, so a lookup that has its answers was seen asking.
        tx.send(line.trim().to_string())
            .ok()
            .map(|()| crate::json_reply(status, &body))
    });
    (base, rx)
}

const TTML: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p begin="0:05.000" end="0:07.000"><span begin="0:05.000" end="0:06.000">Made</span> <span begin="0:06.000" end="0:07.000">up</span></p></div></body></tt>"#;

/// Unison: nothing filed under the music video; the song's lyrics by its title and artist.
fn unison(line: &str) -> (u16, String) {
    if line.starts_with("GET /lyrics?song=Made+Up&artist=The+Band&album=Album&duration=201 ") {
        let entry = serde_json::json!({
            "success": true,
            "data": {
                "id": 7,
                "videoId": "songVersion",
                "format": "ttml",
                "lyrics": TTML,
                "submitter": { "displayName": "Someone", "keyId": "0a1b" },
            }
        });
        (200, entry.to_string())
    } else {
        let miss = r#"{"success":false,"error":"Lyrics not found","code":"NOT_FOUND"}"#;
        (404, miss.into())
    }
}

#[tokio::test]
async fn unison_should_ask_by_the_song_only_when_a_music_videos_id_misses() {
    let song = SongQuery {
        song: "Made Up (feat. A Guest)".into(),
        artist: "The Band".into(),
        album: Some("Album".into()),
        duration: Some(Duration::from_millis(201_400)),
    };
    let (base, asked) = stand_in(unison);
    let client = Unison::with_base(&base).expect("client");
    let found = client
        .find_track("musicVideo1", Some(&song))
        .await
        .expect("an answer");
    let Lookup::Words { curator, video, .. } = found else {
        panic!("word-timed lyrics expected, got {found:?}");
    };
    assert_eq!(
        (curator.as_deref(), video.as_deref()),
        (Some("0a1b"), Some("songVersion"))
    );
    let asked: Vec<String> = asked.try_iter().collect();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[0].starts_with("GET /lyrics?v=musicVideo1 "));

    // Not a music video: the video's ID alone, one request.
    let (base, asked) = stand_in(unison);
    let client = Unison::with_base(&base).expect("client");
    let found = client.find_track("aSong", None).await.expect("an answer");
    assert_eq!(found, Lookup::Missed);
    assert_eq!(asked.try_iter().count(), 1);
}
