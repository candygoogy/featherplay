use super::*;
use crate::{Lyrics, lrc, lrclib::Record};
use proptest::prelude::*;

fn edition(text: &str) -> (Vec<Line>, Option<Companion>) {
    let record = Record {
        synced_lyrics: Some(text.into()),
        ..Record::default()
    };
    let (Lyrics::Synced(lines), companion) = record.with_companion().unwrap() else {
        panic!("lost the clock");
    };
    assert_eq!(
        record.first_line().as_deref(),
        lines
            .iter()
            .map(|l| l.text.as_str())
            .find(|t| !t.is_empty())
    );
    (lines, companion)
}

#[test]
fn ordinary_readings_leave_unproven_answers_on_their_own_lines() {
    let pairs = [
        ("ちょっと歩く", "Chotto aruku"),
        ("コーヒーを飲む", "Koohii wo nomu"),
        ("Coffee を飲む", "Coffee wo nomu"),
        ("ピンクのファイル", "Pinku no fairu"),
        ("しんぶんを読む", "Shimbun wo yomu"),
        ("きょうのきっぷ", "Kyō no kippu"),
        ("時々かく", "Tokidoki kaku"),
        ("中から出る", "Naka kara deru"),
        ("箱の中かな", "Hako no naka kana"),
        ("3つのケース", "3 tsu no keesu"),
        ("밥을 먹어요", "Babeul meogeoyo"),
        ("책을 읽어요", "Chaegeul ilgeoyo"),
        ("집에 있어요", "Jibe isseoyo"),
        ("물을 마셔요", "Mureul masyeoyo"),
        ("문을 닫아요", "Muneul dadayo"),
        ("길을 걸어요", "Gireul georeoyo"),
        ("먹어", "Meogeo"),
        ("수업이 끝나요", "Sueobi kkeunnayo"),
        ("사과를 잘라요", "Sagwareul jallayo"),
    ];
    let mut song = pairs.to_vec();
    song.extend([
        ("Coffee を飲む", "Tea wo nomu"),
        ("3つのケース", "4 tsu no keesu"),
        ("蓝色包裹", "Lan se bao guo"),
        ("おう", "Oh"),
        ("あ", "A"),
        ("今の紙", "I no go"),
    ]);
    check_timed(&song, pairs.len(), 0, false, 0);
    for spelling in ["kyou", "kyoo", "kyo", "kyō", "kyoh"] {
        let text = format!(
            "きょうは晴れ\n{spelling} wa hare\nかばん\nKaban\nたまご\nTamago\nさくら\nSakura"
        );
        let timed = text
            .lines()
            .enumerate()
            .map(|(i, s)| format!("[0:{}]{s}\n", i / 2))
            .collect::<String>();
        assert_eq!(edition(&timed).0.len(), 4, "{spelling}");
    }
}

#[test]
fn keep_english_interludes_and_gaps_in_a_song_with_paired_stamps() {
    let text = "[00:01]青い小包です\n[00:01]Aoi kozutsumi desu\n\
                [00:05]黄色い小包です\n[00:05]Kiiroi kozutsumi desu\n\
                [00:09]Parcel number eight\n[00:10]\n\
                [00:13]赤い小包です\n[00:13]Akai kozutsumi desu\n\
                [00:17]黒い小包です\n[00:17]Kuroi kozutsumi desu";
    let (lines, other) = edition(text);
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[2].text, "Parcel number eight");
    assert_eq!(lines[3].text, "");
    let other = other.unwrap();
    assert_eq!(&other.rows[2..4], &[None, None]);
    assert_eq!(other.rows[4].as_deref(), Some("Akai kozutsumi desu"));

    let mut word_provider = lines.clone();
    word_provider.remove(3);
    let aligned = other.for_lines(&lines, &word_provider).unwrap();
    assert_eq!(aligned.rows[3], other.rows[4]);
    word_provider[2].text.push('!');
    assert!(other.for_lines(&lines, &word_provider).is_none());
}

const READINGS: [(&str, &str); 4] = [
    ("かばん", "Kaban"),
    ("たまご", "Tamago"),
    ("さくら", "Sakura"),
    ("ひかり", "Hikari"),
];

#[test]
fn replies_stay_sung_even_after_four_proven_readings() {
    for &(calls, replies) in RESPONSES {
        let pairs = calls.into_iter().zip(replies);
        check_replies(&pairs.clone().collect::<Vec<_>>(), 0);
        for pair in pairs {
            let mut song = READINGS.to_vec();
            song.push(pair);
            check_replies(&song, READINGS.len());
        }
    }
}

fn check_replies(song: &[(&str, &str)], proven: usize) {
    for blocks in [false, true] {
        check_timed(song, proven, 0, blocks, 0);
    }
}

// Only the first proven pairs share a reading. The replies that follow
// keep their own text and time, even when an offset clamps both to zero.
fn check_timed(song: &[(&str, &str)], proven: usize, drift: u64, blocks: bool, offset: u64) {
    let mut timed = format!("[offset:{offset}]\n");
    let mut second = String::new();
    let mut lines = Vec::new();
    let mut readings = Vec::new();
    for (i, &(call, reply)) in song.iter().enumerate() {
        let at = i as u64 + 1;
        let start = at * 1000;
        let ms = if i < proven { 0 } else { drift };
        timed.push_str(&format!("[0:{at}.000]{call}\n"));
        let part = if blocks { &mut second } else { &mut timed };
        part.push_str(&format!("[0:{at}.{ms:03}]{reply}\n"));
        lines.push(Line {
            start: Duration::from_millis(start.saturating_sub(offset)),
            text: call.into(),
        });
        readings.push((i < proven).then(|| reply.to_owned()));
        if i >= proven {
            lines.push(Line {
                start: Duration::from_millis((start + ms).saturating_sub(offset)),
                text: reply.into(),
            });
            readings.push(None);
        }
    }
    // A missing stamp on a second pass prevents reuse of the readings.
    let expected = (proven > 0 && (!blocks || drift == 0)).then(|| Companion {
        rows: readings.into(),
    });
    assert_eq!(edition(&(timed + &second)), (lines, expected));
}

#[test]
fn rhyming_replies_without_a_shared_stamp_stay_sung() {
    let song = [
        ("消えた", "Mi poeta"),
        ("見えた", "Tu poeta"),
        ("燃えた", "Poeta"),
        ("増えた", "Un poeta"),
    ];
    let text = song.map(|(a, b)| format!("{a}\n{b}")).join("\n");
    let record = Record {
        plain_lyrics: Some(text.clone()),
        ..Record::default()
    };
    assert_eq!(record.with_companion(), Some((Lyrics::Plain(text), None)));
    for blocks in [false, true] {
        for drift in [1, 140, 250] {
            check_timed(&song, 0, drift, blocks, 0);
        }
        let mut mixed = READINGS.to_vec();
        mixed.push(("今なら", "Sayonara"));
        check_timed(&mixed, 4, 140, blocks, 0);
    }
}

#[test]
fn only_rounding_between_hundredths_and_thousandths_can_change_a_stamp() {
    for (a, b, kept) in [
        ("12", "124", 4),
        ("125", "13", 4),
        ("12", "125", 8),
        ("120", "121", 8),
    ] {
        let text: String = READINGS
            .iter()
            .enumerate()
            .map(|(i, (call, reply))| format!("[0:{i}.{a}]{call}\n[0:{i}.{b}]{reply}\n"))
            .collect();
        assert_eq!(edition(&text).0.len(), kept);
    }
}

#[test]
fn ambiguous_neighbours_keep_their_own_places() {
    for (first, second, ms) in [
        ("My paper parcel", "紙の小包", 0),
        ("紙の小包", "♪", 0),
        ("紙の小包", "XYZ", 100),
        ("紙の小包", "파란 소포", 0),
    ] {
        let text: String = (1..=6)
            .map(|i| format!("[0:{i}]{first}\n[0:{i}.{ms:03}]{second}\n"))
            .collect();
        let (lines, companion) = edition(&text);
        assert_eq!(lines.len(), 12);
        assert!(companion.is_none());
    }
}

#[test]
fn never_pair_one_verse_a_triplet_or_two_unrelated_halves() {
    let mut text = String::new();
    for i in 1..=8 {
        text.push_str(&format!("[0:{i}]かばん\n[0:{i}]Kaban\n[0:{i}]가방\n"));
    }
    assert_eq!(edition(&text).0.len(), 24);
    let repeated: String = (1..=8)
        .map(|i| format!("[0:{i}]かばん\n[0:{i}]Kaban\n"))
        .collect();
    assert_eq!(edition(&repeated).0.len(), 16);
    let text: String = (1..=8).map(|i| format!("[0:{i}]かばん\n")).collect();
    let changed = format!("{text}[0:9]A bag\n[0:10]가방\n");
    assert_eq!(edition(&changed).0.len(), 10);
    let other: String = (20..28).map(|i| format!("[0:{i}]Kaban\n")).collect();
    assert_eq!(edition(&(text + &other)).0.len(), 16);
    assert_eq!(edition("[0:1]黄色い\n[0:1]Yellow\n[0:3]黒い").0.len(), 3);
}

// A pair of parts can even be written one after the other on the same clock.
const RESPONSES: &[([&str; 4], [&str; 4])] = &[
    (
        ["君の声", "夢の中", "愛の歌", "夜の道"],
        [
            "Give me no more",
            "Take no more",
            "Make no more",
            "Go no more",
        ],
    ),
    (
        ["мост", "лист", "свет", "слово"],
        ["Mist", "Lost", "Save it", "Slave"],
    ),
    (["白色花"; 4], ["wǒ ài nǐ"; 4]),
    (["静かな風"; 4], ["Move your feet"; 4]),
    (["紙の機関車"; 4], ["My paper engine"; 4]),
    (["紙の機関車"; 4], ["Minha caixa de papel"; 4]),
    (
        ["紙の機関車"; 4],
        [
            "Para mi casa",
            "No sé qué pasa",
            "Para los dos",
            "Un día más",
        ],
    ),
    (
        ["紙の機関車"; 4],
        ["Que llueva", "Para mis amigos", "?? xpr", "My paper engine"],
    ),
    (["طرد أزرق"; 4], ["Tard azraq"; 4]),
    (["箱の中か"; 4], ["Hako no naka ka"; 4]),
    (["青い小包です"; 4], ["Аoi kozutsumi desu"; 4]),
    (["かばん"; 4], ["Kaban 1"; 4]),
    (["紙の箱の中"; 4], ["Kami no hako no naka"; 4]),
    (
        ["青い空", "赤い月", "遠い星", "白い雲"],
        ["Come on", "Dance on", "Ride on", "Shine on"],
    ),
    (
        ["파란 소포", "파란 우산", "파란 나무", "파란 책상"],
        ["Pass me by", "Pick it up", "Please go", "Play on"],
    ),
    (
        ["小鸟", "小山", "小船", "小雨"],
        ["Go on", "See me", "No go", "One more"],
    ),
    (
        ["青い空", "赤い月", "遠い星", "白い雲"],
        ["Mon amie", "Une amie", "On aime", "Une rose"],
    ),
    (
        ["青い切手", "赤い切手", "青い切手", "赤い切手"],
        ["You go", "I go", "You go", "I go"],
    ),
    (
        ["扉を開けて", "箱を開けて", "扉を開けて", "箱を開けて"],
        [
            "You knock twice",
            "You call back",
            "You knock twice",
            "You call back",
        ],
    ),
    (
        ["青い切手", "赤い切手", "白い切手", "黒い切手"],
        ["Aoi kitte", "Akai kitte", "oh", "Kuroi kitte"],
    ),
    (
        ["青い切手", "赤い切手", "白い切手", "黒い切手"],
        ["la la"; 4],
    ),
    (["たまご", "たまご", "たまご", "たまご"], ["Kumori"; 4]),
    (["空を見"; 4], ["O O O"; 4]),
    (["星空"; 4], ["You fly high"; 4]),
    (["青い Sky"; 4], ["You fly high"; 4]),
    (
        ["青い空", "赤い月", "遠い星", "白い雲"],
        ["Here I go", "Here I ride", "Here I hide", "Here I run"],
    ),
    (
        ["青い首輪", "赤い首輪", "白い首輪", "黒い首輪"],
        ["Aoi kubiwa"; 4],
    ),
    (
        ["红猫纸", "蓝狗船", "绿河水", "黑火牛"],
        [
            "Día más allá",
            "Está aquí tú",
            "Verás café así",
            "Jardín césped salí",
        ],
    ),
];

fn rhyme() -> impl Strategy<Value = (&'static str, String)> {
    prop_oneof![
        prop::sample::select(vec!["make", "take", "see", "do"])
            .prop_map(|verb| ("夢でも", format!("{verb} a demo"))),
        (
            prop::sample::select(vec!["消えた", "見えた", "燃えた", "増えた"]),
            prop::sample::select(vec!["mi", "tu", "un", "su"])
        )
            .prop_map(|(call, word)| (call, format!("{word} poeta"))),
        (
            prop::sample::select(vec!["今なら", "君なら", "僕なら"]),
            "([kgsztdnhbpmr][aeiou]){1,4}"
        )
            .prop_map(|(call, syllables)| (call, format!("{syllables}nara"))),
    ]
}

#[test]
fn pronunciation_only_lights_a_piece_with_a_unique_boundary() {
    for (parts, reading, expected) in [
        (
            ["横", "に", "ある"],
            "Yoko ni aru",
            Some(["Yoko", "ni", "aru"]),
        ),
        (
            ["遠く", "の", "灯"],
            "Tōku no hi",
            Some(["Tōku", "no", "hi"]),
        ),
        (["누", "구", "야"], "nuguya", Some(["nu", "gu", "ya"])),
        (
            ["小", "明", "天"],
            "xiǎo míngtiān",
            Some(["xiǎo", "míng", "tiān"]),
        ),
        (["你", "是", "我"], "NǏSHÌWǑ", Some(["NǏ", "SHÌ", "WǑ"])),
        (["夜", "明け", "の"], "yoake no", Some(["yo", "ake", "no"])),
        (["毎", "日", "に"], "mainichi ni", None),
        (["お", "う", "い"], "Ōi", None),
        (["春", "の", "歌"], "Haru mo uta", None),
        (["소", "나", "기"], "sonagiyo", None),
        (["一", "二", "三"], "yī èr", None),
    ] {
        let got = pronunciation(&parts, reading).map(|ranges| {
            ranges
                .into_iter()
                .map(|r| reading[r].trim())
                .collect::<Vec<_>>()
        });
        assert_eq!(got, expected.map(Vec::from), "{reading}");
    }
}

proptest! {
    #[test]
    fn pronunciation_preserves_bytes_across_joined_and_spaced_readings(
        pieces in prop::collection::vec((0usize..4, any::<bool>()), 2..18),
    ) {
        let kana = ["な", "い", "に", "きょ"];
        let sounds = ["na", "i", "ni", "kyo"];
        let mut reading = String::new();
        let mut parts = Vec::new();
        let mut expect = Vec::new();
        for (i, gap) in pieces {
            let from = reading.len();
            if gap && from > 0 {
                reading.push(' ');
            }
            reading.push_str(sounds[i]);
            parts.push(kana[i]);
            expect.push(from..reading.len());
        }
        prop_assert_eq!(pronunciation(&parts, &reading), Some(expect));
    }
    #[test]
    fn one_changed_break_never_shifts_subsequent_readings(
        length in 10usize..70,
        missing in 0usize..70,
        keep_stamp in any::<bool>(),
    ) {
        let mut original = String::new();
        let mut added = String::new();
        let gap = missing % length;
        for i in 0..length {
            original.push_str(&format!("[0:{i}]白い自転車です {i}\n"));
            if i != gap {
                added.push_str(&format!("[0:{i}]Shiroi jitensha desu {i}\n"));
            } else if keep_stamp {
                added.push_str(&format!("[0:{i}]\n"));
            }
        }
        let sung = lrc::parse(&original);
        let (lines, other) = edition(&(original + &added));
        prop_assert_eq!(Some(lines), sung);
        prop_assert_eq!(other, None);
    }

    #[test]
    fn a_rhyme_with_its_own_time_is_sung(
        (call, answer) in rhyme(),
        drift in 1u64..=250,
        offset in 0u64..12000,
        blocks in any::<bool>(),
    ) {
        // The text alone would pass the pronunciation check.
        prop_assert!(japanese::Readings::default().agrees(call, &answer));
        let mut song = READINGS.to_vec();
        song.push((call, &answer));
        check_timed(&song, READINGS.len(), drift, blocks, offset);
    }

    /// Real changes of language, no matter how regular, do not imply a
    /// second clock. Even a large offset can't turn these into pairs.
    #[test]
    fn mixed_songs_are_unchanged(
        picks in prop::collection::vec(0usize..6, 8..80),
        offset in 0u64..90_000,
        drift in prop_oneof![Just(0u64), Just(140), Just(250), Just(251), 0u64..=500],
        which in 0..RESPONSES.len(),
        blocks in any::<bool>(),
        repeats in 1usize..=4,
    ) {
        let choices = ["青い小包", "Parcel number eight", "파란 소포", "蓝色包裹", "Синий пакет", "طرد أزرق"];
        let mut text = format!("[offset:{offset}]\n");
        let mut original = Vec::new();
        for (i, pick) in picks.into_iter().enumerate() {
            let word = choices[pick];
            text.push_str(&format!("[0:{i}]{word}\n"));
            let ms = (i as u64 * 1000).saturating_sub(offset);
            original.push(Line { start: Duration::from_millis(ms), text: word.into() });
        }
        prop_assert_eq!(edition(&text), (original, None));

        let (calls, replies) = RESPONSES[which];
        let song: Vec<_> = calls.into_iter().zip(replies).cycle().take(calls.len() * repeats).collect();
        check_timed(&song, 0, drift, blocks, offset);
    }
}
