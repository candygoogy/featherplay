//! The next song's sleeve slides over the last one, from the side of the skip.
//! It sets off when its picture is there. What was on screen stays for a
//! moment, then an empty sleeve lies in its place until then.

use std::cell::{OnceCell, RefCell};
use std::time::Duration;

use featherplay_controller::controller::PlayerState;
use featherplay_core::model::Track;
use rune::{El, Live, Tx, WakeKey, el};

use crate::ui::motion::{Trail, speed};
use crate::ui::parts::cover::cover;
use crate::{State, art};

const WAKE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"bar-art "));
/// How long the last sleeve waits for the next one, and how long its colours do.
pub(crate) const BARE: f64 = 0.1;
const LONG: f64 = 2.;
/// How far the name begins from where it rests.
const NAME: f32 = 8.;
/// Two skips this close are one search. What is slow to read waits this long
/// after the last of them.
const QUICK: f64 = 0.26;
const RESTED: f64 = 0.14;

/// The sleeves of a change on their way, the last one on top. The lowest one
/// lies still. None of them when nothing moves.
#[derive(Default)]
pub(super) struct Sleeves {
    all: Vec<Sleeve>,
    count: u32,
    /// The picture of the song before, whose colours stay until the next has some.
    old: Option<String>,
    /// A pick only replaces a song on Home, never in the bar.
    home_only: bool,
    /// The song changed, or has no picture, and no poll has seen it yet.
    news: Option<News>,
    /// Since when the song's own picture is awaited.
    waits: Option<f64>,
}

#[derive(Clone, Copy, PartialEq)]
enum News {
    Next,
    Clear,
}

struct Sleeve {
    id: u32,
    /// The bar already shows the first song while it slides over a Home pick.
    from_pick: bool,
    /// None for an empty one.
    url: Option<String>,
    slip: Slip,
    light: OnceCell<Live<f32>>,
    marks: RefCell<Vec<Marks>>,
}

/// Where a sleeve and its picture are, for a cover of one size. Or, when
/// nothing may travel, how much of it is seen.
struct Marks {
    side: f32,
    sleeve: Live<[f32; 2]>,
    picture: Live<[f32; 2]>,
    seen: Live<f32>,
}

/// A sleeve on its way into its place, over the last one.
pub(crate) struct Slip {
    way: Trail,
    /// 1 from the right, -1 from the left, 0 where it lies.
    from: f32,
}

impl Slip {
    /// Without a side it is there at once.
    pub(crate) fn new(from: Option<f32>, now: f64) -> Self {
        let mut way = Trail::default();
        match from {
            None => way.jump(1.),
            Some(0.) => way.go(1., speed::MARK, now),
            Some(_) => way.go(1., speed::MOVE, now),
        }
        Self {
            way,
            from: from.unwrap_or(0.),
        }
    }

    pub(crate) fn step(&mut self, now: f64) {
        self.way.step(now);
    }

    pub(crate) fn moving(&self) -> bool {
        self.way.moving()
    }

    /// Where the sleeve is and the picture in it, as shares of its side, and
    /// how much of it is seen. `over` is the one that comes over it.
    pub(crate) fn at(&self, over: Option<&Self>) -> [f32; 3] {
        let left = (1. - self.way.value()) * self.from;
        let pushed = over.map_or(0., |over| over.way.value() * over.from);
        // The picture lags behind its sleeve, and gives way to the next one.
        let picture = left * -0.78 + pushed * -0.14;
        let seen = if self.from == 0. {
            self.way.value()
        } else {
            1.
        };
        [left, picture, seen]
    }
}

impl Sleeve {
    fn set(&self, marks: &Marks, over: Option<&Self>) {
        let [sleeve, picture, seen] = self.slip.at(over.map(|over| &over.slip));
        marks.sleeve.set([sleeve * marks.side, 0.]);
        marks.picture.set([picture * marks.side, 0.]);
        marks.seen.set(seen);
    }
}

impl Sleeves {
    fn push(&mut self, url: Option<String>, from: Option<f32>, now: f64) {
        self.count = self.count.wrapping_add(1);
        self.all.push(Sleeve {
            id: self.count,
            from_pick: self.home_only,
            url,
            slip: Slip::new(from, now),
            light: OnceCell::new(),
            marks: RefCell::default(),
        });
    }

    /// There is no song to show any more.
    pub(super) fn drop_all(&mut self) {
        *self = Self {
            count: self.count,
            news: Some(News::Clear),
            ..Self::default()
        };
    }

    /// Whether an empty one is on top.
    fn bare(&self) -> bool {
        self.all.last().is_some_and(|s| s.url.is_none())
    }

    /// Move on. Whether a sleeve is covered whole and can go.
    fn step(&mut self, now: f64) -> bool {
        for sleeve in &mut self.all {
            sleeve.slip.step(now);
            if let Some(light) = sleeve.light.get() {
                light.set(sleeve.slip.way.value());
            }
        }
        let whole = self.all.iter().rposition(|s| !s.slip.moving()).unwrap_or(0);
        self.all.drain(..whole);
        for (i, sleeve) in self.all.iter().enumerate() {
            for marks in &*sleeve.marks.borrow() {
                sleeve.set(marks, self.all.get(i + 1));
            }
        }
        whole > 0
    }

    fn moving(&self) -> bool {
        self.all.iter().any(|s| s.slip.moving())
    }
}

/// The way the names of the song arrive: at once, and then the last few points.
pub(crate) struct Names {
    way: Trail,
    /// The side the song came from.
    pub(crate) from: f32,
    /// A song came that no poll has seen, when the last one did, and when its
    /// words and colours may set off.
    fresh: bool,
    came: f64,
    pub(crate) due: f64,
    /// In the bar and on the page.
    pub(crate) at: [Live<[f32; 2]>; 2],
}

impl Default for Names {
    fn default() -> Self {
        let mut way = Trail::default();
        way.jump(1.);
        Self {
            way,
            from: 1.,
            fresh: false,
            came: f64::NEG_INFINITY,
            due: 0.,
            at: std::array::from_fn(|_| Live::new([0.; 2])),
        }
    }
}

/// From which side the next song comes: from the left when the one that played
/// is the next one again.
fn side(old: &PlayerState, new: &PlayerState) -> f32 {
    let id = |t: Option<&Track>| t.map(|t| t.id.clone());
    let ahead = id(old.upcoming.first()) == id(new.current.as_ref());
    if !ahead && id(new.upcoming.first()) == id(old.current.as_ref()) {
        -1.
    } else {
        1.
    }
}

fn sleeve<'a>(s: &'a State, track: Option<&'a Track>) -> Option<std::borrow::Cow<'a, str>> {
    match track {
        Some(track) => art::track_url(track),
        None => crate::home::cover_url(crate::home::pick_cover(s)?),
    }
}

pub(super) fn change(s: &mut State, new: &PlayerState) {
    let id = |p: &PlayerState| p.current.as_ref().map(|t| t.id.clone());
    if let Some(old) = s.player.as_deref()
        && id(old).is_some()
        && id(old) != id(new)
    {
        s.controls.names.from = side(old, new);
        s.controls.names.fresh = true;
    }
    let Some(next) = sleeve(s, new.current.as_ref()) else {
        s.controls.cover.drop_all();
        return;
    };
    // Several player events can arrive together. Keep the last sleeve the
    // user saw, skipping tracks which never made it to the screen.
    if s.controls.cover.news == Some(News::Next) || s.controls.cover.waits.is_some() {
        return;
    }
    if let Some(old) = sleeve(s, s.current())
        && old != next
        && art::dominant_for(s, &old).is_some()
    {
        let old = old.into_owned();
        let home_only = s.current().is_none() || new.current.is_none();
        let sleeves = &mut s.controls.cover;
        sleeves.home_only = home_only;
        if sleeves.all.is_empty() {
            sleeves.push(Some(old.clone()), None, 0.);
        }
        sleeves.old = Some(old);
        sleeves.news = Some(News::Next);
    }
}

/// Only the playing surface can borrow the previous sleeve. List rows
/// and integrations must always resolve their own song.
pub(crate) fn pending(s: &State) -> Option<&str> {
    let sleeves = &s.controls.cover;
    let waits = sleeves.news == Some(News::Next) || sleeves.waits.is_some();
    sleeves
        .old
        .as_deref()
        .filter(|_| waits && !sleeves.home_only)
}

/// Whether anyone sees the playing cover change.
pub(super) fn seen(s: &State) -> bool {
    super::visible(s) || !s.hidden && !crate::account::pending(s) && s.scene.song_there()
}

fn poll_names(s: &mut State, tx: &mut Tx) {
    let travel = seen(s) && !s.wheel.reduced.get();
    let now = tx.clock();
    let names = &mut s.controls.names;
    if std::mem::take(&mut names.fresh) {
        let quick = now - names.came < QUICK;
        names.came = now;
        names.due = if quick { now + RESTED } else { now };
        names.way.jump(if travel { 0. } else { 1. });
        names.way.go(1., speed::MOVE, now);
    } else if !names.way.moving() {
        return;
    }
    names.way.step(now);
    let left = (1. - names.way.value()) * names.from * NAME;
    for at in &names.at {
        at.set([left, 0.]);
    }
    if names.way.moving() {
        tx.wake_after(Duration::ZERO);
    }
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    poll_names(s, tx);
    let now = tx.clock();
    let news = s.controls.cover.news.take();
    if news == Some(News::Clear) {
        return clear(s, tx);
    }
    let Some(old) = s.controls.cover.old.as_deref() else {
        return false;
    };
    let Some(next) = sleeve(s, s.current()) else {
        return clear(s, tx);
    };
    let waits = news.is_some() || s.controls.cover.waits.is_some();
    let since = s.controls.cover.waits.unwrap_or(now);
    let ready = art::dominant_for(s, &next).is_some();
    if s.hidden
        || crate::account::pending(s)
        || (s.controls.cover.home_only && s.page != crate::Page::Home)
        || (ready && !s.controls.cover.home_only && !seen(s))
        || waits && (now >= since + LONG || next == old)
        || art::dominant_for(s, old).is_none()
        || art::failed(s, &next)
    {
        return clear(s, tx);
    }
    let from = if s.wheel.reduced.get() {
        0.
    } else if s.current().is_none() {
        -1.
    } else if s.controls.cover.home_only {
        1.
    } else {
        s.controls.names.from
    };
    let next = next.into_owned();
    let sleeves = &mut s.controls.cover;
    let mut dirty = news.is_some();
    if waits && ready {
        tx.cancel_wake(WAKE);
        sleeves.waits = None;
        sleeves.push(Some(next), Some(from), now);
        dirty = true;
    } else if waits {
        sleeves.waits = Some(since);
        if !sleeves.bare() && now >= since + BARE {
            // Only pictures slide. An empty sleeve comes where it lies.
            sleeves.push(None, Some(0.), now);
            dirty = true;
        }
        // A single deadline bounds a stalled request.
        tx.wake_at_key(WAKE, since + if sleeves.bare() { LONG } else { BARE });
    }
    dirty |= sleeves.step(now);
    if sleeves.moving() {
        tx.wake_after(Duration::ZERO);
    } else if sleeves.waits.is_none() {
        return clear(s, tx);
    }
    dirty
}

fn clear(s: &mut State, tx: &mut Tx) -> bool {
    let sleeves = &mut s.controls.cover;
    sleeves.all.clear();
    sleeves.home_only = false;
    (sleeves.old, sleeves.news, sleeves.waits) = (None, None, None);
    tx.cancel_wake(WAKE);
    true
}

/// The playing song's cover, with one edge over all the moving sleeves.
pub(crate) fn view(s: &State, track: Option<&Track>, side: f32, corner: f32) -> El {
    let tile = s.playing_cover(track, side, corner);
    let tile = if s.controls.cover.home_only {
        tile
    } else {
        // A skip may come while Home is still changing from the pick. Start
        // over the first song, already at rest everywhere else.
        let first = s.controls.cover.all.iter().rposition(|s| s.from_pick);
        stack(s, tile, side, corner, first)
    };
    let rim = el()
        .key("cover-edge")
        .absolute(0., 0.)
        .size(side, side)
        .radius(corner)
        .inert();
    tile.child(s.look.lift().rim(rim))
}

pub(crate) fn home_cover(s: &State, tile: El, side: f32) -> El {
    stack(s, tile, side, 0., None)
}

/// Stack the colours in sleeve order, including a skip interrupted by another.
/// A timed audio crossfade already owns the field.
pub(crate) fn home_fields(s: &State) -> impl Iterator<Item = (u32, &str, &Live<f32>)> {
    let moving = !s.theme.high_contrast && art::next_turn(s).is_none();
    s.controls
        .cover
        .all
        .iter()
        .filter(move |_| moving)
        .filter_map(|sleeve| {
            let url = sleeve.url.as_deref()?;
            let light = sleeve
                .light
                .get_or_init(|| Live::new(sleeve.slip.way.value()));
            Some((sleeve.id, url, light))
        })
}

fn stack(s: &State, mut tile: El, side: f32, corner: f32, first: Option<usize>) -> El {
    let sleeves = &s.controls.cover;
    let layer = || {
        el().absolute(0., 0.)
            .size(side, side)
            .radius(corner)
            .clip_rounded(corner)
    };
    // A change that no poll has seen yet shows what was there.
    if sleeves.all.len() <= 1 && !sleeves.bare() && !sleeves.home_only {
        return tile;
    }
    for (i, sleeve) in sleeves.all.iter().enumerate().skip(first.unwrap_or(0)) {
        let picture = if sleeve.from_pick
            && first.is_none()
            && let Some(pick) = crate::home::pick_cover(s)
            && crate::home::cover_url(pick).as_deref() == sleeve.url.as_deref()
        {
            crate::home::artwork(s, pick, side, Some(0.))
        } else {
            match &sleeve.url {
                Some(url) => s.image(Some(url), side),
                None => cover(&s.look, side, None),
            }
        };
        if first == Some(i) {
            tile = tile.child(layer().inert().child(picture.radius(corner)));
            continue;
        }
        let mut all = sleeve.marks.borrow_mut();
        let at = all.iter().position(|m| m.side == side);
        let at = at.unwrap_or_else(|| {
            all.push(Marks {
                side,
                sleeve: Live::new([0.; 2]),
                picture: Live::new([0.; 2]),
                seen: Live::new(1.),
            });
            all.len() - 1
        });
        let marks = &all[at];
        sleeve.set(marks, sleeves.all.get(i + 1));
        let moving = el()
            .key(format!("cover-{}", sleeve.id))
            .size(side, side)
            .radius(corner)
            .live_offset(&marks.sleeve)
            .live_opacity(&marks.seen)
            .child(layer().child(picture.radius(corner).live_offset(&marks.picture)));
        tile = tile.child(
            layer()
                .inert()
                .key(format!("cover-clip-{}", sleeve.id))
                .child(s.look.lift().cast(moving)),
        );
    }
    tile
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_sleeve_slides_in_from_the_skip_once_its_picture_is_there() {
    use std::time::Instant;

    use featherplay_controller::controller::UiEvent;
    use rune::{App, AppSpec, Env, Runtime, tooling::HeadlessScopeGuard};

    // Keep Rune's clock still until we deliver each worker result.
    fn deliver(rt: &mut Runtime<State>) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !art::perf_ready(&rt.state) {
            assert!(Instant::now() < deadline);
            std::thread::park_timeout(Duration::from_millis(2));
            rt.update(|s, _| {
                s.drain();
            });
            rt.frame(0.);
        }
    }

    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-queue", true).unwrap();
    let size = (56., 56.);
    let mut spec =
        AppSpec::without_init("test", size, |s: &State, _| view(s, s.current(), 56., 8.));
    spec.poll = Some(|s, _, tx| poll(s, tx));
    let mut rt = App::new(spec)
        .with_state(s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.check_live_only(false);
    rt.frame(0.);
    deliver(&mut rt);
    rt.state.settings.accent = featherplay_store::Accent::Cover;
    rt.state.update_theme();
    let before = rt.state.theme.accent;
    let field = art::current_field(&rt.state).unwrap().mean;
    let mut p = rt.state.player.clone().unwrap();
    let played = p.current.replace(p.upcoming[0].clone()).unwrap();
    rt.update(|s, _| s.event(UiEvent::Player(p.clone())));
    rt.frame(0.);
    let on_top = |rt: &Runtime<State>| {
        let id = rt.state.controls.cover.all.last()?.id;
        let (at, _) = rt.presented(&format!("cover-{id}"))?;
        Some(at[0])
    };
    // The last sleeve waits a moment, then an empty one lies in its place.
    rt.frame(0.09);
    assert!(!rt.state.controls.cover.bare());
    rt.frame(0.02);
    rt.frame(0.03);
    assert!(rt.state.controls.cover.bare());
    assert_eq!(on_top(&rt), Some(0.));
    rt.state.update_theme();
    assert_eq!(
        art::current_field(&rt.state).map(|f| f.mean),
        Some(field),
        "lost the backdrop while waiting"
    );
    assert_eq!(rt.state.theme.accent, before);
    deliver(&mut rt);
    rt.state.update_theme();
    assert!(art::current_field(&rt.state).is_some());
    let commits = rt.stats.commits;
    rt.frame(0.017);
    let first = on_top(&rt).unwrap();
    assert!(40. < first && first < 56., "{first}");
    rt.frame(0.05);
    let later = on_top(&rt).unwrap();
    assert!(0. < later && later < first * 0.6, "{later}");
    assert_eq!(rt.stats.commits, commits);

    // Back to the one that played before it has arrived: that one comes from
    // the other side, over what is there.
    let next = p.current.replace(played).unwrap();
    let ahead = std::iter::once(next).chain(p.upcoming.iter().cloned());
    p.upcoming = ahead.collect::<Vec<_>>().into();
    rt.update(|s, _| s.event(UiEvent::Player(p.clone())));
    rt.frame(0.);
    rt.frame(0.01);
    assert!(on_top(&rt).is_some_and(|x| x < 0.), "{:?}", on_top(&rt));
    assert!(rt.state.controls.cover.all.len() > 2);
    rt.frame(0.6);
    rt.frame(0.);
    assert!(rt.state.controls.cover.all.is_empty());
    assert!(rt.wake_deadline().is_none());

    p.current.as_mut().unwrap().thumbnail = Some("demo://missing-cover".into());
    rt.update(|s, _| s.event(UiEvent::Player(p)));
    rt.frame(0.);
    assert!(rt.state.controls.cover.waits.is_some());
    deliver(&mut rt);
    assert!(art::failed(&rt.state, "demo://missing-cover"));
    rt.state.update_theme();
    assert!(art::current_field(&rt.state).is_none());
    let neutral = if rt.state.theme.dark {
        0xe6e6e6
    } else {
        0x3a3a3a
    };
    assert_eq!(rt.state.theme.accent, rune::Color::srgb(neutral));
    assert!(rt.state.controls.cover.all.is_empty());
    assert!(rt.wake_deadline().is_none());
}
