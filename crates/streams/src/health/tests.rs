use super::*;

const VISIONOS_URL: &str = "https://r1.example/videoplayback?id=1&c=VISIONOS&clen=5000000";
const TV_URL: &str = "https://r2.example/videoplayback?id=2&c=TVHTML5";
const TV_OTHER_URL: &str = "https://r3.example/videoplayback?id=3&c=TVHTML5";

fn probed(check: Check, reach: Reach) -> Probed {
    Probed { check, reach }
}

fn stream(url: &str) -> ResolvedStream {
    ResolvedStream {
        hls: None,
        url: url.into(),
        mime: "audio/webm".into(),
        itag: 251,
        bitrate_kbps: 130,
        content_length: None,
        expires_at: SystemTime::now() + Duration::from_secs(3600),
        duration: None,
        available_at: None,
        video_title: None,
        first_tag: None,
        loudness_db: None,
        via: crate::Via::NativeTv,
    }
}

/// A far check of a native URL, past its first MiB, that got `check`.
fn far(h: &Clients, name: &str, check: Check) {
    let url = format!("https://r9.example/videoplayback?id=9&c={name}");
    let probed = Probed {
        check,
        reach: Reach::Far,
    };
    h.checked(name, &url, probed, true);
}

fn no_url() -> Result<ResolvedStream, NativeError> {
    Err(NativeError::NoUrl("format 251 has no URL".into()))
}

/// A URL is usable while its client (`c=`) is on; a client that's off says nothing of
/// another's URLs, and a URL that names none stays usable.
#[test]
fn usable_follows_the_urls_client() {
    let h = Clients::load(None);
    assert!(h.usable(VISIONOS_URL));
    h.set_urls_off("VISIONOS", Duration::from_secs(60));
    assert!(!h.usable(VISIONOS_URL));
    assert!(h.usable(TV_URL));
    assert!(h.usable("https://r3.example/videoplayback?id=3"));
}

/// Either kind of refusal puts the client on probation. A midstream refusal also
/// drops its visitor, so its epoch advances on the first failure as well.
#[test]
fn a_second_url_refusal_turns_only_its_client_off() {
    let check = |case: &str, refuse: fn(&Clients, &str), first_epoch: u64| {
        let h = Clients::load(None);
        refuse(&h, "VISIONOS");
        assert!(h.on("VISIONOS") && h.on_probation("VISIONOS"), "{case}");
        assert_eq!(h.epoch(), first_epoch, "{case}: first refusal");
        refuse(&h, "VISIONOS");
        assert_eq!(h.epoch(), first_epoch + 1, "{case}: second refusal");
        assert!(!h.on("VISIONOS"), "{case}");
        assert!(h.on("TVHTML5"), "{case}: another client stays on");
    };
    check("first byte", Clients::refused_at_start, 0);
    check("midstream", Clients::refused_midstream, 1);
}

/// On probation, a check that plays ends it; a refused check turns the client off.
#[test]
fn a_check_on_probation_ends_it_or_turns_the_client_off() {
    let h = Clients::load(None);
    h.refused_midstream("VISIONOS");
    far(&h, "VISIONOS", Check::Unknown);
    assert!(h.on_probation("VISIONOS"), "no answer: still on probation");
    far(&h, "VISIONOS", Check::Plays);
    assert!(h.on("VISIONOS") && !h.on_probation("VISIONOS"));

    let h = Clients::load(None);
    h.refused_midstream("TVHTML5");
    far(&h, "TVHTML5", Check::Refused);
    assert!(!h.on("TVHTML5"));
}

/// The URLs a dropped visitor got aren't usable any more; other visitors' are.
#[test]
fn a_dropped_visitors_urls_are_not_usable() {
    let h = Clients::load(None);
    let other = "https://r1.example/videoplayback?id=9&c=VISIONOS";
    h.issued(VISIONOS_URL, 1);
    h.issued(other, 2);
    assert_eq!(h.page_of(VISIONOS_URL), Some(1));
    h.drop_page(1);
    assert_eq!(h.epoch(), 1);
    assert!(!h.usable(VISIONOS_URL));
    assert!(h.usable(other));
}

/// Answers without URLs for three different songs in a row turn the client off for hours,
/// kept across a restart; the same song again doesn't count, and a stream ends the run.
#[test]
fn answers_without_urls_for_songs_in_a_row_turn_the_client_off_across_restarts() {
    let dir = crate::test_dir("health-no-url");
    let file = dir.join("health.json");
    let h = Clients::load(Some(file.clone()));
    for video in ["a", "a", "b"] {
        h.answered("WEB_EMBEDDED_PLAYER", video, &no_url(), true);
    }
    assert!(h.on("WEB_EMBEDDED_PLAYER"), "two songs");
    h.answered("WEB_EMBEDDED_PLAYER", "c", &no_url(), false);
    assert!(
        h.on("WEB_EMBEDDED_PLAYER"),
        "a song prepared aside doesn't count"
    );
    h.answered("WEB_EMBEDDED_PLAYER", "c", &no_url(), true);
    assert!(!h.on("WEB_EMBEDDED_PLAYER"), "three songs");
    let next = Clients::load(Some(file));
    assert!(!next.on("WEB_EMBEDDED_PLAYER"), "still off after a restart");
    next.route_changed();
    assert!(
        !next.on("WEB_EMBEDDED_PLAYER"),
        "SABR only isn't the route's"
    );

    let h = Clients::load(None);
    h.answered("TVHTML5", "a", &no_url(), true);
    h.answered("TVHTML5", "b", &no_url(), true);
    let stream = Ok(stream(TV_URL));
    h.answered("TVHTML5", "c", &stream, true);
    h.answered("TVHTML5", "d", &no_url(), true);
    assert!(h.on("TVHTML5"), "a stream ended the run");
}

/// When a time off ends, the client is back on probation, and one more failure of the
/// kind that turned it off turns it off again.
#[test]
fn a_client_back_from_a_time_off_is_on_probation_and_one_failure_from_off() {
    let h = Clients::load(None);
    let bot = Err(NativeError::Skip(
        "LOGIN_REQUIRED: Sign in to confirm you're not a bot".into(),
    ));
    for _ in 0..FAILURES {
        h.answered("VISIONOS", "a", &bot, true);
    }
    assert!(!h.on("VISIONOS"));
    h.end_off("VISIONOS");
    assert!(h.on("VISIONOS") && h.on_probation("VISIONOS"));
    h.answered("VISIONOS", "a", &bot, true);
    assert!(!h.on("VISIONOS"), "off again after one failure");

    for video in ["a", "b", "c"] {
        h.answered("WEB_EMBEDDED_PLAYER", video, &no_url(), true);
    }
    h.end_off("WEB_EMBEDDED_PLAYER");
    assert!(h.on("WEB_EMBEDDED_PLAYER"));
    h.answered("WEB_EMBEDDED_PLAYER", "d", &no_url(), true);
    assert!(!h.on("WEB_EMBEDDED_PLAYER"), "off again after one more");
}

/// A route change forgets what the old route's URLs did, the dropped visitors too.
#[test]
fn a_route_change_turns_the_clients_back_on() {
    let h = Clients::load(None);
    h.set_off("VISIONOS", Duration::from_secs(60));
    h.issued(TV_URL, 1);
    h.drop_page(1);
    h.route_changed();
    assert!(h.usable(VISIONOS_URL) && h.usable(TV_URL));
}

/// A client whose answers fail is no longer asked natively, but its URLs, which yt-dlp gets
/// with its own version and visitor, stay usable: a broken native TV request doesn't block
/// yt-dlp's TV URLs.
#[test]
fn failing_answers_stop_the_asking_not_the_urls() {
    let h = Clients::load(None);
    let failed = Err(NativeError::Failed("player API answered 400".into()));
    for video in ["a", "b", "c"] {
        h.answered("TVHTML5", video, &failed, true);
    }
    assert!(!h.on("TVHTML5"), "not asked natively");
    assert!(
        h.urls_on("TVHTML5") && h.usable(TV_URL),
        "its URLs still go"
    );
    assert!(!h.far_check("TVHTML5"));
}

/// A request that got no answer is the connection's doing: a blip failing every resolve
/// at once turns no client off.
#[test]
fn network_errors_dont_count() {
    let h = Clients::load(None);
    let blip = Err(NativeError::Network("player API: connect timed out".into()));
    for video in ["a", "b", "c", "d"] {
        h.answered("VISIONOS", video, &blip, true);
    }
    assert!(h.on("VISIONOS"));
    assert_eq!(h.epoch(), 0);
}

/// The signed-in music web player is left out: its refusals turn nothing off and its URLs
/// stay usable.
#[test]
fn the_signed_in_client_is_not_tracked() {
    let h = Clients::load(None);
    let url = "https://r1.example/videoplayback?id=1&c=WEB_REMIX";
    h.refused_midstream(SIGNED);
    h.refused_midstream(SIGNED);
    h.refused_at_start(SIGNED);
    far(&h, SIGNED, Check::Refused);
    assert!(h.usable(url) && !h.on_probation(SIGNED));
    assert_eq!(h.epoch(), 0);
}

/// A visitor dropped once isn't dropped again: the second time says so and changes nothing.
#[test]
fn a_page_is_dropped_once() {
    let h = Clients::load(None);
    assert!(h.drop_page(3));
    assert!(!h.drop_page(3));
    assert_eq!(h.epoch(), 1);
}

/// Back from a time off for refused URLs, one refused check turns them off again at once,
/// however long ago the refusals that turned them off were; a check that plays ends it.
#[test]
fn a_refused_check_after_a_time_off_for_refusals_turns_the_urls_off_again() {
    let h = Clients::load(None);
    h.set_urls_off("VISIONOS", REFUSED_FOR);
    h.end_off("VISIONOS");
    assert!(h.urls_on("VISIONOS") && h.on_probation("VISIONOS"));
    far(&h, "VISIONOS", Check::Refused);
    assert!(!h.urls_on("VISIONOS"), "off again after one refused check");

    let h = Clients::load(None);
    h.set_urls_off("VISIONOS", REFUSED_FOR);
    h.end_off("VISIONOS");
    far(&h, "VISIONOS", Check::Plays);
    h.refused_at_start("VISIONOS");
    assert!(h.urls_on("VISIONOS"), "a check that played ended it");
}

/// A client whose URLs are off has its URLs read past the first MiB; one that plays is
/// handed over until it's refused, while the client's other URLs stay off.
#[test]
fn a_far_check_that_plays_makes_only_its_url_usable() {
    let h = Clients::load(None);
    h.set_urls_off("TVHTML5", REFUSED_FOR);
    assert!(h.far_check("TVHTML5") && !h.usable(TV_URL));
    h.checked("TVHTML5", TV_URL, probed(Check::Refused, Reach::Far), false);
    assert!(!h.usable(TV_URL), "still off");
    let epoch = h.epoch();
    h.checked("TVHTML5", TV_URL, probed(Check::Plays, Reach::Far), false);
    assert!(h.usable(TV_URL), "the URL that played");
    assert!(!h.usable(TV_OTHER_URL), "another of the client's URLs");
    assert!(!h.on("TVHTML5") && h.far_check("TVHTML5"));
    assert_eq!(h.epoch(), epoch, "nothing went off");
    h.unverify(TV_URL);
    assert!(!h.usable(TV_URL), "refused after all");
    assert!(h.epoch() > epoch, "so the kept stream is dropped");
}

/// Native TV URLs refused partway turned `TVHTML5` off while yt-dlp's (same `c=`) played:
/// each yt-dlp URL that plays is handed over, and the native client stays off, so no song
/// asks it again and no kept stream is dropped. (It used to turn the client back on, the
/// next native URL stalled and turned it off again, song after song.)
#[test]
fn ytdlp_urls_that_play_leave_an_off_native_client_off() {
    let h = Clients::load(None);
    h.refused_midstream("TVHTML5");
    h.refused_midstream("TVHTML5");
    assert!(!h.on("TVHTML5"));
    let epoch = h.epoch();
    for (i, url) in [TV_URL, TV_OTHER_URL].into_iter().enumerate() {
        assert!(h.far_check("TVHTML5"), "song {i}: its URL is read far");
        h.checked("TVHTML5", url, probed(Check::Plays, Reach::Far), false);
        assert!(h.usable(url), "song {i}: its URL is handed over");
        assert!(!h.on("TVHTML5"), "song {i}: the native step doesn't ask it");
    }
    assert!(h.usable(TV_URL), "the first song's URL is still kept");
    assert_eq!(h.epoch(), epoch, "no kept stream dropped");
}

/// On probation, only a far read of a native URL past its first MiB ends it: a short
/// song's read, or a yt-dlp URL's (same `c=`, another visitor), leaves it on.
#[test]
fn only_a_native_read_past_the_first_mib_ends_probation() {
    let h = Clients::load(None);
    h.refused_midstream("TVHTML5");
    h.checked("TVHTML5", TV_URL, probed(Check::Plays, Reach::Short), true);
    assert!(h.on_probation("TVHTML5"), "a short song's read");
    h.checked("TVHTML5", TV_URL, probed(Check::Plays, Reach::Far), false);
    assert!(h.on_probation("TVHTML5"), "a yt-dlp URL's read");
    h.checked("TVHTML5", TV_URL, probed(Check::Plays, Reach::Far), true);
    assert!(
        !h.on_probation("TVHTML5"),
        "a native URL read past its first MiB"
    );
}

/// The save makes its folder, and leaves no temporary file behind.
#[test]
fn the_save_makes_its_folder() {
    let dir = crate::test_dir("health-save");
    let file = dir.join("resolver").join("health.json");
    let h = Clients::load(Some(file.clone()));
    for video in ["a", "b", "c"] {
        h.answered("WEB_EMBEDDED_PLAYER", video, &no_url(), true);
    }
    assert!(file.is_file());
    let names: Vec<_> = std::fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["health.json"]);
}

/// A bad entry is skipped, the others kept; a file that isn't an object, or is too big,
/// gives nothing.
#[test]
fn a_saved_file_is_read_leniently() {
    let saved = parse_saved(
        r#"{"WEB_EMBEDDED_PLAYER": 1900000000, "TVHTML5": "soon", "VISIONOS": -1,
            "../x": 5, "": 5, "ANDROID": 1.5, "IOS": null}"#,
    );
    assert_eq!(saved, [("WEB_EMBEDDED_PLAYER".to_string(), 1_900_000_000)]);
    assert!(parse_saved("[1, 2]").is_empty());
    assert!(parse_saved(r#"{"VISIONOS": 1"#).is_empty(), "cut short");

    let dir = crate::test_dir("health-big");
    let file = dir.join("health.json");
    let pad = " ".repeat(SAVED_MAX as usize);
    std::fs::write(
        &file,
        format!(r#"{{"WEB_EMBEDDED_PLAYER": 1900000000}}{pad}"#),
    )
    .unwrap();
    assert!(read_saved(&file).is_empty());
}

mod props {
    use std::collections::{BTreeMap, HashMap, HashSet};

    use proptest::prelude::*;
    use serde_json::{Map, Value};

    use super::super::{NAME_MAX, SAVED_CLIENTS, parse_saved};
    use crate::lenient::test_support::{arb_json_value, arb_tricky_string};

    /// A client's name, up to the longest taken (`NAME_MAX`).
    fn arb_name() -> impl Strategy<Value = String> {
        "[A-Z][A-Z0-9_]{0,63}"
    }

    /// A name no client has: empty, one char too long and more, with a character a `c=`
    /// doesn't have, or any tricky text made lower case.
    fn arb_bad_name() -> impl Strategy<Value = String> {
        prop_oneof![
            Just(String::new()),
            prop::string::string_regex(&format!("[A-Z]{{{},{}}}", NAME_MAX + 1, NAME_MAX + 16))
                .unwrap(),
            "[A-Z0-9_]{0,8}[a-z./ :-][A-Z0-9_]{0,8}",
            arb_tricky_string().prop_map(|t| format!("{t}x")),
        ]
    }

    /// A value an entry can't have: anything but a whole number of seconds.
    fn arb_bad_value() -> impl Strategy<Value = Value> {
        arb_json_value().prop_filter("not a u64", |v| !v.is_u64())
    }

    /// An entry of a saved file, good or bad in either part, and whether its name is good
    /// (known from the generator, not from `client_name`).
    fn arb_entry() -> impl Strategy<Value = (String, bool, Value)> {
        let name = prop_oneof![
            arb_name().prop_map(|n| (n, true)),
            arb_bad_name().prop_map(|n| (n, false)),
        ];
        let value = prop_oneof![any::<u64>().prop_map(Value::from), arb_bad_value()];
        (name, value).prop_map(|((name, good), value)| (name, good, value))
    }

    proptest! {
        /// Whatever is mixed in, the valid entries (up to `SAVED_CLIENTS`) come back as they
        /// were saved, and no other: a bad name with a good value, a good name with a bad
        /// value, and more bad entries than are taken cost only themselves.
        #[test]
        fn valid_entries_survive_any_junk(
            valid in prop::collection::btree_map(arb_name(), any::<u64>(), 0..=SAVED_CLIENTS),
            bad_names in prop::collection::vec((arb_bad_name(), any::<u64>()), 0..40),
            bad_values in prop::collection::vec((arb_name(), arb_bad_value()), 0..40),
        ) {
            let mut map = Map::new();
            for (name, until) in bad_names {
                map.insert(name, Value::from(until));
            }
            for (name, value) in bad_values {
                if !valid.contains_key(&name) {
                    map.insert(name, value);
                }
            }
            for (name, until) in &valid {
                map.insert(name.clone(), Value::from(*until));
            }
            let mut got = parse_saved(&Value::Object(map).to_string());
            got.sort();
            let want: Vec<(String, u64)> = valid.into_iter().collect();
            prop_assert_eq!(got, want);
        }

        /// Any object reads as at most `SAVED_CLIENTS` entries, each a client's name, once,
        /// with the whole number it was saved with; as many as there are valid ones, up
        /// to that.
        #[test]
        fn any_object_reads_as_valid_entries(
            entries in prop::collection::vec(arb_entry(), 0..80),
        ) {
            let good: HashMap<String, bool> =
                entries.iter().map(|(n, g, _)| (n.clone(), *g)).collect();
            let map: Map<String, Value> = entries.into_iter().map(|(n, _, v)| (n, v)).collect();
            let saved: BTreeMap<&String, &Value> = map.iter().collect();
            let valid = saved
                .iter()
                .filter(|(name, value)| good[name.as_str()] && value.is_u64())
                .count();
            let got = parse_saved(&Value::Object(map.clone()).to_string());
            prop_assert_eq!(got.len(), valid.min(SAVED_CLIENTS));
            let mut seen = HashSet::new();
            for (name, until) in &got {
                prop_assert!(good[name.as_str()], "{:?}", name);
                prop_assert!(seen.insert(name), "{:?} twice", name);
                prop_assert_eq!(saved.get(name).and_then(|v| v.as_u64()), Some(*until));
            }
        }

        /// Any text at all reads as some entries, never a panic, and never more than
        /// `SAVED_CLIENTS`.
        #[test]
        fn any_text_reads(text in any::<String>()) {
            prop_assert!(parse_saved(&text).len() <= SAVED_CLIENTS);
        }
    }
}
