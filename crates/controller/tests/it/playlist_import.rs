//! Reading playlists from files and matching their songs, over the files in
//! `tests/fixtures/playlist_import/`.

use std::path::Path;
use std::time::Duration;

use featherplay_controller::playlist_import::{
    Answer, Import, LeftOut, List, MAX_ANSWERS, MAX_BYTES, MAX_LETTERS, MAX_SONGS, Song,
    Unreadable, Verdict, decide, read,
};
use featherplay_core::model::{
    AlbumId, AlbumRef, ArtistRef, LikeStatus, Track, TrackId, VideoType,
};
use proptest::prelude::*;

fn fixture(name: &str) -> Vec<u8> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/playlist_import");
    std::fs::read(dir.join(name)).expect(name)
}

/// "title | artist | album | seconds | isrc | id".
fn row(song: &Song) -> String {
    let seconds = song.seconds.map(|s| s.to_string()).unwrap_or_default();
    let isrc = song.isrc.as_deref().unwrap_or_default();
    let id = song.id.as_deref().unwrap_or_default();
    [&song.title, &song.artist, &song.album, &seconds, isrc, id].join(" | ")
}

/// A file, its lists with their number of songs, and one song: its list, its place, its row.
type Known = (
    &'static str,
    &'static [(&'static str, usize)],
    (usize, usize, &'static str),
);

#[test]
fn every_form_gives_the_songs_its_file_names() {
    #[rustfmt::skip]
    let files: &[Known] = &[
        ("tunemymusic-playlist.csv", &[("O Melhor da MPB", 6)],
            (0, 3, "Relicário - Ao Vivo | Cássia Eller | Acústico (Ao Vivo) |  | BRMCA0100113 | ")),
        ("tunemymusic-with-service-id.csv", &[("Favorite Songs", 4)],
            (0, 2, "怪獣 | Kry.exe & Nmy | 怪獣 - Single |  |  | ")),
        ("exportify-app.csv", &[("exportify-app", 4)],
            (0, 3, "Slow Jamz | Twista, Kanye West, Jamie Foxx | The College Dropout | 316 | USAT20303708 | ")),
        ("exportify-net.csv", &[("exportify-net", 7)],
            (0, 5, "I Don't Know Who You Are | Garfunkel and Oates | Slippery When Moist | 120 | USX9P1151461 | ")),
        ("spotify-own-data-Playlist1.json", &[("Slow evening", 3), ("From the radio", 4)],
            (1, 3, "Space Oddity - 2015 Remaster | David Bowie | David Bowie (aka Space Oddity) |  |  | ")),
        ("takeout-playlist-old-name-videos.csv", &[("takeout-playlist-old-name", 3)],
            (0, 2, " |  |  |  |  | M7lc1UVf-VE")),
        ("made-music-app-utf8-cr.txt", &[("made-music-app-utf8-cr", 3)],
            (0, 2, "Über den Dächern | Nordlicht | Über den Dächern | 274 |  | ")),
        ("made-music-app-utf16.txt", &[("made-music-app-utf16", 3)],
            (0, 2, "Über den Dächern | Nordlicht | Über den Dächern | 274 |  | ")),
        ("made-freeyourmusic.csv", &[("Slow evening", 3)],
            (0, 2, "Undertow | Night Freight |  | 3727 |  | ")),
    ];
    for (file, lists, (list, at, song)) in files {
        let got = read(&fixture(file), file).expect(file);
        let names: Vec<_> = got
            .lists
            .iter()
            .map(|l| (l.name.as_str(), l.songs.len()))
            .collect();
        assert_eq!(names, *lists, "{file}");
        assert_eq!(row(&got.lists[*list].songs[*at]), *song, "{file}");
        assert_eq!(got.left_out, LeftOut::default(), "{file}");
        assert!(!got.sides_guessed, "{file}");
    }
}

#[test]
fn forms_without_a_sample_and_files_that_are_no_list() {
    let one = |text: &[u8]| {
        let got = read(text, "Road trip.txt").expect("a list");
        assert_eq!(got.lists.len(), 1);
        assert_eq!(got.lists[0].name, "Road trip");
        let rows: Vec<String> = got.lists[0].songs.iter().map(row).collect();
        (rows.join("\n"), got.left_out, got.sides_guessed)
    };
    // Lines: Windows-1252, a numbered list, a dash inside the title, one line that is neither.
    let (rows, left_out, guessed) =
        one(b"Beyonc\xE9 - Halo\r\n2. Mira Sol \x96 Glasshouse - Live\r\nmy favourites\r\n");
    assert_eq!(
        rows,
        "Halo | Beyoncé |  |  |  | \nGlasshouse - Live | Mira Sol |  |  |  | "
    );
    assert_eq!(
        (left_out.lines, guessed),
        (vec!["my favourites".into()], true)
    );
    // A Music app in another language: by its places. Bare quotes are letters there.
    let mut header = vec!["Spalte"; 31].join("\t");
    header.replace_range(..6, "Name");
    let song = [
        "\"Heroes", "Bowie", "", "Album", "", "", "", "", "", "", "", "371",
    ]
    .join("\t");
    let (rows, ..) = one(format!("{header}\n{song}\nHalo\tBeyoncé\t\t\"I am\n").as_bytes());
    assert_eq!(
        rows,
        "\"Heroes | Bowie | Album | 371 |  | \nHalo | Beyoncé | \"I am |  |  | "
    );
    // M3U, and its paths unread.
    let m3u =
        "#EXTM3U\n#EXTINF:215 tvg-id=\"x\",Kaito - Moss\nC:\\a - b.mp3\n#EXTINF:-1,Undertow\n";
    let (rows, _, guessed) = one(m3u.as_bytes());
    assert_eq!(rows, "Moss | Kaito |  | 215 |  | \nUndertow |  |  |  |  | ");
    assert!(!guessed);
    // A quoted column over two lines; an album among the songs; an endless name.
    let csv = format!(
        "Title;Artist;Type\n\"Halo \"\"live\"\"\nin Rome\";B;Song\nLemonade;B;Album\n{};B;Song\n",
        "x".repeat(MAX_LETTERS + 1)
    );
    let (rows, left_out, _) = one(csv.as_bytes());
    assert_eq!(rows, "Halo \"live\" in Rome | B |  |  |  | ");
    assert_eq!((left_out.count, left_out.lines.len()), (2, 2));

    let mut many = "title,artist\n".to_owned();
    many.push_str(&"a,b\n".repeat(MAX_SONGS));
    assert!(read(many.as_bytes(), "x.csv").is_ok());
    many.push_str("a,b\n");
    for (bytes, why) in [
        (many.as_bytes(), Unreadable::TooManySongs),
        (&vec![b'a'; MAX_BYTES + 1], Unreadable::TooLarge),
        (b"PK\x03\x04rest", Unreadable::Packed),
        (b"title,artist\n", Unreadable::NoSongs),
        (
            b"https://example.invalid/listen?data=a;PRIVATE;VALUE\n",
            Unreadable::NoSongs,
        ),
        (
            b"<playlist><location>http://example.invalid/a - b</location></playlist>",
            Unreadable::NotAList,
        ),
        (b"{\"playlists\": 3}", Unreadable::NotAList),
        (
            b"Dear all,\nthe party is on Friday.\n",
            Unreadable::NotAList,
        ),
        (b"\x89PNG\r\n\x1A\n\0\0\0", Unreadable::NotAList),
    ] {
        assert_eq!(read(bytes, "x"), Err(why));
    }
}

/// Files as people have them, each with the rows it gives, or None if it is no list.
#[test]
fn a_file_is_read_as_a_person_would() {
    let named = |name: &str, text: &str| {
        let got = read(text.as_bytes(), name).ok()?;
        let songs = got.lists.iter().flat_map(|list| &list.songs);
        let rows: Vec<String> = songs.map(row).collect();
        Some((rows.join("; "), got.left_out.count))
    };
    // The two shrunk album names are text. A host after the marker makes an address.
    for (album, expected) in [
        ("🎵 //", "🎵 //"),
        (r":\\", r":\\"),
        ("://", "://"),
        (r":\\A", ""),
        ("://A", ""),
        ("'//.", ""),
    ] {
        let csv = format!("Title,Artist,Album\nSong,Ana,{album}");
        let got = read(csv.as_bytes(), "a.csv").unwrap();
        assert_eq!(got.lists[0].songs[0].album, expected);
    }
    let song = "Song | Ana |  |  |  | ";
    let long = "Song | Ana |  | 200 |  | ";
    #[rustfmt::skip]
    let cases = [
        // No folder of the PC is shown, kept or searched for.
        ("a.m3u", "C:\\Users\\Me\\Music\\01 - Ana - Song.mp3\n", song, 0),
        ("a.m3u", "#EXTM3U\n/home/me/Ana - Song.flac\n", song, 0),
        ("a.m3u8", "#EXTM3U\nhttps://example.invalid/listen.mp3?ticket=TEST_ONLY\nfile:///home/me/PRIVATE.flac\nAna%20-%20Song.flac\n", song, 2),
        ("a.m3u", "x/Ana & Bo - Song #3.mp3\nx/part&PRIVATE.ts\n", "Song #3 | Ana & Bo |  |  |  | ", 1),
        ("a.m3u", "# mine\n#EXTINF:200,Ana - Song\n/home/me/x/y.mp3\n", long, 0),
        ("a.m3u", "#EXTINF:200 tvg-logo=\"https://example.invalid/a,PRIVATE\",Ana - Song\nhttps://example.invalid/b", long, 0),
        ("a.txt", "D:\\Music\\Ana - Song.mp3\nD:\\Music\\Ana - Song.mp3\n",
            "Song | Ana |  |  |  | ; Song | Ana |  |  |  | ", 0),
        // Without headings only what stands before an address is sure.
        ("a.csv", "Tide,Ana,https://example.invalid/a,PRIVATE\nDusk,Bo,https://example.invalid/b,PRIVATE\n",
            "Tide | Ana |  |  |  | ; Dusk | Bo |  |  |  | ", 0),
        ("a.csv", "https://example.invalid/a,PRIVATE,Ana\nDusk,Bo,\n", "Dusk | Bo |  |  |  | ", 1),
        // Headings in the languages of the exports, and none at all.
        ("a.csv", "Titel;Interpret;Dauer\nSong;Ana;3:20\n", long, 0),
        ("a.csv", "Nr.;Titel;Interpret\n1;Song;Ana\n", song, 0),
        ("a.csv", "URI du titre,Nom du titre,Nom(s) de l'artiste,Durée du titre (ms)\nspotify:track:1,Song,Ana,200000\n", long, 0),
        ("a.csv", "曲名,アーティスト\nSong,Ana\n", song, 0),
        ("a.csv", "sep=;\r\nTitle;Artist\r\nSong;Ana\r\n", song, 0),
        ("a.csv", "Title,Artist,Duration (ms)\nSong,Ana,200000\n", long, 0),
        // One in a language that nobody thought of: its columns are asked about.
        ("a.csv", "Title,Zanger,Toegevoegd,Duration\nSong,Ana,2024-01-02,3:20\n", "Song |  |  | 200 |  | ", 0),
        // Lists of other tools, and lines that are no songs.
        ("a.json", r#"[{"title":"Song","artist":"Ana"}]"#, song, 0),
        ("a.csv", "Title,Artist,Type\nSong,Ana,Song\nTalk,Ana,Episode\n,Ana,Song\n", song, 2),
    ];
    for (name, text, rows, left) in cases {
        assert_eq!(named(name, text), Some((rows.to_owned(), left)), "{text}");
    }
    let asks = |text: &str| read(text.as_bytes(), "a.csv").unwrap();
    let mut asked = asks("Zanger,Title,Lijst\nAna,Song,Mix\nBo,,Mix\nCy,Tide,Mix\n");
    assert_eq!(asked.artists, [["Ana", "Cy"], ["Mix", "Mix"]]);
    asked.take_artist(Some(0));
    let songs = asked.lists[0].songs.iter().map(row).collect::<Vec<_>>();
    assert_eq!(songs, ["Song | Ana |  |  |  | ", "Tide | Cy |  |  |  | "]);
    assert!(
        asks("Title,Artist,Lijst\nSong,Ana,Mix\n")
            .artists
            .is_empty()
    );
    // A person's own file among the songs of a Spotify list has a line like the others.
    let own = r#"{"playlists":[{"name":"P","items":[
        {"track":{"trackName":"Song","artistName":"Ana"}},
        {"track":null,"localTrack":{"uri":"spotify:local:Caf%C3%A9+Trio::Night%3A+one:200"}}]}]}"#;
    let own = read(own.as_bytes(), "a.json").unwrap();
    assert_eq!(own.lists[0].songs.len(), 1);
    assert_eq!(own.left_out.lines, ["Night: one · Café Trio"]);
    let broken = read(
        b"Title,Artist\nCaf\xC3\xA9,\xC3\x89a\nB\xFFd,\xC3\x89a\n",
        "a.csv",
    )
    .unwrap();
    assert_eq!(broken.lists[0].songs[0].title, "Café");
}

#[test]
fn a_name_cut_out_of_a_path_has_no_space_at_its_ends() {
    for (path, name) in [
        ("/music/ Song .mp3", "Song"),
        ("/music/%20Song%20.mp3", "Song"),
        ("/music/01.  Song.mp3", "Song"),
        ("/0/\u{1}\"", "\""),
    ] {
        let got = read(format!("title,artist\nOther,{path}").as_bytes(), "a.csv").unwrap();
        assert_eq!(got.lists[0].songs[0].artist, name, "{path}");
    }
}

/// Any name a file can hold: signs that CSV uses among them, no space at the ends. What
/// looks like a folder is made shorter on purpose, so none does.
fn name() -> impl Strategy<Value = String> {
    "[ -~äé夜\u{1F3B5}]{0,12}".prop_map(|s| {
        // A single replacement can turn three slashes into an address with two.
        // Generate ordinary names here. The address property covers both separators.
        let mut s = s;
        while s.contains(":/") || s.contains(":\\") || s.contains("//") || s.contains(r"\\") {
            s = s
                .replace(":/", ":")
                .replace(":\\", ":")
                .replace("//", "/")
                .replace(r"\\", "\\");
        }
        s.trim_start_matches(['/', '\\', '~', ' '])
            .trim()
            .to_owned()
    })
}

fn song() -> impl Strategy<Value = Song> {
    (
        name().prop_filter("a title", |t| !t.is_empty()),
        name(),
        name(),
        prop::option::of(1u32..5000),
    )
        .prop_map(|(title, artist, album, seconds)| Song {
            title,
            artist,
            album,
            seconds,
            ..Song::default()
        })
}

proptest! {
    #[test]
    fn stream_addresses_never_supply_search_words_or_saved_text(
        scheme in prop::sample::select(vec!["https://", "HTTP://", "rtsp://", "icy://", "//", "file://"]),
        path in prop::sample::select(vec!["", "/radio/", "../audio/", "./", "music/"]),
        mark in prop::sample::select(vec!["?", "#", "&", "="]),
        token in "[a-zA-Z0-9]{1,32}",
        suffix in prop::sample::select(vec!["", ".mp3", ".mp3?ticket=abc", "#fragment"]),
        punct in r"[[:punct:]\p{P}]",
        host in prop::sample::select(vec!["radio.invalid", "radio:8080", "LOCALHOST", "localhost.", "LOCALHOST.", "[::1]"]),
        name in prop::sample::select(vec!["AC//DC", "Face//Off", "one // two", "Dear//Mr. Moon"]),
    ) {
        let plain = read(format!("Ana - {name}").as_bytes(), "a.txt").unwrap();
        prop_assert_eq!(&plain.lists[0].songs[0].title, name);
        for marker in ["https://", r"https:\\", "//"] {
            let url = format!("Song{punct}{marker}{host}/live?ticket=PRIVATE{token}");
            for (file, body) in [
                ("a.txt", format!("Ana - {url}\nAna - Other")),
                ("a.csv", format!("Title,Artist\n\"{}\",Ana\nOther,Ana", url.replace('"', "\"\""))),
                ("a.m3u", format!("#EXTM3U\n#EXTINF:30,Ana - {url}\npath\n#EXTINF:30,Ana - Other\npath")),
            ] {
                let got = read(body.as_bytes(), file).unwrap();
                let job = featherplay_controller::playlist_import::Job::new(1, file, got, |_| true);
                let words: Vec<_> = job.lists[0].songs.iter().map(|item| item.song.words()).collect();
                prop_assert_eq!(words, ["Other Ana"], "{}", file);
                prop_assert!(!serde_json::to_string(&job).unwrap().contains("PRIVATE"));
            }
        }
        let relative = format!("{path}part.ts{mark}PRIVATE{token}");
        for entry in [relative, format!("custom+1:PRIVATE{token}"), format!("PRIVATE{token}.aac\n#EXT-X-ENDLIST")] {
            let body = format!("#EXTM3U\n#EXTINF:10,\n{entry}\n#EXTINF:10,Ana - Song\n{entry}");
            let got = read(body.as_bytes(), "a.m3u8").unwrap();
            let job = featherplay_controller::playlist_import::Job::new(1, "a.m3u8", got, |_| true);
            let words: Vec<_> = job.lists[0].songs.iter().map(|item| item.song.words()).collect();
            prop_assert_eq!(words, ["Song Ana"]);
            prop_assert!(!serde_json::to_string(&job).unwrap().contains("PRIVATE"));
        }
        let manifest = format!("PRIVATE{token}.aac\n#EXT-X-ENDLIST\n#EXTINF:30,Ana - Song\npart.ts");
        let got = read(manifest.as_bytes(), "a.txt").unwrap();
        prop_assert_eq!(got.lists[0].songs.len(), 1);
        prop_assert_eq!(got.lists[0].songs[0].words(), "Song Ana");
        let parsed = format!("{got:?}");
        prop_assert!(!parsed.contains("PRIVATE"));
        let url = format!("{scheme}example.invalid/PRIVATE{token}{suffix}");
        for (file, body) in [
            ("a.m3u", format!("#EXTM3U\n#PLAYLIST:{url}\n{url}\n#EXTINF:30,Ana - Song\n{url}")),
            ("a.txt", format!("Ana - Song\nAna - {url}")),
            ("a.csv", format!("Title,Artist,Album,Playlist\nSong,Ana,{url},{url}\n{url},Ana,,")),
            ("a.tsv", format!("Title\tZanger\nSong\t{url}\n{url}\tAna")),
            ("a.json", format!(r#"[{{"title":"Song","artist":"{url}"}},{{"title":"{url}"}}]"#)),
        ] {
            let got = read(body.as_bytes(), file).unwrap();
            prop_assert_eq!(got.left_out.count, 1, "{}", file);
            prop_assert_eq!(got.left_out.lines.as_slice(), [""], "{}", file);
            prop_assert_eq!(got.lists.len(), 1);
            prop_assert_eq!(got.lists[0].songs.len(), 1);
            prop_assert_eq!(&got.lists[0].songs[0].title, "Song");
            let parsed = format!("{got:?}");
            prop_assert!(!parsed.contains("PRIVATE"));
            let job = featherplay_controller::playlist_import::Job::new(1, file, got, |_| true);
            prop_assert!(!serde_json::to_string(&job).unwrap().contains("PRIVATE"));
        }
    }

    #[test]
    fn any_bytes_end_in_songs_within_the_bounds_or_a_reason(
        start in prop::sample::select(vec![
            "", "{", "#EXTM3U\n#EXTINF:", "title,artist\n", "Name\tArtist\tTime\n", "\u{FEFF}",
            "aaaaaaaaaaa,2024-\n", "{\"tracks\":[{\"track\":\"",
        ]),
        middle in prop::collection::vec(any::<u8>(), 0..300),
        text in prop_oneof![
            "[a-z0-9 ,;|\t\"\r\n:.{}-]{0,300}",
            "[a-zé]{490,520}",
        ],
        end in prop::sample::select(vec!["", "\"}]}", "\""]),
    ) {
        for body in [&middle[..], text.as_bytes()] {
            let bytes = [start.as_bytes(), body, end.as_bytes()].concat();
            let Ok(got) = read(&bytes, "a/b\\c.csv") else { continue };
            prop_assert!(!got.lists.is_empty());
            for song in got.lists.iter().flat_map(|l| {
                assert!(!l.songs.is_empty() && l.name.chars().count() <= MAX_LETTERS);
                &l.songs
            }) {
                prop_assert!(!song.title.is_empty() || song.id.is_some());
                for text in [&song.title, &song.artist, &song.album] {
                    prop_assert!(text.chars().count() <= MAX_LETTERS);
                    prop_assert!(!text.contains(char::is_control) && text.trim() == text);
                }
            }
        }
    }

    #[test]
    fn a_list_written_as_a_table_is_read_the_same(
        songs in prop::collection::vec(song(), 1..12),
        separator in prop::sample::select(vec![',', ';', '\t', '|']),
        line_end in prop::sample::select(vec!["\n", "\r\n", "\r"]),
        always_quoted in any::<bool>(),
    ) {
        let write = |text: &str| {
            if always_quoted || text.contains([separator, '"']) {
                format!("\"{}\"", text.replace('"', "\"\""))
            } else {
                text.to_owned()
            }
        };
        let mut file = ["Track name", "Artist name", "Album", "Duration"].join(&separator.to_string());
        for song in &songs {
            let seconds = song.seconds.map(|s| s.to_string()).unwrap_or_default();
            let columns = [&song.title, &song.artist, &song.album, &seconds].map(|c| write(c));
            file.push_str(line_end);
            file.push_str(&columns.join(&separator.to_string()));
        }
        let want = Import {
            lists: vec![List { name: "Mine".to_owned(), songs }],
            left_out: LeftOut::default(),
            sides_guessed: false,
            artists: Vec::new(),
        };
        prop_assert_eq!(read(file.as_bytes(), "Mine.csv"), Ok(want));
    }
}

/// Title, artists, album and seconds, as a search showed them.
type Row = (String, String, String, u32);

/// The answers to 41 searches of songs, signed out, 24 December 2026.
fn recorded() -> Vec<Vec<Row>> {
    serde_json::from_slice(&fixture("searches/answers.json")).expect("the recorded answers")
}

/// A row as the catalogue's track gives it.
fn answer((title, artists, album, seconds): &Row, video: bool) -> Answer {
    let track = Track {
        id: TrackId("aaaaaaaaaaa".into()),
        title: title.clone(),
        artists: artists
            .split(", ")
            .map(|name| ArtistRef {
                id: None,
                name: name.to_owned(),
            })
            .collect(),
        album: (!album.is_empty()).then(|| AlbumRef {
            id: AlbumId("album".into()),
            title: album.clone(),
        }),
        duration: Some(Duration::from_secs((*seconds).into())),
        video_type: if video {
            VideoType::MusicVideo
        } else {
            VideoType::Song
        },
        thumbnail: None,
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        library: None,
        explicit: false,
    };
    Answer::from(&track)
}

fn wanted(title: &str, artist: &str, album: &str, seconds: Option<u32>) -> Song {
    Song {
        title: title.to_owned(),
        artist: artist.to_owned(),
        album: album.to_owned(),
        seconds,
        ..Song::default()
    }
}

/// Each line of `wanted.tsv` was judged by hand: the song a file names, the search made for
/// it and, for some, for its code, and the answer that is the song.
#[test]
fn recorded_searches_give_the_songs_picked_by_hand() {
    let lists: Vec<Vec<Answer>> = recorded()
        .iter()
        .map(|l| l.iter().map(|r| answer(r, false)).collect())
        .collect();
    let table = String::from_utf8(fixture("searches/wanted.tsv")).expect("UTF-8");
    let mut seen = 0;
    for line in table.lines().skip(1) {
        let columns: Vec<&str> = line.split('\t').collect();
        let [search, title, artist, album, seconds, code, verdict, row] = columns[..] else {
            panic!("{line}");
        };
        let list = |n: &str| n.parse().map_or(&[][..], |n: usize| &lists[n][..]);
        let song = wanted(title, artist, album, seconds.parse().ok());
        let got = match decide(&song, list(search), list(code)) {
            Verdict::Sure(at) => ("sure", at.to_string()),
            Verdict::SureByCode(at) => ("sure", (list(search).len() + at).to_string()),
            Verdict::Doubtful(near) => {
                assert!(near.len() <= MAX_ANSWERS && near.iter().all(|c| !c.doubts.is_empty()));
                ("doubtful", near[0].at.to_string())
            }
            Verdict::Missing => ("missing", String::new()),
        };
        assert_eq!(got, (verdict, row.to_owned()), "{line}");
        seen += 1;
    }
    assert_eq!(seen, 42);
}

/// Invented answers that are nearly the song, and some that are it by other words.
#[test]
fn a_song_that_only_looks_alike_is_never_sure() {
    #[derive(serde::Deserialize)]
    struct Case {
        name: String,
        want: (String, String, String, Option<u32>),
        answers: Vec<(String, String, String, u32, String)>,
        verdict: String,
        row: Option<usize>,
    }
    let cases: Vec<Case> =
        serde_json::from_slice(&fixture("searches/cases.json")).expect("the cases");
    let mut wrong = Vec::new();
    for case in &cases {
        let (title, artist, album, seconds) = &case.want;
        let answers: Vec<Answer> = case
            .answers
            .iter()
            .map(|(t, ar, al, s, kind)| {
                answer(&(t.clone(), ar.clone(), al.clone(), *s), kind == "video")
            })
            .collect();
        let got = decide(&wanted(title, artist, album, *seconds), &answers, &[]);
        let (said, at) = match &got {
            Verdict::Sure(at) | Verdict::SureByCode(at) => ("sure", Some(*at)),
            Verdict::Doubtful(near) => ("doubtful", Some(near[0].at)),
            Verdict::Missing => ("missing", None),
        };
        let right = match case.verdict.as_str() {
            "not sure" => said != "sure",
            verdict => said == verdict && (case.row.is_none() || case.row == at),
        };
        if !right {
            wrong.push(format!("{}: {got:?}", case.name));
        }
    }
    assert_eq!(cases.len(), 90);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A word for another version is one in the title and in the name of the album, in the
/// languages the service has. An answer that has it alone is never sure, also when the file
/// names no album or another answer is the same.
#[test]
fn another_version_is_never_sure_wherever_it_says_so() {
    #[rustfmt::skip]
    let albums = [
        "Relicário (Ao Vivo)", "En Vivo", "En Directo", "Live 1975-85", "Unplugged",
        "Songs (Acoustic)", "Acoustic Sessions", "Acústico", "Nightcore Hits",
        "Songs (Sped Up)", "Songs (Slowed + Reverb)", "Songs (Remixes)", "The Demos",
        "Piano Covers", "Covers", "Karaoke Hits", "ライブ 2019", "현장 라이브", "演唱会",
        "Концерт", "Songs (Taylor's Version)", "Rarities & Re-Recordings", "Lofi Versions",
        "Instrumentals", "A Cappella",
    ];
    let row = |album: &str| {
        let [title, artist] = ["Glasshouse", "Mira Sol"].map(str::to_owned);
        answer(&(title, artist, album.to_owned(), 200), false)
    };
    for album in albums {
        for (own, seconds) in [("", Some(202)), ("", None), ("Paper Rooms", Some(202))] {
            let song = wanted("Glasshouse", "Mira Sol", own, seconds);
            let got = decide(&song, &[row(album), row(album)], &[]);
            assert!(
                matches!(got, Verdict::Doubtful(_)),
                "{album}, {own}: {got:?}"
            );
        }
        // It is the wanted one where the file names it too.
        let song = wanted("Glasshouse", "Mira Sol", album, Some(200));
        assert_eq!(
            decide(&song, &[row(album)], &[]),
            Verdict::Sure(0),
            "{album}"
        );
    }
    // Two live albums are two, and one of them may only be called so.
    let song = wanted("Glasshouse", "Mira Sol", "Live at Oslo", Some(200));
    let got = decide(&song, &[row("Live Through This")], &[]);
    assert!(matches!(got, Verdict::Doubtful(_)), "{got:?}");
    // Words that only look like one.
    for album in ["Alive", "Discovery", "Paper Rooms"] {
        let song = wanted("Glasshouse", "Mira Sol", "", Some(200));
        assert_eq!(
            decide(&song, &[row(album)], &[]),
            Verdict::Sure(0),
            "{album}"
        );
    }
}

/// Every recorded song with a plain title, against itself in another version or by somebody
/// else, both ways round. Its length and album stay the same, so only the names can tell.
#[test]
fn a_recorded_song_is_never_sure_against_its_changed_self() {
    let versions = [
        " - Live",
        " (Live in Oslo)",
        " (Acoustic)",
        " - Remix",
        " (Kaito Remix)",
        " (Sped Up)",
        " (Slowed + Reverb)",
        " (Karaoke Version)",
        " (Instrumental)",
        " (Nova's Version)",
        " (Spanish Version)",
        " (Part 7)",
        ", Pt. 7",
        " 7",
        " (Reprise)",
        " (Demo)",
        " (Orchestral)",
        " (라이브)",
        " (ライブ)",
        " - Piano Version",
        " (2031 Version)",
        " (Extended Mix)",
        " (Cover)",
        " [Mixed]",
    ];
    let artists = [
        "Tribute to {}",
        "{} Tribute Band",
        "Karaoke {}",
        "{}s",
        "Nova Gray & {}",
        "Nova Gray",
    ];
    let mut songs: Vec<Row> = recorded().into_iter().flatten().collect();
    songs.retain(|(title, ..)| !title.contains(['(', '[']) && !title.contains(" - "));
    songs.sort_unstable();
    songs.dedup();
    assert!(songs.len() > 300, "{}", songs.len());
    for (i, song) in songs.iter().enumerate() {
        let first = song.1.split([',', '&']).next().unwrap_or_default().trim();
        let changed = versions
            .iter()
            .map(|v| (format!("{}{v}", song.0), song.1.clone()))
            .chain(
                artists
                    .iter()
                    .map(|a| (song.0.clone(), a.replace("{}", first))),
            )
            .map(|(title, artist)| (title, artist, song.2.clone(), song.3))
            // Each change on every fifth song, for a fifth of the time.
            .skip(i % 5)
            .step_by(5);
        for changed in changed {
            for (file, found) in [(song, &changed), (&changed, song)] {
                let file = wanted(&file.0, &file.1, &file.2, Some(file.3));
                let got = decide(&file, &[answer(found, false)], &[]);
                assert!(!matches!(got, Verdict::Sure(_)), "{file:?}\n{found:?}");
            }
        }
    }
}
