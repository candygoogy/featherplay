use std::time::{Duration, SystemTime, UNIX_EPOCH};

use featherplay_integrations::NowPlaying;
use featherplay_integrations::discord::{
    self, art_url, card, external_asset_path, external_media_url, is_private_art,
    parse_external_asset, play_label, timeline, truncate_utf8,
};
use featherplay_store::{DiscordOptions, DiscordStatusText, DiscordTime};
use proptest::prelude::*;

fn read_at() -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(1_700_000_000_000)
}

fn playing() -> NowPlaying {
    NowPlaying {
        track_id: Some("vid123".into()),
        title: "Windowlicker".into(),
        artist: "Aphex Twin".into(),
        artist_id: Some("UCartist".into()),
        album: Some("Windowlicker EP".into()),
        album_id: Some("MPREb_album".into()),
        art_url: Some("https://lh3.googleusercontent.com/cover=w544-h544".into()),
        playing: true,
        position: Duration::from_secs(10),
        duration: Some(Duration::from_secs(100)),
        speed: 1.0,
    }
}

#[test]
fn discord_card_defaults_show_the_bar_links_and_button() {
    let c = card(&playing(), read_at(), &DiscordOptions::default());
    assert_eq!(c.details, "Windowlicker");
    assert_eq!(c.state.as_deref(), Some("Aphex Twin"));
    assert_eq!(c.start, Some(1_699_999_990_000));
    assert_eq!(c.end, Some(1_700_000_090_000));
    assert_eq!(
        c.details_url.as_deref(),
        Some("https://music.youtube.com/watch?v=vid123")
    );
    assert_eq!(
        c.state_url.as_deref(),
        Some("https://music.youtube.com/channel/UCartist")
    );
    assert_eq!(
        c.image_url.as_deref(),
        Some("https://music.youtube.com/browse/MPREb_album")
    );
    assert_eq!(c.image_text.as_deref(), Some("Windowlicker EP"));
    let mut single = playing();
    single.album = Some(single.title.clone());
    assert_eq!(
        card(&single, read_at(), &DiscordOptions::default()).image_text,
        None
    );
    assert_eq!(c.status_text, DiscordStatusText::Title);
    assert_eq!(
        c.button,
        Some((
            play_label().to_string(),
            "https://music.youtube.com/watch?v=vid123".to_string()
        ))
    );
}

#[test]
fn discord_card_time_can_be_elapsed_only_or_hidden() {
    let elapsed = DiscordOptions {
        time: DiscordTime::Elapsed,
        ..Default::default()
    };
    let c = card(&playing(), read_at(), &elapsed);
    assert_eq!((c.start, c.end), (Some(1_699_999_990_000), None));

    let off = DiscordOptions {
        time: DiscordTime::Off,
        ..Default::default()
    };
    let c = card(&playing(), read_at(), &off);
    assert_eq!((c.start, c.end), (None, None));

    // Paused: no time whatever the choice, and the cover says so.
    let paused = NowPlaying {
        playing: false,
        ..playing()
    };
    for time in [DiscordTime::Bar, DiscordTime::Elapsed, DiscordTime::Off] {
        let o = DiscordOptions {
            time,
            ..Default::default()
        };
        let c = card(&paused, read_at(), &o);
        assert_eq!((c.start, c.end), (None, None), "{time:?}");
        assert_eq!(c.image_text.as_deref(), Some(discord::paused()));
    }
}

#[test]
fn discord_status_text_follows_the_choice() {
    // What Discord's member list shows next to the user: the app's name, the state line
    // (artist) or the details line (title), as `status_display_type` 0, 1 or 2.
    for (choice, sent_as) in [
        (DiscordStatusText::App, 0),
        (DiscordStatusText::Artist, 1),
        (DiscordStatusText::Title, 2),
    ] {
        let o = DiscordOptions {
            status_text: choice,
            ..Default::default()
        };
        let c = card(&playing(), read_at(), &o);
        let sent = serde_json::to_value(discord::activity(&c)).expect("activity as JSON");
        assert_eq!(sent["status_display_type"], sent_as, "{choice:?}");
        // The lines themselves stay: title above, artist below.
        assert_eq!(c.details, "Windowlicker");
        assert_eq!(c.state.as_deref(), Some("Aphex Twin"));
    }
}

#[test]
fn discord_card_links_and_button_can_be_hidden() {
    let o = DiscordOptions {
        links: false,
        play_button: false,
        ..Default::default()
    };
    let c = card(&playing(), read_at(), &o);
    assert_eq!(
        (c.details_url, c.state_url, c.image_url),
        (None, None, None)
    );
    assert_eq!(c.button, None);
    // The cover itself stays.
    assert!(c.image.is_some());

    let button_only = DiscordOptions {
        links: false,
        ..Default::default()
    };
    assert!(card(&playing(), read_at(), &button_only).button.is_some());
}

#[test]
fn discord_serializes_the_cover_separately_from_the_album_link() {
    let mut np = playing();
    let base = "https://i.ytimg.com/vi/vid123/hqdefault.jpg";
    let path = "a".repeat(83);
    let cover = format!("https://yt3.googleusercontent.com/{path}=w544-h544-l90-rj");
    let canonical = format!("https://lh3.googleusercontent.com/{path}=w544-h544-l90-rj");
    let long = format!("{base}?sqp={}", "x".repeat(240));
    for (url, image) in [
        (Some(cover.as_str()), canonical.as_str()),
        (Some(&long), base),
        (None, base),
    ] {
        np.art_url = url.map(str::to_owned);
        for links in [true, false] {
            let opts = DiscordOptions {
                links,
                ..Default::default()
            };
            let c = card(&np, read_at(), &opts);
            let sent = serde_json::to_value(discord::activity(&c)).unwrap();
            let assets = &sent["assets"];
            assert_eq!(assets["large_image"], image);
            assert_eq!(
                assets["large_url"].as_str(),
                links.then_some("https://music.youtube.com/browse/MPREb_album")
            );
        }
    }
}

#[test]
fn discord_activity_sends_the_play_song_button() {
    // What goes down the pipe: Discord draws the button from `buttons` (for others only;
    // it hides an activity's buttons from its own user).
    let c = card(&playing(), read_at(), &DiscordOptions::default());
    let sent = serde_json::to_value(discord::activity(&c)).expect("activity as JSON");
    assert_eq!(
        sent["buttons"],
        serde_json::json!([{
            "label": play_label(),
            "url": "https://music.youtube.com/watch?v=vid123",
        }])
    );
    assert_eq!(sent["type"], 2, "a Listening activity");

    let off = DiscordOptions {
        play_button: false,
        ..Default::default()
    };
    let sent = serde_json::to_value(discord::activity(&card(&playing(), read_at(), &off)))
        .expect("activity as JSON");
    assert!(sent.get("buttons").is_none(), "{sent}");
}

#[test]
fn discord_card_pads_short_and_drops_empty_fields() {
    let np = NowPlaying {
        title: "X".into(),
        artist: "  ".into(),
        track_id: None,
        ..playing()
    };
    let c = card(&np, read_at(), &DiscordOptions::default());
    assert_eq!(c.details.chars().count(), 2);
    assert!(c.details.starts_with('X'));
    assert_eq!(c.state, None);
    // No song id: no link and no button.
    assert_eq!((c.details_url, c.button), (None, None));
}

#[test]
fn discord_truncates_on_char_boundary() {
    let e = "é".repeat(100);
    assert_eq!(truncate_utf8(&e, 128).len(), 128);

    let cjk = "日本".repeat(50);
    let cut = truncate_utf8(&cjk, 128);
    assert!(cut.len() <= 128);
    assert!(cjk.is_char_boundary(cut.len()));
    assert!(cut.chars().all(|c| c == '日' || c == '本'));
    assert_eq!(cut.len(), 126);

    assert_eq!(truncate_utf8("short", 128), "short");
}

#[test]
fn discord_timeline_runs_from_the_position() {
    let secs = |s: u64| Some(Duration::from_secs(s));
    // (case, position in ms, duration, speed, playing, the bar's start and end)
    let cases = [
        // "00:05 ━━━ 02:27": started 5.25 s before the read, ends 147 s after the start.
        (
            "playing",
            5_250,
            secs(147),
            1.0,
            true,
            Some((1_699_999_994_750, 1_700_000_141_750)),
        ),
        (
            "a seek moves both ends",
            60_000,
            secs(147),
            1.0,
            true,
            Some((1_699_999_940_000, 1_700_000_087_000)),
        ),
        // 10 s into a 100 s song is 5 s of listening, with 45 s to go.
        (
            "at 2x the bar ends when the song does",
            10_000,
            secs(100),
            2.0,
            true,
            Some((1_699_999_995_000, 1_700_000_045_000)),
        ),
        ("paused: no bar", 5_250, secs(147), 1.0, false, None),
        ("no duration: no bar", 5_250, None, 1.0, true, None),
    ];
    for (case, position, duration, speed, playing, bar) in cases {
        let np = NowPlaying {
            playing,
            position: Duration::from_millis(position),
            duration,
            speed,
            ..Default::default()
        };
        assert_eq!(timeline(&np, read_at()), bar, "{case}");
    }
}

#[test]
fn discord_art_url_normalizes_covers_to_plain_stable_jpegs() {
    // YouTube video thumbnails strip expiring query parameters, normalize hosts, and avoid WebP.
    let sd = "https://i.ytimg.com/vi/dQw4w9WgXcQ/sddefault.jpg?sqp=-oaymwEWCJADEOEBIAQqCghqEJQEGHgg6AJIWg&rs=AMzJL3k0123456789abcdef0123456789a";
    let hq = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg?sqp=-oaymwEWCJADEOEBIAQqCghqEJQEGHgg6AJIWg&rs=AMzJL3k0123456789abcdef0123456789a";
    let hq720 =
        "https://i1.ytimg.com/vi/dQw4w9WgXcQ/hq720.jpg?sqp=-oaymwEKCKAGEMIDIABIWg&rs=AMzJL3abc";
    let webp = "https://i.ytimg.com/vi_webp/dQw4w9WgXcQ/hqdefault.webp?sqp=abc&rs=def";
    assert_eq!(
        art_url(sd).as_deref(),
        Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/sddefault.jpg")
    );
    assert_eq!(
        art_url(hq).as_deref(),
        Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg")
    );
    assert_eq!(
        art_url(hq720).as_deref(),
        Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hq720.jpg")
    );
    assert_eq!(
        art_url(webp).as_deref(),
        Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg")
    );

    // Google CDN variants of the same cover unify on one stable JPEG URL.
    let id = "a".repeat(83);
    let expected = format!("https://lh3.googleusercontent.com/{id}=w544-h544-l90-rj");
    for variant in [
        format!("https://yt3.googleusercontent.com/{id}=w60-h60-l90-rj"),
        format!("https://yt3.googleusercontent.com/{id}=w120-h120-l90-rj-dcKUSUbyEJ"),
        format!("https://lh3.googleusercontent.com/{id}=w226-h226-p-l90-rj"),
        format!("https://yt3.googleusercontent.com/{id}=w544-c-h544-k-c0x00ffffff-no-l90-rj"),
        format!("https://yt3.googleusercontent.com/{id}=s1200"),
        format!("https://lh3.googleusercontent.com/{id}=w544-h544"),
        format!("https://lh3.googleusercontent.com/{id}"),
    ] {
        assert_eq!(
            art_url(&variant).as_deref(),
            Some(expected.as_str()),
            "{variant}"
        );
    }

    // Channel/show covers on yt3.ggpht.com also force JPEG.
    assert_eq!(
        art_url("https://yt3.ggpht.com/ytc/AIdro_abc=s1200").as_deref(),
        Some("https://yt3.ggpht.com/ytc/AIdro_abc=w544-h544-l90-rj")
    );
}

#[test]
fn discord_art_url_shortens_overlong_urls_while_keeping_jpeg_or_drops_them() {
    let ytimg_base = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg";
    let ytimg_long = format!("{ytimg_base}?sqp={}&rs=AMzJL3", "a".repeat(220));
    assert!(ytimg_long.len() > 256);
    assert_eq!(art_url(&ytimg_long).as_deref(), Some(ytimg_base));

    let ytimg_base_too_long = format!(
        "https://i.ytimg.com/vi/{}/hqdefault.jpg?sqp=1",
        "a".repeat(240)
    );
    assert_eq!(art_url(&ytimg_base_too_long), None);

    // Base fits =s544-rj (8 bytes) but not =w544-h544-l90-rj (17 bytes).
    let guc_base_fits = format!("https://lh3.googleusercontent.com/{}", "a".repeat(214));
    let guc_long_fits = format!(
        "https://yt3.googleusercontent.com/{}=w544-h544-l90-rj",
        "a".repeat(214)
    );
    assert_eq!(guc_long_fits.len(), 265);
    let expected = format!("{guc_base_fits}=s544-rj");
    assert_eq!(expected.len(), 256);
    assert_eq!(art_url(&guc_long_fits).as_deref(), Some(expected.as_str()));

    let guc_too_long = format!(
        "https://yt3.googleusercontent.com/{}=w544-h544-l90-rj",
        "a".repeat(215)
    );
    assert_eq!(art_url(&guc_too_long), None);
}

#[test]
fn discord_art_url_rejects_invalid_and_private_upload_urls() {
    let locker =
        "https://i9.ytimg.com/vi_locker/7gSxluH1wuc/locker.png?sqp=-oaymwEGCHgQeCAA&rs=AMzJL3";
    assert!(is_private_art(locker));
    assert_eq!(art_url(locker), None);

    // A private upload must not fall back to a nonexistent public ytimg video thumbnail.
    let upload = NowPlaying {
        track_id: Some("7gSxluH1wuc".into()),
        art_url: Some(locker.into()),
        ..playing()
    };
    assert_eq!(
        card(&upload, read_at(), &DiscordOptions::default()).image,
        None
    );

    for bad in [
        "",
        "http://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg",
        "//lh3.googleusercontent.com/cover=w544-h544",
        "https://",
        "https://lh3.googleusercontent.com",
        "https://lh3.googleusercontent.com/",
        "https://lh3.googleusercontent.com/=w544-h544",
        "https://user@lh3.googleusercontent.com/cover=w544-h544",
        "https://lh3.googleusercontent.com/cover with space",
        "https://lh3.googleusercontent.com/cover\n",
        "https://lh3.googleusercontent.com/cover\t",
        "https://lh3.googleusercontent.com/cover\x00",
        "https://lh3.googleusercontent.com/cover\x7f",
    ] {
        assert_eq!(art_url(bad), None, "expected None for {bad:?}");
    }
}

#[test]
fn discord_card_falls_back_to_ytimg_for_missing_or_invalid_art() {
    let opts = DiscordOptions::default();

    let no_art = NowPlaying {
        track_id: Some("dQw4w9WgXcQ".into()),
        art_url: None,
        ..playing()
    };
    assert_eq!(
        card(&no_art, read_at(), &opts).image.as_deref(),
        Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg")
    );

    let bad_art = NowPlaying {
        track_id: Some("ab_-12CD".into()),
        art_url: Some("http://insecure.example/cover.jpg".into()),
        ..playing()
    };
    assert_eq!(
        card(&bad_art, read_at(), &opts).image.as_deref(),
        Some("https://i.ytimg.com/vi/ab_-12CD/hqdefault.jpg")
    );

    for bad_id in [
        None,
        Some(""),
        Some("vid/123"),
        Some("vid?foo=1"),
        Some("vid#frag"),
        Some("vid..123"),
    ] {
        let np = NowPlaying {
            track_id: bad_id.map(str::to_string),
            art_url: None,
            ..playing()
        };
        assert_eq!(
            card(&np, read_at(), &opts).image,
            None,
            "expected None for track_id={bad_id:?}"
        );
    }

    let overlong_id = NowPlaying {
        track_id: Some("a".repeat(230)),
        art_url: None,
        ..playing()
    };
    assert_eq!(card(&overlong_id, read_at(), &opts).image, None);
}

#[test]
fn a_cover_path_that_a_url_would_rewrite_is_refused() {
    let path = "external/abc/https/lh3.googleusercontent.com/cover";
    assert_eq!(parse_external_asset(&format!("mp:{path}")), Some(path));
    for odd in ['<', '>', '"', '`', '{', '}', '^'] {
        assert_eq!(parse_external_asset(&format!("mp:{path}{odd}")), None);
    }
}

const URL_TOKEN_CHARS: &[char] = &[
    'a', 'b', 'c', 'd', 'e', 'f', '0', '1', '2', '3', 'A', 'B', 'Z', '-', '_',
];

fn token_strategy(min: usize, max: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(URL_TOKEN_CHARS), min..=max)
        .prop_map(|chars| chars.into_iter().collect())
}

proptest! {
    #[test]
    fn art_url_arbitrary_input_invariants_and_idempotence(
        s in prop_oneof![
            any::<String>(),
            any::<String>().prop_map(|rest| format!("https://{rest}")),
        ]
    ) {
        let res = art_url(&s);
        if let Some(out) = res {
            prop_assert!(out.starts_with("https://"));
            prop_assert!(out.len() > "https://".len());
            prop_assert!(out.len() <= 256);
            prop_assert!(!out.bytes().any(|b| b <= b' ' || b == 0x7f));
            prop_assert!(!is_private_art(&out));
            let video = out.strip_prefix("https://i.ytimg.com/");
            prop_assert!(!video.is_some_and(|path| path.starts_with("vi_webp/")));
            prop_assert_eq!(art_url(&out), Some(out));
        }
    }

    #[test]
    fn external_asset_path_accepts_only_plain_relative_external_paths(
        raw in prop_oneof![
            any::<String>(),
            any::<String>().prop_map(|rest| format!("mp:external/{rest}")),
            (token_strategy(4, 48), token_strategy(4, 64)).prop_map(|(h, f)| {
                format!("mp:external/{h}/https/lh3.googleusercontent.com/{f}%3Dw544-h544-l90-rj")
            }),
        ]
    ) {
        let reply = serde_json::json!({
            "cmd": "SET_ACTIVITY",
            "evt": null,
            "data": { "assets": { "large_image": raw } }
        });
        prop_assert_eq!(external_asset_path(&reply, false), None);
        let parsed = parse_external_asset(&raw);
        let extracted = external_asset_path(&reply, true);
        prop_assert_eq!(extracted.as_deref(), parsed);
        if let Some(path) = parsed {
            prop_assert!(path.starts_with("external/"));
            prop_assert!(path.len() <= 512);
            prop_assert!(path.bytes().all(|b| b > b' ' && b < 0x7f));
            prop_assert!(!path.contains(['?', '#', '\\', '@', ':']));
            prop_assert!(!path.split('/').any(|s| s.is_empty() || s == "." || s == ".."));
            let url = external_media_url(path).expect("validated path builds fixed-host URL");
            prop_assert!(url.starts_with("https://media.discordapp.net/external/"));
            prop_assert_eq!(
                url.strip_prefix("https://media.discordapp.net/"),
                Some(path)
            );
            let parsed_url = reqwest::Url::parse(&url).expect("valid fixed-host URL");
            prop_assert_eq!(parsed_url.scheme(), "https");
            prop_assert_eq!(parsed_url.host_str(), Some("media.discordapp.net"));
            prop_assert!(parsed_url.username().is_empty() && parsed_url.password().is_none());
            prop_assert_eq!(parsed_url.port(), None);
            prop_assert_eq!(parsed_url.query(), None);
            prop_assert_eq!(parsed_url.fragment(), None);
            prop_assert_eq!(parsed_url.path(), format!("/{path}"));
        }
    }

    #[test]
    fn discord_lyric_field_is_a_whole_prefix_or_padded_single_character(
        text in "[^\\s\\p{Cc}\\u{061c}\\u{200e}\\u{200f}\\u{202a}-\\u{202e}\\u{2066}-\\u{206f}]{1,160}"
    ) {
        let o = DiscordOptions { live_lyrics: true, lyric_format: "{lyrics}".into(), ..Default::default() };
        let np = playing();
        let mut c = card(&np, read_at(), &o);
        let line = discord::Lyric { track_id: "vid123".into(), text };
        discord::add_lyric(&mut c, &np, &o, &line);
        let sent = c.state.unwrap();
        prop_assert!(sent.len() <= 128 && sent.chars().count() >= 2);
        if line.text.chars().count() == 1 {
            prop_assert_eq!(sent.trim_end_matches('\u{2800}'), line.text.trim_end_matches('\u{2800}'));
        } else {
            prop_assert!(line.text.starts_with(&sent));
            if let Some(next) = line.text[sent.len()..].chars().next() {
                prop_assert!(sent.len() + next.len_utf8() > 128);
            }
        }
    }

    #[test]
    fn art_url_structured_ytimg_urls(
        host in prop::sample::select(&["i.ytimg.com", "i1.ytimg.com", "i9.ytimg.com"][..]),
        kind in prop::sample::select(&[("vi", "jpg"), ("vi_webp", "webp")][..]),
        id in token_strategy(1, 32),
        stem in prop::sample::select(&["hqdefault", "sddefault", "hq720", "mqdefault", "maxresdefault"][..]),
        query in prop_oneof![
            Just(String::new()),
            token_strategy(10, 120).prop_map(|q| format!("?sqp={q}&rs=AMzJL3")),
            token_strategy(200, 320).prop_map(|q| format!("?sqp={q}&rs=AMzJL3")),
        ]
    ) {
        let url = format!("https://{host}/{}/{id}/{stem}.{}{query}", kind.0, kind.1);
        let expected = format!("https://i.ytimg.com/vi/{id}/{stem}.jpg");
        let out = art_url(&url).expect("valid ytimg base always fits within 256 bytes");
        prop_assert_eq!(out.as_str(), expected.as_str());
        prop_assert!(out.len() <= 256);
        prop_assert!(!out.contains('?'));
        prop_assert_eq!(art_url(&out), Some(out));
    }

    #[test]
    fn art_url_structured_googleusercontent_urls(
        host in prop::sample::select(&["yt3.googleusercontent.com", "lh3.googleusercontent.com"][..]),
        path in prop_oneof![
            token_strategy(20, 120),
            token_strategy(190, 230),
        ],
        size_opts in prop::sample::select(&["w60-h60", "w120-h120", "w544-h544", "w226-h226", "s1200"][..]),
        extra_opts in prop::sample::select(&["", "-l90-rj", "-p-l90-rj", "-l90-rj-dcKUSUbyEJ", "-c-k-c0x00ffffff-no"][..]),
    ) {
        let url = format!("https://{host}/{path}={size_opts}{extra_opts}");
        let canonical = format!("https://lh3.googleusercontent.com/{path}=w544-h544-l90-rj");
        let short = format!("https://lh3.googleusercontent.com/{path}=s544-rj");
        let res = art_url(&url);

        if canonical.len() <= 256 {
            prop_assert_eq!(res.as_deref(), Some(canonical.as_str()));
        } else if short.len() <= 256 {
            prop_assert_eq!(res.as_deref(), Some(short.as_str()));
        } else {
            prop_assert_eq!(res.as_deref(), None);
        }

        if let Some(out) = res {
            prop_assert!(out.starts_with("https://lh3.googleusercontent.com/"));
            prop_assert!(out.ends_with("-rj"));
            prop_assert!(out.len() <= 256);
            prop_assert!(!out.bytes().any(|b| b <= b' ' || b == 0x7f));
            prop_assert_eq!(art_url(&out), Some(out));
        }
    }
}

#[test]
fn discord_live_lyrics_keep_the_song_time_art_and_button_and_never_expand_the_line() {
    let np = playing();
    let mut o = DiscordOptions {
        live_lyrics: true,
        lyric_status: true,
        lyric_format: "♫ {lyrics} • {artist}".into(),
        ..Default::default()
    };
    let base = card(&np, read_at(), &o);
    assert_eq!(base.status_text, DiscordStatusText::Title);
    let mut lyric = discord::Lyric {
        track_id: "vid123".into(),
        text: "  A {title}\nremains  ".into(),
    };
    let mut c = base.clone();
    discord::add_lyric(&mut c, &np, &o, &lyric);
    assert_eq!(c.details, "Windowlicker · Aphex Twin");
    assert_eq!(c.state.as_deref(), Some("♫ A {title} remains • Aphex Twin"));
    assert_eq!(c.state_url, None);
    assert_eq!(c.details_url, base.details_url);
    assert_eq!((c.start, c.end), (base.start, base.end));
    assert_eq!(c.image, base.image);
    assert_eq!(c.button, base.button);
    assert!(base.image_text.is_some() && c.image_text.is_none());
    let json = serde_json::to_value(discord::activity(&c)).unwrap();
    assert_eq!(json["status_display_type"], 1);
    assert_eq!(json["type"], 2);
    assert!(!format!("{lyric:?}").contains("remains"));
    assert!(!format!("{o:?}").contains("{lyrics}"));

    o.lyric_status = false;
    o.status_text = DiscordStatusText::Artist;
    let mut artist = card(&np, read_at(), &o);
    discord::add_lyric(&mut artist, &np, &o, &lyric);
    assert_eq!(artist.state, base.state);
    assert_eq!(artist.state_url, base.state_url);
    assert!(artist.details.contains("remains"));

    o.status_text = DiscordStatusText::Title;
    o.lyric_format = "{lyrics}".into();
    for single in ["I", "月", "🎵"] {
        lyric.text = single.into();
        let mut tiny = base.clone();
        discord::add_lyric(&mut tiny, &np, &o, &lyric);
        assert_eq!(tiny.state, Some(format!("{single}\u{2800}")));
    }
    o.lyric_format = "invalid".into();
    lyric.text = "雪".repeat(200);
    let mut long = base.clone();
    discord::add_lyric(&mut long, &np, &o, &lyric);
    let text = long.state.unwrap();
    assert!(text.starts_with("雪") && text.len() <= 128);
}

#[test]
fn discord_live_lyrics_are_opt_in_and_require_a_matching_playing_song() {
    let mut np = playing();
    let mut o = DiscordOptions::default();
    let mut line = discord::Lyric {
        track_id: "vid123".into(),
        text: "a line".into(),
    };
    fn ordinary(np: &NowPlaying, o: &DiscordOptions, lyric: &discord::Lyric) {
        let base = card(np, read_at(), o);
        let mut c = base.clone();
        discord::add_lyric(&mut c, np, o, lyric);
        assert_eq!(c, base);
    }
    ordinary(&np, &o, &line);
    o.live_lyrics = true;
    np.playing = false;
    ordinary(&np, &o, &line);
    np.playing = true;
    line.track_id = "other".into();
    ordinary(&np, &o, &line);
    line.track_id = "vid123".into();
    line.text = " \n ".into();
    ordinary(&np, &o, &line);
}

#[test]
fn discord_live_lyrics_keep_state_on_long_whitespace_title_and_strip_controls() {
    let np = NowPlaying {
        title: " ".repeat(140),
        artist: "Artist\n\u{202e}spoof".into(),
        ..playing()
    };
    let o = DiscordOptions {
        live_lyrics: true,
        lyric_status: true,
        lyric_format: "{title}{lyrics}".into(),
        ..Default::default()
    };
    let mut c = card(&np, read_at(), &o);
    let line = discord::Lyric {
        track_id: "vid123".into(),
        text: "hello\x00\x1b\u{202e}world".into(),
    };
    discord::add_lyric(&mut c, &np, &o, &line);
    let state = c.state.expect("lyric state must not vanish");
    assert!(state.contains("hello"), "{state:?}");
    assert!(
        !state
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{202e}' | '\u{2066}'..='\u{2069}')),
        "{state:?}"
    );
    assert!(
        !c.details
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{202e}' | '\u{2066}'..='\u{2069}')),
        "{:?}",
        c.details
    );
}

#[test]
fn discord_timeline_handles_extreme_speeds_and_durations_without_panicking() {
    for speed in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MIN_POSITIVE,
        -1.0,
        0.0,
    ] {
        let np = NowPlaying { speed, ..playing() };
        let _ = timeline(&np, read_at());
    }
    let huge = NowPlaying {
        position: Duration::from_secs(10),
        duration: Some(Duration::MAX),
        speed: 1.0,
        ..playing()
    };
    assert_eq!(timeline(&huge, read_at()), None);
}
