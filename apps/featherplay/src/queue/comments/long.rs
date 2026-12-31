//! A long discussion for the offline player: hundreds of made-up comments in several
//! scripts, some of them long, with pictures and replies to ask for.
use super::{Read, State};
use featherplay_ytm::comments::{Comment, Cursor, Destination, Link, Page};

/// Sentences of one script, put together anew for each comment so that no two are alike.
const SCRIPTS: &[&[&str]] = &[
    &[
        "The bass comes in late and I wait for it every time.",
        "My neighbour hums this while watering the tomatoes.",
        "Somebody left a tambourine in the left channel.",
        "I put this on when the kettle is slow.",
        "The last chorus is a half step up, isn't it?",
        "Played it twice on the ferry and missed my stop.",
        "It sounds like a corridor with one window open.",
    ],
    &[
        "雨の日に窓を開けて聴いています。",
        "二番のギターがとても好きです。",
        "台所でいつも流れている曲。",
        "最後の和音で時計が止まる気がする。",
        "祖父の古いラジオを思い出しました。",
    ],
    &[
        "أسمعها كل صباح قبل أن يستيقظ البيت.",
        "صوت البيانو يشبه المطر على السقف.",
        "أعدتها ثلاث مرات في الطريق.",
        "المقطع الأخير أجمل من البداية.",
    ],
    &[
        "비 오는 날 버스에서 듣기 좋아요.",
        "두 번째 절의 드럼이 정말 조용해요.",
        "할머니 부엌이 생각나는 노래.",
        "마지막 음이 오래 남아요.",
    ],
    &[
        "Слушаю это в пустой электричке.",
        "Во втором куплете тихо скрипит стул.",
        "Мы танцевали под неё на кухне.",
        "Последняя нота висит, как лампа.",
    ],
    &[
        "यह गाना सुबह की चाय के साथ सबसे अच्छा लगता है।",
        "दूसरे अंतरे में बाँसुरी बहुत धीमी है।",
        "रसोई में यही धुन बजती रहती है।",
    ],
    &[
        "ฟังตอนฝนตกแล้วรู้สึกสงบมาก",
        "ชอบเสียงกีตาร์ท่อนที่สอง",
        "เปิดเพลงนี้ในครัวทุกเช้า",
    ],
    &[
        "אני שומע את זה בכל בוקר ליד החלון.",
        "הגיטרה השנייה שקטה מאוד.",
        "השיר הזה מזכיר לי מטבח קטן.",
    ],
];
const NAMES: &[&str] = &[
    "@papertrain",
    "@tinharbour",
    "@moss.and.co",
    "@quietlamp",
    "@青い切符",
    "@ورق_وقطار",
    "@종이기차",
    "@лампа",
    "@northkettle",
    "@two-spoons",
];
const WHEN: &[&str] = &[
    "yesterday",
    "2 days ago",
    "3 weeks ago",
    "5 months ago (edited)",
    "2 years ago",
];

fn one(n: usize) -> Comment {
    // Every other one is in Latin letters, the rest take turns.
    let script = if n.is_multiple_of(2) {
        0
    } else {
        1 + n / 2 % (SCRIPTS.len() - 1)
    };
    let lines = SCRIPTS[script];
    let count = match n % 9 {
        4 => 9,
        7 => 4,
        k => 1 + k % 3,
    };
    let mut text: Vec<_> = (0..count)
        .map(|i| lines[(n * 3 + i * 2 + n / 7) % lines.len()])
        .collect();
    let mark = format!("{}:{:02}", 1 + n % 3, n % 60);
    let mut links = vec![];
    if n.is_multiple_of(5) {
        text.insert(0, &mark);
        links.push(Link {
            range: 0..mark.len(),
            to: Destination::Seek(1000 * (60 * (1 + n as u64 % 3) + n as u64 % 60)),
        });
    }
    let mut text = text.join(if n % 9 == 4 { "\n" } else { " " });
    text.push_str(&format!(" {n}"));
    if n % 4 == 1 {
        text.push_str(" 🎶🌧️");
    }
    Comment {
        id: format!("long-{n}"),
        author: format!("{}{n}", NAMES[n % NAMES.len()]),
        avatar: (n % 6 != 5).then(|| format!("made-up-{}", n % 90)),
        when: WHEN[n % WHEN.len()].into(),
        likes: if n.is_multiple_of(3) {
            String::new()
        } else {
            (n * 7 % 900).to_string()
        },
        heart: n % 23 == 3,
        text,
        links,
        ..Comment::default()
    }
}

fn page(rows: Vec<Comment>, more: Option<u8>) -> Page {
    let mut page = Page {
        count: "4,812 comments".into(),
        sorts: [0, 1].map(|n| Some(Cursor::fixture(n))),
        more: more.map(Cursor::fixture),
        rows,
        ..Page::default()
    };
    page.fixture_actions();
    page
}

/// Twenty comments, as the service sends them, every third with replies to ask for.
fn twenty(first: usize) -> Vec<Comment> {
    let one = |n| {
        let mut row = one(n);
        if n.is_multiple_of(3) {
            row.replies = "12".into();
            row.more = Some(Cursor::fixture(200));
        }
        row
    };
    (first..first + 20).map(one).collect()
}

/// Read on until `pages` of twenty are there. The next page is still to come.
pub(crate) fn fill(s: &mut State, pages: usize) {
    let t = s.queue.comments.thread.as_mut().expect("no discussion");
    t.page = Some(page(twenty(0), Some(10)));
    for _ in 1..pages {
        more(s);
    }
}

/// The answer to "Load more".
fn more(s: &mut State) {
    let t = s.queue.comments.thread.as_mut().expect("no discussion");
    let from = t.page.as_ref().unwrap().rows.len();
    let next = page(twenty(from), Some(10 + (from / 20) as u8 + 1));
    let at = t.cursor(&Read::Next).flatten();
    assert!(t.accept(&Read::Next, at, next).is_ok(), "page refused");
}

/// The next picture that somebody on screen waits for comes. Whether one did.
#[cfg(test)]
pub(crate) fn picture(s: &mut State, n: usize) -> bool {
    let tint = [53, 97, 31].map(|step| (n * step % 200) as u8);
    let bytes = [tint[0], tint[1], tint[2], 255].repeat(64 * 64);
    super::pictures::answer(s, rune::Pixels::from_rgba(64, 64, bytes))
}

#[cfg(test)]
pub(crate) fn waits(s: &State) -> bool {
    s.queue
        .comments
        .thread
        .as_ref()
        .is_some_and(|t| t.pictures.waits())
}
