//! Invented lines for offscreen pictures. The same song and clock with
//! "words original", "reading", "meaning", "scripts" (both), or "alone".
use super::{Line, Sheet, State, install, lookup, page};
use std::time::Duration;

const SAMPLE: &[(&str, &str, &str)] = &[
    ("切手は三角", "Kitte wa sankaku", "The stamp is a triangle"),
    (
        "ここは雲の郵便局",
        "Koko wa kumo no yūbinkyoku",
        "This is the cloud post office",
    ),
    (
        "机の上に青い箱",
        "Tsukue no ue ni aoi hako",
        "A blue box sits on the desk",
    ),
    (
        "中には小さな駅",
        "Naka ni wa chiisana eki",
        "Inside is a tiny station",
    ),
    (
        "紙の汽車が走る",
        "Kami no kisha ga hashiru",
        "A paper train rolls by",
    ),
    ("窓は丸い", "Mado wa marui", "The windows are round"),
    (
        "銀の切符を二枚",
        "Gin no kippu o nimai",
        "Two silver tickets",
    ),
    (
        "長い橋を渡って遠い岬の小さな灯台まで手紙を届けよう",
        "Nagai hashi o watatte tōi misaki no chiisana tōdai made tegami o todokeyō",
        "Let’s take the letter across the long bridge to the little lighthouse on the distant cape",
    ),
    (
        "الطرد فوق الطاولة",
        "Aṭ-ṭard fawqa aṭ-ṭāwila",
        "The parcel is on the table",
    ),
    (
        "هذه خريطة الميناء",
        "Hādhihi kharīṭat al-mīnāʾ",
        "Here is a map of the harbour",
    ),
    (
        "في الصندوق قطار من ورق",
        "Fī aṣ-ṣundūq qiṭār min waraq",
        "In the box is a paper train",
    ),
    (
        "له نوافذ مستديرة",
        "Lahu nawāfidh mustadīra",
        "It has round windows",
    ),
    (
        "تذكرتان من الفضة",
        "Tadhkiratān min al-fiḍḍa",
        "Two tickets made of silver",
    ),
    (
        "هنا مكتب بريد الغيوم",
        "Hunā maktab barīd al-ghuyūm",
        "This is the cloud post office",
    ),
];

/// The same lines again and again, numbered so that none is shaped twice: a song of `count`
/// lines, two seconds each, sung word by word, with a reading and a translation.
pub(super) fn long(s: &mut State, count: usize) {
    let mut sheet = Sheet::default();
    s.lyrics.renew();
    s.lyrics.cache.clear();
    let line = |i: usize| (SAMPLE[i % SAMPLE.len()], i + 1);
    for i in 0..count {
        let ((text, ..), n) = line(i);
        let start = i as u64 * 2_000;
        let text = format!("{text} {n}");
        sheet.words.push(page::preview::parts(start, 1900, &text));
        sheet.lines.push(Line {
            start: Duration::from_millis(start),
            text,
        });
    }
    s.settings.lyrics_romanization = true;
    s.settings.lyrics_translation = true;
    s.settings.lyrics_translation_target = "en".into();
    s.settings.lyrics_effects = true;
    install(s, sheet.into(), true);
    let say = |i: usize, latin: bool| {
        let ((_, reading, meaning), n) = line(i);
        Some(format!("{} {n}", if latin { reading } else { meaning }))
    };
    lookup::answer(s, None, |i| say(i, true));
    lookup::answer(s, Some("en"), |i| say(i, false));
}

pub(super) fn show(s: &mut State, kind: &str) {
    let mut sheet = Sheet::default();
    s.lyrics.renew();
    s.lyrics.cache.clear();
    s.position_ms = 17_600;
    if kind == "duplicate" {
        // Same clock twice, with a different break in the second pass.
        let mut file = String::new();
        for reading in [false, true] {
            for (i, &(text, latin, _)) in SAMPLE.iter().take(8).enumerate() {
                let words = match (reading, i) {
                    (false, _) => text,
                    (true, 2) => "",
                    (true, _) => latin,
                };
                file.push_str(&format!("[00:{}]{words}\n", i * 4));
            }
        }
        s.settings.lyrics_romanization = false;
        s.settings.lyrics_translation = false;
        sheet.lines = featherplay_lyrics::lrc::parse(&file).expect("sample has a clock");
        return install(s, sheet.into(), true);
    }
    for (i, &(text, _, _)) in SAMPLE.iter().enumerate() {
        let start = i as u64 * 4_000;
        sheet.lines.push(Line {
            start: Duration::from_millis(start),
            text: text.into(),
        });
        sheet.words.push(page::preview::parts(start, 3800, text));
    }
    s.settings.lyrics_romanization = !matches!(kind, "meaning" | "original");
    s.settings.lyrics_translation = !matches!(kind, "reading" | "original");
    s.settings.lyrics_translation_target = "en".into();
    s.settings.lyrics_effects = true;
    s.lyrics.karaoke = kind == "alone";
    install(s, sheet.into(), true);
    s.lyrics.extra.preview_pause = kind == "reading-paused";
    if kind.starts_with("reading-") {
        lookup::answer(s, Some("en"), |i| SAMPLE.get(i).map(|row| row.2.into()));
        lookup::preview_request(s, None, kind != "reading-wait");
    } else {
        lookup::answer(s, None, |i| SAMPLE.get(i).map(|row| row.1.into()));
        match kind {
            "translation-failed" => lookup::preview_request(s, Some("en"), true),
            "translation-same" => lookup::answer(s, Some("en"), |_| None),
            _ => lookup::answer(s, Some("en"), |i| SAMPLE.get(i).map(|row| row.2.into())),
        }
    }
}
