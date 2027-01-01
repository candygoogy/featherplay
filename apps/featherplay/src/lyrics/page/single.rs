//! One line of a song at a time, large, and the next one under it: the words of
//! the desktop lyrics. They stand in the middle and are counted from the foot,
//! which stays where it is while a longer line grows upwards.

use std::rc::Rc;
use std::time::Duration;

use featherplay_lyrics::{Line, Part, tap::Timing};
use rune::{Align, Color, Easing, El, Live, TextStyle, Tx, WakeKey, col, el, row, text};

use super::light;
use super::place::Rows;
use super::plan::{Stop, What};
use super::song::{self, Pause, Script, Words};
use super::word::{self, Run};
use crate::ui::font;
use crate::ui::motion::{Followers, Swell, Tick, speed};
use crate::ui::small::balanced;

pub(in crate::lyrics) const WAKE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"one-line"));
/// Around the words: above, below and at the sides.
const ABOVE: f32 = 14.;
const BELOW: f32 = 12.;
pub(crate) const SIDE: f32 = 24.;
const BETWEEN: f32 = 3.;
const NEXT: f32 = 30.;
const LEAD: f32 = 1.3;
/// A long line gets this much smaller before it takes a third row. So it stays
/// larger than any line in the next smaller of the listener's sizes.
const LEAST: f32 = 0.85;

/// In a shorter break the line stays: the window would only flicker.
const BREATH: f64 = 1_500.;
/// After a jump into a break the line before it is read for this long, but not
/// into the last moment before the next one.
const GRACE: f64 = 3_000.;
const READY: f64 = 1_200.;

/// The next line grows out of its place under the one that is sung.
const RISES: Easing = Easing::cubic(0.35, 0., 0.15, 1.);
const LEAVES: f32 = 10.;
/// What comes in the place of something waits for it to go, in seconds.
const CLEAR: f64 = 0.08;
const FOLLOWS: f64 = 0.14;

/// The narrowest window.
pub(crate) const NARROW: f32 = 320.;

/// The size of the line and of the next one, and how wide the window may be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sizes {
    pub line: f32,
    pub next: f32,
    pub most: f32,
    /// How wide it is without a song's lines.
    pub bare: f32,
}

impl Sizes {
    /// One width for a whole song: most lines fit into one row, and all of
    /// them while they are the next.
    pub(crate) fn width(&self, lines: &[Line]) -> f32 {
        let texts = || {
            lines
                .iter()
                .map(|l| l.text.trim())
                .filter(|t| !t.is_empty())
        };
        let mut long: Vec<f32> = texts()
            .map(|t| rune::text::advance(t, large(self.line, Script::of(t))))
            .collect();
        if long.is_empty() {
            return self.bare;
        }
        long.sort_by(f32::total_cmp);
        let next = texts()
            .map(|t| rune::text::advance(t, small(self.next, Script::of(t), 550.)))
            .fold(0., f32::max);
        let wide = long[long.len() * 65 / 100].max(next) + 2. * SIDE + 8.;
        ((wide / 8.).ceil() * 8.).clamp(NARROW, self.most)
    }

    #[cfg(not(feature = "probe"))]
    /// The height of a window with two rows, which few lines go over.
    pub(crate) fn height(&self) -> f32 {
        ABOVE + 2. * (self.line * LEAD).round() + BETWEEN + NEXT + BELOW
    }
}

fn large(size: f32, script: Script) -> TextStyle {
    song::face(size * script.size(true).0, true, script)
}

fn small(size: f32, script: Script, weight: f32) -> TextStyle {
    let size = size * script.size(true).0;
    let mut style = song::face(size, true, script).lh(size * 1.32);
    style.weight = weight;
    style
}

/// A song's lines, or two that say what there is instead.
pub(crate) struct Song {
    words: Words,
    said: Option<String>,
}

impl Song {
    /// How large the letters of a line are.
    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn size(&self, i: usize, sizes: &Sizes, width: f32) -> f32 {
        let shown = Shown {
            lead: What::Line(i),
            under: Under::None,
            pair: false,
        };
        Scene::new(self, shown, None, sizes, width).rows.size
    }

    /// `end` is how long the song is.
    pub(crate) fn new(
        lines: &[Line],
        parts: &[Vec<Part>],
        timing: Timing,
        end: Option<Duration>,
    ) -> Self {
        let mut words = Words::new("", lines, parts, timing, end);
        words.gaps = breaks(&words, lines, timing, end);
        Self { words, said: None }
    }

    pub(crate) fn with_added(mut self, latin: &[Option<String>], other: &[Option<String>]) -> Self {
        self.words = self.words.with_added(latin, other);
        self
    }

    pub(crate) fn told(line: &str, under: &str) -> Self {
        let line = Line {
            start: Duration::ZERO,
            text: line.into(),
        };
        Self {
            words: Words::new("", &[line], &[], Timing::default(), None),
            said: Some(under.into()),
        }
    }

    fn text(&self, lead: What) -> &str {
        match lead {
            What::Line(i) => &self.words.verses[i].words.text,
            What::Gap(_) => "",
        }
    }
}

/// Where nobody sings.
fn breaks(words: &Words, lines: &[Line], timing: Timing, end: Option<Duration>) -> Vec<Pause> {
    let ms = |t| timing.to_song(t).as_millis() as f64;
    let end = end.map(|end| end.as_secs_f64() * 1000.);
    let mut gaps = Vec::new();
    let mut add = |start: f64, end: f64, before: Option<usize>| {
        if end - start >= BREATH {
            gaps.push(Pause { start, end, before });
        }
    };
    if let Some(first) = words.verses.first() {
        add(0., first.start, Some(0));
    }
    // The strip also shows shorter, explicitly stamped breaks. Inferred
    // breaks must agree with the page, including a note held over a duet.
    let mut pauses = words.gaps.iter().filter(|p| p.before != Some(0)).peekable();
    for (n, verse) in words.verses.iter().enumerate() {
        let next = words.verses.get(n + 1);
        let before = next.map(|_| n + 1);
        let resume = next.map(|v| v.start).or(end);
        let inferred = pauses.next_if(|p| p.before == before).map(|p| p.start);
        let blank = lines
            .get(verse.line + 1)
            .filter(|line| line.text.trim().is_empty())
            .map(|line| ms(line.start));
        if let Some(start) = inferred.into_iter().chain(blank).reduce(f64::min) {
            add(start, resume.unwrap_or(f64::INFINITY), before);
        }
    }
    gaps
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Under {
    None,
    Line(usize),
    /// What the song itself can't say.
    Said,
    /// A word about the window.
    Note,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shown {
    lead: What,
    under: Under,
    /// The next line is sung together with this one, where it stands.
    pair: bool,
}

/// What is drawn, laid out for one width.
struct Scene {
    shown: Shown,
    said: [String; 2],
    rows: Rows,
    /// Keep the rows with this frame while it fades, even across a song change.
    added: [Option<(String, Rows)>; 2],
    script: Script,
    runs: Vec<Run>,
    rest: Vec<Live<f32>>,
    inks: Vec<Live<Color>>,
    /// Width and height of what is under the line.
    low: [f32; 2],
}

impl Scene {
    fn new(song: &Song, shown: Shown, note: Option<&str>, sizes: &Sizes, width: f32) -> Self {
        let inner = width - 2. * SIDE;
        let mut rows = Rows {
            size: sizes.line,
            height: (sizes.line * LEAD).round(),
            ..Rows::default()
        };
        let (mut script, mut runs, mut rest) = (Script::Latin, Vec::new(), Vec::new());
        if let What::Line(i) = shown.lead {
            let verse = &song.words.verses[i];
            script = verse.script;
            let mut size = sizes.line * script.size(true).0;
            let mut list = verse.words.rows(inner, size);
            let least = size * LEAST;
            while list.len() > 2 && size > least {
                size = (size - 1.).max(least);
                list = verse.words.rows(inner, size);
            }
            let style = song::face(size, true, script);
            let long = |row: &std::ops::Range<usize>| {
                rune::text::advance(&verse.words.text[row.clone()], style).ceil() + 1.
            };
            rows = Rows {
                y: 0.,
                size,
                height: (size * script.size(true).1.max(LEAD)).round(),
                wide: list.iter().map(long).collect(),
                list,
            };
            rest = rows.list.iter().map(|_| Live::new(1.)).collect();
            runs = word::light(
                i,
                (&verse.words.text, &verse.parts),
                &rows,
                style,
                &rest,
                script == Script::Right,
            );
        }
        let under = match shown.under {
            Under::None => "",
            Under::Line(i) => &song.words.verses[i].words.text,
            Under::Said => song.said.as_deref().unwrap_or_default(),
            Under::Note => note.unwrap_or_default(),
        };
        let added = if let What::Line(i) = shown.lead {
            let verse = &song.words.verses[i];
            let [ro, tr] = Rows::additions(verse, [true; 2], rows.size, inner, rows.end(), true);
            [
                verse.romanized.as_ref().zip(ro),
                verse.translated.as_ref().zip(tr),
            ]
            .map(|entry| entry.map(|(flow, rows)| (flow.text.clone(), rows)))
        } else {
            [None, None]
        };
        let mut low = [0., NEXT];
        if !under.is_empty() {
            let style = Self::under(song, shown.under, sizes);
            low[0] = balanced(under, style, inner);
            let (_, high) = rune::text::measure(under, &[], style, Some(low[0]));
            low[1] = high.ceil().max(NEXT);
        }
        Self {
            said: [song.text(shown.lead).to_owned(), under.to_owned()],
            shown,
            inks: rows.list.iter().map(|_| Live::new(Color::WHITE)).collect(),
            rows,
            added,
            script,
            runs,
            rest,
            low,
        }
    }

    fn under(song: &Song, under: Under, sizes: &Sizes) -> TextStyle {
        match under {
            Under::Line(i) => small(sizes.next, song.words.verses[i].script, 550.),
            _ => font(13., 400.).lh(18.),
        }
    }

    fn high(&self) -> f32 {
        ABOVE + self.lead() + BETWEEN + self.low[1] + BELOW
    }

    fn lead(&self) -> f32 {
        if let Some((_, rows)) = self.added.iter().flatten().next_back() {
            rows.end() + 8.
        } else {
            self.rows.height * self.rows.list.len().max(1) as f32
        }
    }

    /// How far the middle of the line and of what is under it are from the foot.
    fn middles(&self) -> [f32; 2] {
        let low = BELOW + self.low[1];
        [low + BETWEEN + self.lead() * 0.5, BELOW + self.low[1] * 0.5]
    }
}

/// Where everything is.
#[derive(Clone, Copy)]
struct At {
    /// How far the line is on its way up, and how much of it is seen.
    rise: f32,
    seen: f32,
    low: f32,
    gone: f32,
    pair: f32,
    /// The window's buttons lie where the next line was.
    tools: f32,
    dots: [f32; 3],
}

/// Something that comes a little later.
#[derive(Clone, Copy, Default)]
struct Late {
    due: f64,
    swell: Swell,
}

impl Late {
    fn again(&mut self, due: f64) {
        *self = Self {
            due,
            ..Self::default()
        };
    }

    fn there(&mut self) {
        self.swell.step(true, 1., Tick::NONE, false);
    }

    fn step(&mut self, pace: f32, now: f64, tx: &mut Tx) {
        if now >= self.due {
            self.swell.step(true, pace, (&*tx).into(), true);
        }
        if !self.swell.open() || self.swell.moving() {
            tx.wake_after(Duration::ZERO);
        }
    }
}

/// What is replaced, from where it was.
struct Gone {
    scene: Scene,
    from: At,
    /// How far it had come: down, and its size.
    way: [f32; 2],
    /// Whether the line goes, and what is under it.
    parts: [bool; 2],
    /// How far up it goes.
    up: f32,
}

/// The song's clock as the window has it, and what the words are drawn with.
pub(crate) struct Stage<'a> {
    pub song: &'a Rc<Song>,
    pub sizes: Sizes,
    pub width: f32,
    pub ms: f64,
    pub running: bool,
    pub speed: f64,
    pub reduced: bool,
    /// Said in the place of the next line.
    pub note: Option<&'a str>,
    /// How far the window's buttons are there.
    pub tools: f32,
    pub inks: [Color; 3],
}

#[derive(Default)]
pub(crate) struct Single {
    song: Option<Rc<Song>>,
    plan: Vec<Stop>,
    speed: f64,
    width: f32,
    sizes: Option<Sizes>,
    scene: Option<Scene>,
    gone: Option<Gone>,
    left: Swell,
    /// When the line set off, and how long it takes.
    rises: Option<(f64, f64)>,
    rise: f32,
    way: [f32; 2],
    seen: Late,
    low: Late,
    pair: Swell,
    tools: f32,
    dots: [f32; 3],
    /// Where the song and the clock were last.
    last: (f64, f64),
    running: bool,
    /// Up to here the line before a break stays.
    holds: f64,
    followers: Followers<At>,
}

impl Single {
    fn values(&self) -> At {
        At {
            rise: self.rise,
            seen: self.seen.swell.value(),
            low: self.low.swell.value(),
            gone: self.left.value(),
            pair: self.pair.value(),
            tools: self.tools,
            dots: self.dots,
        }
    }

    /// How high a window for these words is.
    pub(crate) fn high(&self) -> f32 {
        self.scene.as_ref().map_or(0., Scene::high)
    }

    /// And while the last ones are still seen.
    pub(crate) fn tall(&self) -> f32 {
        let gone = self.gone.as_ref().map_or(0., |gone| gone.scene.high());
        self.high().max(gone)
    }

    /// What is said at this time of the song.
    fn at(&self, song: &Song, ms: f64, running: bool, note: bool) -> Option<(Shown, usize)> {
        let now = ms / self.speed;
        let moves = |stop: &Stop| !stop.stay && stop.go <= now;
        let n = self.plan.iter().rposition(moves).unwrap_or(0);
        let mut lead = self.plan.get(n)?.what;
        if let What::Gap(_) = lead
            && (!running || ms < self.holds)
            && let Some(line) = self.line_before(n)
        {
            lead = line;
        }
        let after = &self.plan[n + 1..];
        let next = after.iter().find_map(|stop| match stop.what {
            What::Line(i) => Some(Under::Line(i)),
            What::Gap(_) => None,
        });
        let under = if note {
            Under::Note
        } else if song.said.is_some() {
            Under::Said
        } else {
            next.unwrap_or(Under::None)
        };
        let pair = after
            .first()
            .is_some_and(|s| s.stay && s.enter <= now && now < s.leave);
        let shown = Shown {
            lead,
            under,
            pair: pair && !note,
        };
        Some((shown, n))
    }

    fn line_before(&self, n: usize) -> Option<What> {
        let line = |stop: &Stop| matches!(stop.what, What::Line(_));
        self.plan[..n].iter().rfind(|s| line(s)).map(|s| s.what)
    }

    /// Whether a new song, a seek or Play after a pause has led into a break,
    /// and how long the line before it stays then.
    fn hold(&mut self, song: &Song, ms: f64) {
        self.holds = 0.;
        let now = ms / self.speed;
        let n = self.plan.iter().rposition(|s| !s.stay && s.go <= now);
        if let Some(What::Gap(gap)) = n.map(|n| self.plan[n].what) {
            self.holds = (ms + GRACE * self.speed).min(song.words.gaps[gap].end - READY);
        }
    }

    /// Follow the song. Whether another view is needed.
    pub(crate) fn poll(&mut self, stage: &Stage, tx: &mut Tx) -> bool {
        let now = tx.clock();
        let song = stage.song;
        let other = self.song.as_ref().is_none_or(|old| !Rc::ptr_eq(old, song));
        if other || self.speed != stage.speed {
            self.speed = stage.speed;
            self.plan = song.words.plan(stage.speed);
        }
        let (ms, at) = self.last;
        let ran = if self.running {
            (now - at) * 1000. * stage.speed
        } else {
            0.
        };
        let jumped = (stage.ms - ms - ran).abs() > 300.;
        self.last = (stage.ms, now);
        if other || jumped || stage.running && !self.running {
            self.hold(song, stage.ms);
        }
        self.running = stage.running;

        let resized = self.width != stage.width || self.sizes != Some(stage.sizes);
        (self.width, self.sizes) = (stage.width, Some(stage.sizes));
        let Some((shown, n)) = self.at(song, stage.ms, stage.running, stage.note.is_some()) else {
            self.song = Some(song.clone());
            return self.scene.take().is_some();
        };
        let mut dirty = false;
        let old = self.scene.as_ref().map(|scene| scene.shown);
        let noted = |scene: &Scene| {
            shown.under == Under::Note && stage.note != Some(scene.said[1].as_str())
        };
        let fits = |s: Shown| (s.lead, s.under) == (shown.lead, shown.under);
        if other
            || resized
            || old.is_none_or(|old| !fits(old))
            || self.scene.as_ref().is_some_and(noted)
        {
            let by = (self.plan[n].by - stage.ms / self.speed) / 1000.;
            self.change(stage, shown, other, jumped, by, now);
            dirty = true;
        } else if let Some(scene) = &mut self.scene
            && scene.shown.pair != shown.pair
        {
            scene.shown.pair = shown.pair;
            dirty = true;
        }
        self.song = Some(song.clone());

        dirty |= self.step(stage, shown, now, tx);
        self.followers.at(&self.values());
        dirty
    }

    fn change(
        &mut self,
        stage: &Stage,
        shown: Shown,
        other: bool,
        jumped: bool,
        by: f64,
        now: f64,
    ) {
        let scene = Scene::new(stage.song, shown, stage.note, &stage.sizes, stage.width);
        let from = self.values();
        let way = self.travelled(from.rise);
        let Some(old) = self.scene.replace(scene) else {
            self.settle();
            return;
        };
        let scene = self.scene.as_ref().expect("the one just put there");
        // A newly arrived reading changes the lead's height. Fade the old
        // group out at its old position while the strip grows under the new
        // one. A nudge alone keeps the same words.
        let lead = if other {
            old.said[0] != scene.said[0]
                || old
                    .added
                    .iter()
                    .zip(&scene.added)
                    .any(|(a, b)| a.as_ref().map(|(s, _)| s) != b.as_ref().map(|(s, _)| s))
        } else {
            old.shown.lead != shown.lead
        };
        let under = if other || shown.under == Under::Note {
            old.said[1] != scene.said[1]
        } else {
            old.shown.under != shown.under
        };
        if !lead && !under {
            return;
        }
        let same = |i| old.shown.under == Under::Line(i) && !old.shown.pair;
        let grows = matches!(shown.lead, What::Line(i) if same(i));
        // A line that wraps when it is large can't grow out of one row.
        let grows = lead && grows && !(other || jumped || stage.reduced);
        let grows = grows
            && scene.rows.list.len() == 1
            && stage.tools == 0.
            && scene.added.iter().all(Option::is_none);
        if lead {
            self.way = [0., 1.];
            self.rises = None;
            self.rise = 1.;
            if grows {
                let size = stage.sizes.next / stage.sizes.line;
                self.way = [scene.middles()[0] - old.middles()[1], size];
                self.rises = Some((now, by.clamp(0.2, 0.54)));
                self.rise = 0.;
                self.seen.there();
            } else {
                self.seen.again(now + CLEAR);
            }
        }
        if under {
            self.low.again(now + if lead { FOLLOWS } else { CLEAR });
        }
        self.pair = Swell::default();
        self.left = Swell::default();
        self.gone = Some(Gone {
            scene: old,
            from,
            way,
            parts: [lead, under && !grows],
            up: if stage.reduced { 0. } else { LEAVES },
        });
    }

    /// Everything is where it belongs.
    fn settle(&mut self) {
        self.rises = None;
        self.rise = 1.;
        self.way = [0., 1.];
        self.seen.there();
        self.low.there();
        self.gone = None;
    }

    /// How far down the line is on its way, and its size.
    fn travelled(&self, rise: f32) -> [f32; 2] {
        let [down, size] = self.way;
        [down * (1. - rise), size + (1. - size) * rise]
    }

    fn step(&mut self, stage: &Stage, shown: Shown, now: f64, tx: &mut Tx) -> bool {
        let mut dirty = false;
        if self.gone.is_some() {
            self.left.step(true, speed::CLOSE, (&*tx).into(), true);
            if self.left.open() && !self.left.moving() {
                self.gone = None;
                dirty = true;
            } else {
                tx.wake_after(Duration::ZERO);
            }
        }
        if let Some((from, over)) = self.rises {
            let k = ((now - from) / over).clamp(0., 1.) as f32;
            self.rise = RISES.eval(k);
            if k < 1. {
                tx.wake_after(Duration::ZERO);
            } else {
                (self.rise, self.rises) = (1., None);
            }
        }
        self.seen.step(speed::MARK, now, tx);
        self.low.step(speed::REVEAL, now, tx);
        if shown.pair || self.pair.open() || self.pair.moving() {
            self.pair.step(shown.pair, speed::MARK, (&*tx).into(), true);
            if self.pair.moving() {
                tx.wake_after(Duration::ZERO);
            }
        }
        self.tools = stage.tools;
        self.light(stage, shown, now, tx);
        dirty
    }

    /// The words that are sung, the dots, and when there is more to do.
    fn light(&mut self, stage: &Stage, shown: Shown, now: f64, tx: &mut Tx) {
        let ms = stage.ms;
        let [mut voice, ahead, _] = stage.inks;
        let mut next = f64::INFINITY;
        if stage.song.said.is_none()
            && let Some(stop) = self.plan.last()
        {
            let end = match stop.what {
                What::Line(_) => stop.leave,
                // A pause or a seek can keep the last verse in place of the dots.
                What::Gap(_) => stop.enter,
            } * stage.speed;
            if ms >= end {
                voice = ahead;
            } else {
                next = end;
            }
        }
        let gone = self.gone.as_ref().map(|gone| &gone.scene);
        for run in gone.into_iter().flat_map(|scene| &scene.runs) {
            run.step(ms, stage.reduced);
        }
        if let Some(scene) = &self.scene {
            let whole = match shown.lead {
                What::Line(i) => stage.song.words.verses[i].parts.is_empty(),
                What::Gap(_) => true,
            };
            for (r, ink) in scene.inks.iter().enumerate() {
                ink.set(match scene.runs.iter().find(|run| run.row == r) {
                    Some(run) if !whole => {
                        let (sweeps, _) = run.step(ms, stage.reduced);
                        if let Some(more) = sweeps {
                            next = next.min(ms + light(more / stage.speed) * stage.speed);
                        }
                        next = next.min(run.next(ms).unwrap_or(f64::INFINITY));
                        if run.done() { voice } else { ahead }
                    }
                    _ => ahead.mix(voice, self.rise),
                });
            }
        }
        if let What::Gap(gap) = shown.lead {
            let Pause { start, end, .. } = stage.song.words.gaps[gap];
            let third = (end - start) / 3.;
            let full = |n: usize| ((ms - start) / third - n as f64).clamp(0., 1.) as f32;
            self.dots = [0, 1, 2].map(|n| 0.34 + 0.66 * full(n));
            // As often as another shade can be seen.
            next = next.min(ms + (third / 80.).max(33.));
        }
        if !stage.running {
            tx.cancel_wake(WAKE);
            return;
        }
        let listened = ms / stage.speed;
        let starts = self
            .plan
            .iter()
            .map(|s| if s.stay { s.enter } else { s.go });
        let starts = starts
            .filter(|&at| at > listened)
            .map(|at| at * stage.speed);
        let holds = Some(self.holds).filter(|&at| at > ms);
        let next = starts.chain(holds).fold(next, f64::min);
        if next.is_finite() {
            tx.wake_at_key(WAKE, now + (next - ms).max(1.) / 1000. / stage.speed);
        } else {
            tx.cancel_wake(WAKE);
        }
    }

    /// The words, in a box as wide as the window and this high.
    pub(crate) fn view(&self, high: f32, inks: [Color; 3]) -> El {
        self.followers.clear();
        let mut all = el().absolute(0., 0.).size(self.width, high).inert();
        let (Some(scene), Some(song), Some(sizes)) = (&self.scene, &self.song, &self.sizes) else {
            return all;
        };
        let at = self.values();
        if let Some(gone) = &self.gone {
            let (from, [down, size], leaves) = (gone.from, gone.way, gone.up);
            if gone.parts[0] {
                let ink = self
                    .followers
                    .live(&at, move |at| from.seen * (1. - at.gone));
                let up = self
                    .followers
                    .live(&at, move |at| [0., down - leaves * at.gone]);
                let line = self.lead(&gone.scene, &from, high, inks);
                let line = line.live_scale(&Live::new(size)).live_offset(&up);
                all = all.child(line.live_opacity(&ink).a11y_hidden());
            }
            if gone.parts[1] {
                let ink = self
                    .followers
                    .live(&at, move |at| from.low * (1. - at.gone) * (1. - at.tools));
                // The other song's line can no longer be asked for its script.
                let style = match gone.scene.shown.under {
                    Under::Line(_) => small(sizes.next, Script::of(&gone.scene.said[1]), 550.),
                    other => Scene::under(song, other, sizes),
                };
                let text = self.under(&gone.scene, style, inks[2], high);
                all = all.child(text.live_opacity(&ink).a11y_hidden());
            }
        }
        let [down, size] = self.way;
        let seen = self.followers.live(&at, |at| at.seen);
        let grown = (self.followers).live(&at, move |at| size + (1. - size) * at.rise);
        let up = (self.followers).live(&at, move |at| [0., down * (1. - at.rise)]);
        let shown = scene
            .added
            .each_ref()
            .map(|row| row.as_ref().map(|(text, _)| text.as_str()));
        let label = super::line_name(&scene.said[0], shown);
        let line = self
            .lead(scene, &at, high, inks)
            .key("strip-line")
            .role("group")
            .label(if scene.said[0].is_empty() {
                featherplay_core::tr!("Instrumental")
            } else {
                label.as_str()
            })
            .live_scale(&grown)
            .live_offset(&up)
            .live_opacity(&seen);
        all = all.child(line);
        if scene.said[1].is_empty() {
            return all;
        }
        let style = Scene::under(song, scene.shown.under, sizes);
        let ink = (self.followers).live(&at, |at| at.low * (1. - at.tools) * (1. - at.pair));
        let under = self.under(scene, style, inks[2], high).key("strip-next");
        all = all.child(under.live_opacity(&ink));
        if let Under::Line(i) = scene.shown.under
            && (scene.shown.pair || self.pair.moving())
        {
            let script = song.words.verses[i].script;
            let mut style = small(sizes.next, script, 700.);
            let long = rune::text::advance(&scene.said[1], style);
            let room = self.width - 2. * SIDE;
            if long > room && scene.low[1] <= NEXT {
                // It keeps to its row.
                style = small(sizes.next * room / long * 0.995, script, 700.);
            }
            let ink = (self.followers).live(&at, |at| at.low * (1. - at.tools) * at.pair);
            let under = self.under(scene, style, inks[0], high);
            all = all.child(under.live_opacity(&ink).a11y_hidden());
        }
        all
    }

    fn lead(&self, scene: &Scene, at: &At, high: f32, inks: [Color; 3]) -> El {
        let tall = scene.lead();
        let top = high - scene.middles()[0] - tall * 0.5;
        let lead = el()
            .absolute(0., top)
            .size(self.width, tall)
            .origin(0.5, 0.5);
        if let What::Gap(_) = scene.shown.lead {
            let dots = (0..3).map(|n| {
                let ink = self.followers.live(at, move |at| at.dots[n]);
                el().size(9., 9.)
                    .radius(4.5)
                    .fill(inks[0])
                    .live_opacity(&ink)
            });
            return lead.child(row().w_full().h_full().center().gap(10.).children(dots));
        }
        let right = scene.script == Script::Right;
        let rows = &scene.rows;
        let style = song::face(rows.size, true, scene.script);
        let lines = rows.list.iter().enumerate().map(|(r, range)| {
            let size = [rows.wide[r], rows.height];
            let letters = word::row(&scene.said[0][range.clone()], style, size, right);
            let letters = letters.a11y_hidden();
            let own = letters
                .clone()
                .color(inks[1])
                .live_text_color(&scene.inks[r]);
            let line = el()
                .absolute((self.width - size[0]) / 2., rows.height * r as f32)
                .size(size[0], size[1]);
            if let Some(run) = scene.runs.iter().find(|run| run.row == r) {
                run.paint(line, own, letters, rows.height, [inks[0], inks[1]])
            } else {
                line.child(word::own(own, rows.size, size, right, Some(&scene.rest[r])))
            }
        });
        let mut lead = lead.children(lines);
        for (index, added) in scene.added.iter().enumerate() {
            let Some((value, rows)) = added else { continue };
            let style = if index == 0 {
                song::romanized(rows.size)
            } else {
                song::translated(rows.size)
            };
            let rtl = Script::of(value) == Script::Right;
            for (r, range) in rows.list.iter().enumerate() {
                let size = [rows.wide[r], rows.height];
                let line = word::row(&value[range.clone()], style, size, rtl)
                    .color(inks[index + 1])
                    .absolute((self.width - size[0]) / 2., rows.y + rows.height * r as f32)
                    .a11y_hidden();
                lead = lead.child(line);
            }
        }
        lead
    }

    fn under(&self, scene: &Scene, style: TextStyle, ink: Color, high: f32) -> El {
        let [wide, tall] = scene.low;
        // Bolder letters may take a little more room.
        let wide = (wide + 24.).min(self.width - 2. * SIDE);
        let words = text(&scene.said[1])
            .font(style)
            .color(ink)
            .align(Align::Center)
            .w(if tall > NEXT { scene.low[0] } else { wide });
        col()
            .absolute(0., high - BELOW - tall)
            .size(self.width, tall)
            .center()
            .child(words)
    }
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;

    fn line(sec: u64, text: &str) -> Line {
        Line {
            start: Duration::from_secs(sec),
            text: text.into(),
        }
    }

    fn part(from: u64, to: u64) -> Vec<Part> {
        vec![Part {
            start: Duration::from_secs(from),
            end: Duration::from_secs(to),
            text: "One".into(),
            spaced: false,
        }]
    }

    fn gaps(song: &Song) -> Vec<[f64; 2]> {
        let gaps = song.words.gaps.iter();
        gaps.map(|gap| [gap.start / 1000., gap.end / 1000.])
            .collect()
    }

    /// What stands there while the song plays, at this second.
    fn read(single: &Single, song: &Song, sec: f64, running: bool) -> (String, String) {
        let (shown, _) = single.at(song, sec * 1000., running, false).unwrap();
        let under = match shown.under {
            Under::Line(i) => song.text(What::Line(i)),
            _ => "",
        };
        (song.text(shown.lead).to_owned(), under.to_owned())
    }

    fn single(song: &Song) -> Single {
        Single {
            speed: 1.,
            plan: song.words.plan(1.),
            ..Single::default()
        }
    }

    #[test]
    fn dots_stand_where_nobody_sings_and_a_jump_there_shows_the_last_line_first() {
        let lines = [line(1, "One"), line(25, "Two")];
        let song = Song::new(&lines, &[], Timing::default(), None);
        assert_eq!(gaps(&song), [[7.8, 25.]]);
        let mut at = single(&song);
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(read(&at, &song, 7.7, true), pair("One", "Two"));
        assert_eq!(read(&at, &song, 7.8, true), pair("", "Two"));
        assert_eq!(read(&at, &song, 11., false), pair("One", "Two"), "paused");
        assert_eq!(read(&at, &song, 24.9, true), pair("Two", ""), "ahead");
        at.hold(&song, 11_000.);
        assert_eq!(at.holds, 14_000.);
        assert_eq!(read(&at, &song, 13.9, true), pair("One", "Two"));
        assert_eq!(read(&at, &song, 14., true), pair("", "Two"));
        at.hold(&song, 22_000.);
        assert_eq!(at.holds, 23_800., "not into the next line");
        at.hold(&song, 5_000.);
        assert_eq!(at.holds, 0.);
    }

    #[test]
    fn a_short_ending_turns_out_the_last_line_without_dots() {
        let lines = [line(10, "One"), line(20, "Two")];
        let song = Song::new(
            &lines,
            &[],
            Timing::default(),
            Some(Duration::from_secs(30)),
        );
        assert!(song.words.outro().is_none());
        let at = single(&song);
        assert!(at.plan.last().unwrap().leave <= 27000.);
    }

    #[test]
    fn a_short_reply_does_not_end_a_note_still_being_sung() {
        let lines = [0, 5, 30].map(|s| line(s, "One"));
        let parts = [part(0, 18), part(5, 7), part(30, 31)];
        let song = Song::new(&lines, &parts, Timing::default(), None);
        assert_eq!(gaps(&song), [[18.8, 30.]]);
    }

    #[test]
    fn breaks_follow_the_ends_of_words_blank_lines_and_a_nudge() {
        let lines = [0, 12, 24, 45].map(|sec| line(sec, "One"));
        let parts = [(0, 3), (12, 14), (24, 45), (45, 50)].map(|(a, b)| part(a, b));
        let end = Some(Duration::from_secs(65));
        let song = Song::new(&lines, &parts, Timing::default(), end);
        // Nine seconds of silence are none. A word without an end is guessed.
        assert_eq!(gaps(&song), [[14.8, 24.], [30.8, 45.], [50.8, 65.]]);

        let lines = [line(1, " One "), line(3, ""), line(4, "  "), line(6, "Two")];
        let song = Song::new(&lines, &[], Timing::default(), None);
        assert_eq!(gaps(&song), [[3., 6.]]);
        let song = Song::new(&lines, &[], Timing::shifted(1500), None);
        assert_eq!(gaps(&song), [[0., 2.5], [4.5, 7.5]]);
        assert_eq!(read(&single(&song), &song, 4.4, true).0, "One");
        assert_eq!(read(&single(&song), &song, 4.6, true).0, "");
        let short = [line(1, "One"), line(3, ""), line(4, "Two"), line(5, "")];
        let song = Song::new(&short, &[], Timing::default(), None);
        assert_eq!(gaps(&song), [[5., f64::INFINITY]], "too short to move for");
    }
}
