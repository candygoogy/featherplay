//! The words by themselves, for pictures and for the tests:
//! `--page words-SONG-LOOK-MS`, where the look is `both` or `alone`, then any of
//! `-paused`, `-reduced`, `-plain`, `-full`, `-ro`, `-tr` and `-turn` (to the other look
//! after a second).
use std::rc::Rc;
use std::time::Duration;

use featherplay_lyrics::{Line, Part, tap::Timing};
use rune::{App, AppSpec, Cx, El, Tx, el};

use super::{Body, Host, Inks, Page, Place, Stage, Words};
use crate::song::ground::Ground;
use crate::song::measure::{self, Measures, Room};
use crate::ui::{self, Theme, look::Look, motion::Motion};
use featherplay_store::LyricsSize;

pub(crate) struct Preview {
    pub page: Page,
    pub theme: Theme,
    pub size: [f32; 2],
    pub alone: bool,
    /// In full screen.
    pub full: bool,
    pub drive: Motion,
    pub reduced: bool,
    pub extras: [bool; 2],
    pub letters: LyricsSize,
    pub running: bool,
    pub seen: bool,
    /// The song's place at the frame clock's `since`.
    pub position: f64,
    pub since: f64,
    pub polls: usize,
    turn: Option<f64>,
    /// The song to show. Its letters are measured, so the fonts come first.
    pub words: Option<(String, bool)>,
}

impl Preview {
    pub fn now(&self, clock: f64) -> f64 {
        self.position
            + if self.running {
                (clock - self.since) * 1000.
            } else {
                0.
            }
    }

    pub fn place(&self) -> Place {
        self.measures().words
    }

    pub fn measures(&self) -> Measures {
        let look = if self.alone {
            measure::Look::Alone
        } else {
            measure::Look::Both
        };
        let room = Room {
            window: self.size,
            look,
            letters: self.letters,
            full: self.full,
            timing: 0.,
            card: false,
        };
        Measures::new(room)
    }

    pub fn inks(&self) -> Inks {
        let look = Look::new(&self.theme);
        crate::song::inks(&Ground::new(None, &self.theme, &look), &self.theme, &look)
    }
}

fn poll(s: &mut Preview, _: f64, tx: &mut Tx) -> bool {
    s.polls += 1;
    if let Some((song, plain)) = s.words.take() {
        s.page.show(body(&song, plain));
    }
    let clock = tx.clock();
    if s.turn.is_some_and(|at| clock >= at) {
        s.turn = None;
        s.alone = !s.alone;
    }
    if let Some(at) = s.turn {
        tx.wake_at(at);
    }
    s.drive.step(s.alone, (&*tx).into());
    if s.drive.moving() {
        tx.wake_at(clock);
    }
    let inks = s.inks();
    let stage = Stage {
        inks: &inks,
        place: s.place(),
        drive: s.drive,
        open: None,
        due: 0.,
        side: 1.,
        reduced: s.reduced,
        raised: 0.,
        over: None,
        pair: s.alone && s.full,
        effects: true,
        romanized: s.extras[0],
        translated: s.extras[1],
        seen: s.seen,
        position_ms: s.now(clock),
        running: s.running,
        playing: s.running,
        speed: 1.,
        act: crate::lyrics::Act::Seek,
    };
    s.page.poll(&stage, tx)
}

fn view(s: &Preview, _: &mut Cx<Preview>) -> El {
    let host = Host {
        page: |s: &mut Preview| &mut s.page,
        press: |s, _, ms, tx| {
            (s.position, s.since) = (ms, tx.clock());
            s.page.follow();
        },
        hold: |_, _, _| {},
        key: |_, _, _| false,
        retry: |s, _| s.page.show(Body::Looking("retry".into())),
        menu: |_, _| {},
        copy: |_, _| {},
        scroll: ui::plain_scroll,
    };
    let root = el().w_full().h_full().fill(Look::new(&s.theme).ground);
    ui::motion::still(root.child(s.page.view(&Look::new(&s.theme), host, &|_| {
        rune::text("Lyrics from LRCLIB")
    })))
}

pub(crate) fn state(name: &str, dark: bool, size: [f32; 2]) -> Result<Preview, String> {
    let mut words = name.split('-');
    let mut next = || words.next().ok_or("Expected words-SONG-LOOK-MS");
    let (song, place, at) = (next()?, next()?, next()?);
    let options: Vec<_> = words.collect();
    let on = |name| options.contains(&name);
    let alone = place == "alone";
    let mut drive = Motion::default();
    drive.jump(alone);
    let settings = featherplay_store::Settings::default();
    Ok(Preview {
        page: Page::default(),
        words: Some((song.to_owned(), on("plain"))),
        theme: Theme::new(&settings, dark),
        size,
        alone,
        full: on("full"),
        drive,
        reduced: on("reduced"),
        extras: [on("ro"), on("tr")],
        letters: LyricsSize::Medium,
        running: !on("paused"),
        seen: true,
        position: at.parse().map_err(|_| "Expected milliseconds")?,
        since: 0.,
        polls: 0,
        turn: on("turn").then_some(1.),
    })
}

pub(crate) fn app(state: Preview) -> App<Preview> {
    let [w, h] = state.size;
    let spec = AppSpec {
        fonts: ui::FONTS,
        families: ui::FAMILIES,
        poll: Some(poll),
        ..AppSpec::without_init("featherplay", (w, h), view)
    };
    App::new(spec).with_state(state)
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn runtime(state: Preview) -> rune::Runtime<Preview> {
    let (dark, size) = (state.theme.dark, state.size);
    app(state).headless_runtime((size[0], size[1]), rune::Env::new(dark, 1.))
}

/// When a line starts, how long it is sung, and its words.
type Sung = (u64, u64, &'static str);

pub(crate) fn body(song: &str, plain: bool) -> Body {
    let (lines, extra): (Vec<Sung>, &[(&str, &str)]) = match song {
        "looking" => return Body::Looking(song.into()),
        "missing" => return Body::Missing(song.into(), "No lyrics for this song"),
        "failed" => return Body::Failed(song.into()),
        "outage" => return Body::Down(song.into()),
        "blue" => (BLUE.to_vec(), &[]),
        "moss" => (MOSS.to_vec(), &[]),
        "quick" => (quick(), &[]),
        "harbour" => (HARBOUR.to_vec(), HARBOUR_EXTRA),
        "rain" => (RAIN.to_vec(), RAIN_EXTRA),
        "sea" => (SEA.to_vec(), SEA_EXTRA),
        _ => return Body::Missing(song.into(), "No lyrics for this song"),
    };
    let ms = Duration::from_millis;
    if plain {
        let lines: Vec<_> = lines.iter().map(|l| shown(l.2)).collect();
        return Body::Words(Rc::new(Words::plain(song, &lines).with_foot(true)));
    }
    let (lines, parts): (Vec<_>, Vec<_>) = lines
        .iter()
        .map(|&(at, long, text)| {
            let line = Line {
                start: ms(at),
                text: shown(text),
            };
            (line, parts(at, long, text))
        })
        .unzip();
    let given =
        |f: fn(&(&str, &str)) -> String| -> Vec<_> { extra.iter().map(|e| Some(f(e))).collect() };
    let words = Words::new(song, &lines, &parts, Timing::default(), None)
        .with_added(&given(|e| e.0.into()), &given(|e| e.1.into()))
        .with_foot(true);
    Body::Words(Rc::new(words))
}

/// Without the marks for syllables and held notes.
fn shown(text: &str) -> String {
    let words = text.split(' ').map(|word| {
        let word = word.split('|').map(|s| s.split('~').next().unwrap_or(s));
        word.collect::<String>()
    });
    words.collect::<Vec<_>>().join(" ")
}

/// Times worked out from the letters: `riv|er` is sung in two pieces and
/// `slow~2600` held for 2.6 s.
pub(crate) fn parts(at: u64, long: u64, text: &str) -> Vec<Part> {
    let cjk = text.chars().any(super::breaks::is_cjk);
    let mut list: Vec<(String, bool, f64, f64)> = Vec::new();
    if cjk {
        list.extend(text.chars().map(|c| (c.to_string(), false, 2., 0.)));
    } else {
        for (n, word) in text.split(' ').enumerate() {
            for (i, piece) in word.split('|').enumerate() {
                let (piece, held) = piece.split_once('~').unwrap_or((piece, "0"));
                let weight = piece.chars().count() as f64 + if i > 0 { 0.4 } else { 1.6 };
                list.push((
                    piece.into(),
                    n > 0 && i == 0,
                    weight,
                    held.parse().unwrap_or(0.),
                ));
            }
        }
    }
    let free = long as f64 - list.iter().map(|p| p.3).sum::<f64>();
    let sum: f64 = list.iter().filter(|p| p.3 == 0.).map(|p| p.2).sum();
    let mut from = at as f64;
    let part = |(text, spaced, weight, held): (String, bool, f64, f64)| {
        let start = from;
        from += if held > 0. { held } else { free * weight / sum };
        Part {
            start: Duration::from_secs_f64(start / 1000.),
            end: Duration::from_secs_f64(from / 1000.),
            text,
            spaced,
        }
    };
    list.into_iter().map(part).collect()
}

const BLUE: &[Sung] = &[
    (21_300, 2_900, "The tiptoes on the bedroom floor"),
    (24_210, 5_600, "These quiet eyes are spinning in the dark"),
    (31_870, 2_580, "The secret wish that none will know"),
    (34_450, 5_575, "She keeps it locked up in her pale heart"),
    (42_770, 5_200, "Wait for it, it’s tired and it’s true"),
    (53_330, 5_000, "Wait for it, it’s all she ever knew"),
    (64_070, 2_900, "She dreams in blue"),
    (74_600, 2_900, "She dreams in blue"),
    (82_770, 5_000, "Wait for it, it’s all she ever knew"),
    (109_450, 2_480, "The background hum of city streets"),
    (111_930, 5_700, "And whispers from the neighbors intertwine"),
];
const MOSS: &[Sung] = &[
    (13_000, 3_300, "Slow~2600"),
    (18_200, 6_000, "the riv|er goes slow~3400"),
    (
        26_000,
        9_000,
        "over the stones it has known~2800 for a hundred years",
    ),
    (36_500, 7_600, "and I~900 let~700 go~4200"),
    (46_000, 3_900, "Slow~3200"),
    (52_000, 7_500, "as the moss on the gar|den wall~3600"),
];
const HARBOUR: &[Sung] = &[
    (9_000, 5_200, "港の灯りが揺れている"),
    (16_000, 5_200, "濡れた道に赤い文字"),
    (23_500, 5_200, "君の声が聞こえたら"),
    (30_000, 5_200, "船はもう出ていった"),
    (38_000, 5_200, "朝までここにいるよ"),
    (45_000, 5_200, "青い夜を数えて"),
];
const HARBOUR_EXTRA: &[(&str, &str)] = &[
    (
        "Minato no akari ga yurete iru",
        "The harbour lights are swaying",
    ),
    ("Nureta michi ni akai moji", "Red letters on the wet road"),
    ("Kimi no koe ga kikoetara", "If I could hear your voice"),
    ("Fune wa mō dete itta", "The boat has already gone"),
    ("Asa made koko ni iru yo", "I’ll be here until the morning"),
    ("Aoi yoru o kazoete", "Counting the blue nights"),
];
const RAIN: &[Sung] = &[
    (8_000, 4_300, "창밖에 비가 내리고"),
    (13_500, 4_300, "너의 노래를 듣고 있어"),
    (19_000, 4_300, "오늘 밤은 길고 조용해"),
    (25_000, 4_300, "불을 끄고 이 노래가 끝날 때까지 여기 있을게"),
];
const RAIN_EXTRA: &[(&str, &str)] = &[
    (
        "Changbakke biga naerigo",
        "Rain is falling outside the window",
    ),
    ("Neoui noraereul deutgo isseo", "I’m listening to your song"),
    ("Oneul bameun gilgo joyonghae", "Tonight is long and quiet"),
    (
        "Bureul kkeugo i noraega kkeutnal ttaekkaji yeogi isseulge",
        "I’ll turn off the light and stay here until this song ends",
    ),
];
const SEA: &[Sung] = &[
    (8_000, 4_600, "البحر هادئ هذا المساء"),
    (14_000, 4_600, "والقمر يمشي معي"),
    (19_500, 4_600, "أسمع صوتك من بعيد"),
    (25_500, 4_600, "وأنتظر حتى يعود الضوء إلى نافذتنا القديمة"),
];
const SEA_EXTRA: &[(&str, &str)] = &[
    (
        "al-baḥr hādiʾ hādhā l-masāʾ",
        "The sea is calm this evening",
    ),
    ("wa-l-qamar yamshī maʿī", "And the moon walks with me"),
    (
        "asmaʿu ṣawtaka min baʿīd",
        "I hear your voice from far away",
    ),
    (
        "wa-antaẓiru ḥattā yaʿūda ḍ-ḍawʾ ilā nāfidhatinā l-qadīma",
        "And I wait until the light comes back to our old window",
    ),
];

/// Lines half a second to a second apart.
fn quick() -> Vec<Sung> {
    let lines = [
        (1_900, "Count the sleepers, count the sparks"),
        (620, "Copper wire"),
        (1_000, "Copper wire"),
        (2_100, "Running through the railway yard after dark"),
        (540, "Hold it higher"),
        (960, "Hold it higher"),
        (1_500, "Every little signal says go"),
        (500, "Go"),
        (760, "Go"),
        (1_500, "Every window lit in a row"),
        (2_300, "I got a pocket full of keys and none of them fit"),
        (560, "I got a match"),
        (640, "I got a map"),
        (2_000, "I got a minute and I’m using all of it"),
        (600, "Turn it over"),
        (900, "Turn it over"),
        (900, "Say it slower"),
        (500, "No"),
        (2_400, "Say it like you mean it when the levels go low"),
    ];
    let mut at = 6_000;
    let line = |(gap, text): (u64, &'static str)| {
        let start = at;
        at += gap;
        (start, gap.min(380 + text.len() as u64 * 48), text)
    };
    lines.into_iter().map(line).collect()
}
