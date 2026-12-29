//! Bad local-server answers not covered by `lrclib.rs`, `word_timed.rs`, or the parser
//! unit tests: empty bodies, cut-off transfers, 429/500, oversized Unison bodies, cut-off
//! TTML, and an oversized LRCLIB `lyricsfile` alongside valid synced LRC.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::Duration;

use featherplay_lyrics::Lyrics;
use featherplay_lyrics::lrclib::{Lookup as LrcLookup, LrcLib, Query};
use featherplay_lyrics::unison::{Lookup as UnisonLookup, Unison};

fn reply(status: u16, body: &str) -> Vec<u8> {
    let n = body.len();
    format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n\
         content-length: {n}\r\nconnection: close\r\n\r\n{body}"
    )
    .into_bytes()
}

fn serve(requests: usize, bytes: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local port");
    let addr = listener.local_addr().expect("local addr");
    std::thread::spawn(move || {
        for stream in listener.incoming().take(requests) {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let _ = stream.write_all(&bytes);
        }
    });
    format!("http://{addr}/")
}

#[tokio::test]
async fn bad_http_answers_from_unison_and_lrclib_fail_or_degrade_cleanly() {
    let q = Query {
        title: "Harbour Lights".into(),
        artist: "The Lanterns".into(),
        album: Some("Pier Songs".into()),
        duration: Some(Duration::from_secs(180)),
    };
    let cutoff = b"HTTP/1.1 200 OK\r\ncontent-length: 200\r\nconnection: close\r\n\r\n{\"id\":1";
    let huge = b"HTTP/1.1 200 OK\r\ncontent-length: 3145728\r\nconnection: close\r\n\r\n{";

    // Unison: empty body, cut-off transfer, 429, 500, oversized body -> clear Err.
    for (name, raw, needle) in [
        ("empty", reply(200, ""), "unexpected Unison response"),
        ("cutoff", cutoff.to_vec(), "Unison request failed"),
        ("429", reply(429, "limit"), "429"),
        ("500", reply(500, "err"), "500"),
        ("huge", huge.to_vec(), "too large"),
    ] {
        let base = serve(1, raw);
        let client = Unison::with_base(&base).expect("client");
        let err = client.find("harbourVid1").await.expect_err(name);
        assert!(err.to_string().contains(needle), "{name}: {err}");
        if name == "429" {
            assert!(matches!(
                client.clone().find("anotherVid2").await,
                Err(featherplay_lyrics::unison::Error::RateLimited)
            ));
        }
    }

    // Unison: valid JSON carrying cut-off TTML -> clean Missed.
    let cut_ttml = r#"{"data":{"id":1,"videoId":"harbourVid1","format":"ttml","lyrics":"<tt><p begin=\"0:01\">Cut"}}"#;
    let base = serve(1, reply(200, cut_ttml));
    let got = Unison::with_base(&base)
        .expect("client")
        .find("harbourVid1")
        .await
        .expect("clean miss");
    assert_eq!(got, UnisonLookup::Missed);

    // A rate limit on the exact request rules out even the fallback search.
    let base = serve(1, reply(429, "limit"));
    let client = LrcLib::with_base(&base).unwrap();
    let error = client
        .find_with_retry(&q, || panic!("search after 429"))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("429"));
    assert!(matches!(
        client.clone().record(1).await,
        Err(featherplay_lyrics::lrclib::Error::RateLimited)
    ));

    // LRCLIB: empty body, cut-off transfer, 500 on both endpoints -> clear Err.
    for (name, raw, needle) in [
        ("empty", reply(200, ""), "unexpected LRCLIB response"),
        ("cutoff", cutoff.to_vec(), "LRCLIB request failed"),
        ("500", reply(500, "err"), "500"),
    ] {
        let base = serve(2, raw);
        let client = LrcLib::with_base(&format!("{base}api/")).expect("client");
        let err = client.find(&q).await.expect_err(name);
        assert!(err.to_string().contains(needle), "{name}: {err}");
    }

    // LRCLIB: oversized `lyricsfile` (> 512 KiB) is dropped while synced LRC still succeeds.
    let huge_lf = format!(
        "version: '1.0'\nlines:\n  words:\n{}",
        " ".repeat(520 * 1024)
    );
    let rec = serde_json::json!({
        "id": 42,
        "trackName": "Harbour Lights",
        "artistName": "The Lanterns",
        "duration": 180.0,
        "syncedLyrics": "[00:10.00]Harbour lights",
        "lyricsfile": huge_lf,
    });
    let base = serve(1, reply(200, &rec.to_string()));
    let found = LrcLib::with_base(&format!("{base}api/"))
        .expect("client")
        .find(&q)
        .await
        .expect("record still works");
    assert!(matches!(
        found,
        LrcLookup::Found {
            lyrics: Lyrics::Synced(_),
            lyricsfile: None,
            ..
        }
    ));
}
