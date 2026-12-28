//! Song titles as YouTube Music writes them, made fit to look lyrics up by: a guest credit in
//! brackets ("(feat. Kaguya(cv.Yuko Natsuyoshi))") is dropped, since lyrics servers file a
//! song under its own title. Anything else ("(Live)", "(Anime ver.)",
//! "- Remastered") names another recording and stays.
//!
//! `version_of` tells a title naming another arrangement or tempo of a song ("Aurora Vip",
//! "Song (Club Mix)", "Song - Sped Up") and gives the song's own title, so LRCLIB's record
//! for the version can be checked against the original's (`lrclib::LrcLib::find`).
//! `speed_version_of` tells only the ones that are the recording itself played slower or
//! faster, whose lines from elsewhere are checked too (`lrclib::LrcLib::copied_times`).

use std::ops::Range;

/// How a bracket credits a guest artist, lowercase (also LRCLIB's titles and artists).
pub(crate) const GUEST: [&str; 5] = ["feat.", "feat ", "ft.", "ft ", "featuring "];

/// The brackets, round or square, that aren't inside another, each with its own nested ones.
/// A bracket closed by the other kind, or never closed, starts none.
fn outer_brackets(title: &str) -> Vec<Range<usize>> {
    let mut outer = Vec::new();
    let mut open: Vec<(usize, char)> = Vec::new();
    for (i, c) in title.char_indices() {
        match c {
            '(' | '[' => open.push((i, c)),
            ')' | ']' => {
                let kind = if c == ')' { '(' } else { '[' };
                match open.pop() {
                    Some((start, k)) if k == kind => {
                        if open.is_empty() {
                            outer.push(start..i + c.len_utf8());
                        }
                    }
                    _ => open.clear(),
                }
            }
            _ => {}
        }
    }
    outer
}

/// The title without the brackets crediting a guest ("(feat. X)", "[ft. X]"), spaces
/// collapsed. A title that would be left empty is kept, its spaces collapsed.
pub fn without_guests(title: &str) -> String {
    let mut kept = String::with_capacity(title.len());
    let mut from = 0;
    for b in outer_brackets(title) {
        let inner = title[b.start + 1..b.end - 1].trim_start().to_lowercase();
        if GUEST.iter().any(|g| inner.starts_with(g)) {
            kept.push_str(&title[from..b.start]);
            kept.push(' ');
            from = b.end;
        }
    }
    kept.push_str(&title[from..]);
    let kept = collapse(&kept);
    if kept.is_empty() {
        collapse(title)
    } else {
        kept
    }
}

fn collapse(s: &str) -> String {
    crate::words::collapse(std::iter::once(s))
}

/// Words naming another arrangement or tempo of a song, which moves its lines in time: in a
/// bracket or after " - " ("(Club Mix)", "- Live at Wembley"). Not "Remaster(ed)", "Radio
/// Edit", "Edit" or "Version" alone, which keep the original's timing (or most of it).
const VERSION_WORDS: [&str; 12] = [
    "vip",
    "remix",
    "remixed",
    "rmx",
    "mix",
    "flip",
    "bootleg",
    "nightcore",
    "extended",
    "acoustic",
    "live",
    "slowed",
];
/// The ones taken bare at a title's end too ("Aurora Vip"): rarely a song's own last word.
const BARE_WORDS: [&str; 7] = [
    "vip",
    "remix",
    "remixed",
    "rmx",
    "bootleg",
    "nightcore",
    "slowed",
];
/// Words that may follow a bare one at the end ("Song VIP Mix", "Song Slowed + Reverb").
const BARE_AFTER: [&str; 4] = ["mix", "reverb", "edit", "version"];

/// The title of the song `title` is a version of (`VERSION_WORDS`, "Sped Up", "Speed Up"),
/// case aside: what comes before the first bracket or " - " part naming one, then before a
/// bare one at the end (`BARE_WORDS`). "Aurora Vip" and "Aurora Vip (feat. X)" give
/// "Aurora", "Song (Extended Mix)" "Song"; "Song (Original Mix)", "Song - Remastered 2011"
/// and "Song (Radio Edit)" none. Always the start of the title, trimmed, never empty.
pub fn version_of(title: &str) -> Option<&str> {
    let bracket = outer_brackets(title)
        .into_iter()
        .find(|b| !guest(&title[b.clone()]) && names_version(&title[b.clone()]))
        .map(|b| b.start);
    let dash = title
        .find(" - ")
        .filter(|&at| names_version(&title[at + 3..]));
    let cut = match (bracket, dash) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    let head = trim_base(cut.map_or(title, |at| &title[..at]));
    let base = match bare_base(head) {
        Some(base) => base,
        None if cut.is_some() => head,
        None => return None,
    };
    (!base.is_empty()).then_some(base)
}

/// `version_of`, only for a title naming the recording itself played at another speed
/// ("Song (Slowed & Reverbed)", "Song - Sped Up", "Song Nightcore"), and all of it:
/// "Song - Slowed Intro" isn't.
pub(crate) fn speed_version_of(title: &str) -> Option<&str> {
    let base = version_of(title)?;
    // The base is the trimmed title's start.
    let named = words(&title.trim_start()[base.len()..]);
    let word = |i: usize| named.get(i).map(|(_, word)| word.as_str());
    let speed = |i: usize| {
        let named = match word(i) {
            Some("up") => i > 0 && matches!(word(i - 1), Some("sped" | "speed")),
            word => matches!(word, Some("slowed" | "nightcore")),
        };
        named && !matches!(word(i + 1), Some("intro" | "outro"))
    };
    (0..named.len()).any(speed).then_some(base)
}

/// The words of `text`, lower case, each with where it starts.
fn words(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut in_word = false;
    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() {
            if !in_word {
                out.push((i, String::new()));
            }
            if let Some((_, w)) = out.last_mut() {
                w.extend(c.to_lowercase());
            }
        }
        in_word = c.is_alphanumeric();
    }
    out
}

/// Of `VERSION_WORDS`, the ones that are everyday words too ("Where We Live"): they name a
/// version only as a part's first word ("Live at Wembley", "Acoustic Version") or right
/// before one of `PLAIN_AFTER` ("Stripped Acoustic Version").
const PLAIN_WORDS: [&str; 4] = ["live", "extended", "acoustic", "flip"];
const PLAIN_AFTER: [&str; 6] = ["mix", "version", "edit", "session", "take", "set"];

/// Whether `part` (a bracket, or what follows " - ") names a version: one of `VERSION_WORDS`
/// ("mix" not after "original", `PLAIN_WORDS` only where they lead), or "sped up" /
/// "speed up".
fn names_version(part: &str) -> bool {
    let w = words(part);
    w.iter().enumerate().any(|(i, (_, word))| {
        let before = i.checked_sub(1).map(|j| w[j].1.as_str());
        let after = w.get(i + 1).map(|(_, a)| a.as_str());
        match word.as_str() {
            "mix" => before != Some("original"),
            "up" => matches!(before, Some("sped" | "speed")),
            word if PLAIN_WORDS.contains(&word) => {
                i == 0 || after.is_some_and(|a| PLAIN_AFTER.contains(&a))
            }
            word => VERSION_WORDS.contains(&word),
        }
    })
}

/// `head` without a version named bare at its end (`BARE_WORDS`, "sped up", with any of
/// `BARE_AFTER` after it), past any guest brackets: "Aurora Vip (feat. X)" → "Aurora".
fn bare_base(head: &str) -> Option<&str> {
    let mut core = head;
    for b in outer_brackets(head).into_iter().rev() {
        if b.end != core.len() || !guest(&core[b.clone()]) {
            break;
        }
        core = core[..b.start].trim_end();
    }
    let w = words(core);
    let mut i = w.len();
    while i > 0 && BARE_AFTER.contains(&w[i - 1].1.as_str()) {
        i -= 1;
    }
    let mut cut = None;
    loop {
        if i >= 2 && w[i - 1].1 == "up" && matches!(w[i - 2].1.as_str(), "sped" | "speed") {
            i -= 2;
        } else if i >= 1 && BARE_WORDS.contains(&w[i - 1].1.as_str()) {
            i -= 1;
        } else {
            break;
        }
        cut = Some(w[i].0);
    }
    let base = trim_base(&core[..cut?]);
    (!base.is_empty()).then_some(base)
}

/// Whether `bracket` (with its brackets) credits a guest: "(feat. X)".
fn guest(bracket: &str) -> bool {
    let inner = bracket[1..bracket.len() - 1].trim_start().to_lowercase();
    GUEST.iter().any(|g| inner.starts_with(g))
}

/// `s` without spaces around it, nor the punctuation that joined a version to it.
fn trim_base(s: &str) -> &str {
    s.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '-' | '–' | '—' | '(' | '[' | '+' | '/' | ',' | ':' | '|')
    })
    .trim()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn guests_should_go_and_other_brackets_stay() {
        assert_eq!(
            without_guests("Ex-Otogibanashi (feat. Kaguya(cv.Yuko Natsuyoshi))"),
            "Ex-Otogibanashi"
        );
        assert_eq!(without_guests("Song [Ft. Someone] (Live)"), "Song (Live)");
        assert_eq!(without_guests("Song (Featuring A & B) !"), "Song !");
        assert_eq!(without_guests("Song (Anime ver.)"), "Song (Anime ver.)");
        assert_eq!(
            without_guests("Song (Remix) [feat X"),
            "Song (Remix) [feat X"
        );
        assert_eq!(without_guests("Feat (Ft. X)"), "Feat");
        assert_eq!(without_guests("(feat. X)"), "(feat. X)");
    }

    #[test]
    fn a_title_naming_a_version_should_give_the_songs_own_title() {
        let cases = [
            ("Aurora Vip", Some("Aurora")),
            ("Aurora VIP (feat. Shion Lee)", Some("Aurora")),
            ("Aurora Vip (Extended Mix)", Some("Aurora")),
            ("Song (Club Mix)", Some("Song")),
            ("Song [Nightcore]", Some("Song")),
            ("Song - Sped Up", Some("Song")),
            ("Song (Slowed + Reverb)", Some("Song")),
            ("Song - Live at Wembley", Some("Song")),
            ("Song VIP Mix", Some("Song")),
            ("Song (Acoustic Version)", Some("Song")),
            ("Song (Stripped Acoustic Version)", Some("Song")),
            ("Song (feat. X) [Remix]", Some("Song (feat. X)")),
            // Kept timing, or not a version at all.
            ("Song (Original Mix)", None),
            ("Song - Remastered 2011", None),
            ("Song (Remastered)", None),
            ("Song (Radio Edit)", None),
            ("Song (Edit)", None),
            ("Song (Japanese Version)", None),
            ("Song (feat. Live Band)", None),
            ("Cake Mix", None),
            ("Live Forever", None),
            ("Song (Where We Live)", None),
            ("Song - The Extended Family", None),
            ("Remix", None),
            ("(Live)", None),
            ("", None),
        ];
        for (title, want) in cases {
            assert_eq!(version_of(title), want, "{title:?}");
        }
    }

    #[test]
    fn only_a_recording_at_another_speed_should_be_a_speed_version() {
        for title in [
            "Song (Slowed & Reverbed)",
            "  Song - Sped Up",
            "Song (Speed Up Version)",
            "Song Nightcore",
            "Song Remix (super slowed + reverb)",
            "Song (Luv n Lust Slowed) (feat. X)",
        ] {
            assert_eq!(speed_version_of(title), Some("Song"), "{title:?}");
        }
        for title in [
            "Song (Remix)",
            "Slowed",
            "Slowed Hearts (VIP)",
            "Song - Slowed Intro",
        ] {
            assert_eq!(speed_version_of(title), None, "{title:?}");
        }
    }

    /// A word of a title that names no version.
    fn plain_word() -> impl Strategy<Value = String> {
        "[A-Za-z][a-z]{1,7}".prop_filter("a version word", |w| {
            let w = w.to_lowercase();
            !(VERSION_WORDS.contains(&w.as_str())
                || BARE_AFTER.contains(&w.as_str())
                || ["up", "sped", "speed", "original", "feat", "ft", "featuring"]
                    .contains(&w.as_str()))
        })
    }

    /// `words` and the two-word ways to name a faster version.
    fn with_sped_up(words: &[&'static str]) -> Vec<&'static str> {
        [words, &["sped up", "speed up"]].concat()
    }

    /// `word` with each letter upper or lower case as `upper` says.
    fn cased(word: &str, upper: &[bool]) -> String {
        word.chars()
            .zip(upper.iter().cycle())
            .map(|(c, &u)| if u { c.to_ascii_uppercase() } else { c })
            .collect()
    }

    proptest! {
        /// Any text: no panic, and a base is the title's start, trimmed, never empty.
        #[test]
        fn a_version_base_should_be_the_titles_trimmed_start(
            title in prop_oneof![
                "\\PC{0,40}",
                prop::collection::vec(
                    prop::sample::select(vec![
                        "Vip", " remix", "(", ")", "[", "]", " - ", "feat. ", "Sped Up",
                        " Mix", "a", " ", "é", "瞬", "+", "original ", "Live",
                    ]),
                    0..12,
                )
                .prop_map(|parts| parts.concat()),
            ],
        ) {
            if let Some(base) = version_of(&title) {
                prop_assert!(!base.is_empty());
                prop_assert_eq!(base, base.trim());
                prop_assert!(title.trim_start().starts_with(base), "{base:?} of {title:?}");
                prop_assert!(base.len() < title.trim().len());
                prop_assert!(speed_version_of(&title).is_none_or(|b| b == base));
            }
        }

        /// A song's title with a version named after it, in any case, in brackets, after
        /// " - " or (the bare ones) at the end, gives the title back; without one, or with a
        /// remaster, edit or guest, none.
        #[test]
        fn a_named_version_should_give_the_title_back_and_others_none(
            base in prop::collection::vec(plain_word(), 1..4).prop_map(|w| w.join(" ")),
            other in plain_word(),
            any in prop::sample::select(with_sped_up(&VERSION_WORDS)),
            bare in prop::sample::select(with_sped_up(&BARE_WORDS)),
            upper in prop::collection::vec(any::<bool>(), 1..9),
            style in 0u8..6,
        ) {
            let (any, bare) = (cased(any, &upper), cased(bare, &upper));
            let title = match style {
                0 => format!("{base} ({any})"),
                1 => format!("{base} [{any}]"),
                2 => format!("{base} - {any}"),
                // An everyday version word after another names one only before "Version".
                3 if PLAIN_WORDS.contains(&any.to_lowercase().as_str()) => {
                    format!("{base} ({other} {any} Version)")
                }
                3 => format!("{base} ({other} {any})"),
                4 => format!("{base} {bare}"),
                _ => format!("{base} {bare} (feat. {other})"),
            };
            prop_assert_eq!(version_of(&title), Some(base.as_str()), "{:?}", title);
            prop_assert_eq!(version_of(&base), None);
            for kept in [" - Remastered 2011", " (Radio Edit)", " (Edit)", " (Version)"] {
                let kept = format!("{base}{kept}");
                prop_assert!(version_of(&kept).is_none(), "{}", kept);
            }
            let guested = format!("{base} (feat. {other})");
            prop_assert!(version_of(&guested).is_none());
        }

        #[test]
        fn removing_guests_should_keep_a_title_and_settle(
            title in r"[ a-zA-Zé瞬間ーカ()\[\].&-]{0,40}|(\PC{0,12}[(\[]\s?(feat|Ft|ft)[. ]\PC{0,12}[)\]]){1,3}",
        ) {
            let once = without_guests(&title);
            if !title.trim().is_empty() {
                prop_assert!(!once.is_empty());
            }
            prop_assert_eq!(without_guests(&once), once.clone());
            prop_assert!(once.len() <= title.len());
        }
    }
}
