//! The bar's two lines: the place in the song, and the volume.

use featherplay_controller::controller::Action;
use featherplay_core::model::TrackId;
use rune::{El, Key, KeyEvent, LiveRegion, LiveText, Mods, Tx, WakeKey, WheelEvent};

use super::bar::Places;
use super::volume;
use super::words::Whys;
use crate::State;
use crate::ui::motion::{Trail, speed};
use crate::ui::parts::slide::{self, Kind, Range, Shown, Slid, Slide};
use crate::ui::parts::{Can, Glyph, Inks, Say};
use crate::ui::size::Class;
use crate::ui::times::{length_ms, moment};

fn duration(s: &State) -> Option<u64> {
    let ms = s.current()?.duration?.as_millis();
    u64::try_from(ms).ok().filter(|&ms| ms > 0)
}

/// How long the song is, in figures.
pub(super) fn end(s: &State) -> String {
    length_ms(duration(s).unwrap_or(0))
}

/// Where the song is, or would be, updated between views by `poll`.
pub(super) fn clock(s: &State) -> Option<(&LiveText, String)> {
    s.current()?;
    let end = duration(s).unwrap_or(0);
    let at = shown(s, end);
    let now = moment(at);
    let live = s.controls.clock.get_or_init(|| LiveText::new(""));
    live.set(now.as_str());
    s.controls.second.set(Some(at / 1_000));
    Some((live, now))
}

/// A poll can come with every frame: the clock is written again only when its
/// second changes.
fn tick(s: &State) {
    let Some(live) = s.controls.clock.get().filter(|_| s.current().is_some()) else {
        return;
    };
    let at = shown(s, duration(s).unwrap_or(0));
    if s.controls.second.replace(Some(at / 1_000)) != Some(at / 1_000) {
        live.set(moment(at).as_str());
    }
}

fn shown(s: &State, end: u64) -> u64 {
    if end == 0 {
        s.position_ms
    } else if s.controls.seek.held() {
        place(s.controls.seek.at(), end)
    } else {
        s.position_ms.min(end)
    }
}

fn place(at: f32, end: u64) -> u64 {
    (f64::from(at) * end as f64).round() as u64
}

const WAKE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"bar-seek"));

/// What the line is on its way for.
#[derive(Default)]
pub(super) struct Run {
    song: Option<TrackId>,
    held: bool,
    lag: Trail,
    omega: f32,
}

impl Run {
    pub(super) fn moving(&self) -> bool {
        self.lag.moving()
    }
}

/// The line runs to where the next song is, and back from a drag that was
/// given up.
fn run(s: &mut State, tx: &Tx) {
    let now = tx.clock();
    let travels = super::visible(s) && !s.wheel.reduced.get();
    let id = s.current().map(|t| &t.id);
    let end = duration(s).unwrap_or(0);
    let at = if end > 0 {
        s.position_ms.min(end) as f32 / end as f32
    } else {
        0.
    };
    let c = &s.controls;
    let held = c.seek.held();
    let other = c.run.song.as_ref() != id;
    let starts = travels && !held && (c.run.held || other && c.run.song.is_some());
    let omega = if other { speed::MARK } else { speed::MOVE };
    let from = c.seek.drawn();
    let song = other.then(|| id.cloned());
    let c = &mut s.controls;
    if let Some(song) = song {
        c.run.song = song;
    }
    c.run.held = held;
    if starts {
        let by = from - at - c.run.lag.value();
        c.run.lag.push(by, now);
        c.run.omega = omega;
    } else if c.run.moving() {
        let omega = c.run.omega;
        if travels && !held {
            c.run.lag.go(0., omega, now);
        } else {
            c.run.lag.jump(0.);
        }
        c.run.lag.step(now);
    } else {
        return;
    }
    c.seek.lags(c.run.lag.value());
    if !held {
        let width = c.seek.width();
        set_seek(s, at, width);
    }
}

/// Between views only the clock and the line move on.
pub(super) fn poll(s: &mut State, tx: &mut Tx, clock_due: Option<f64>) {
    run(s, tx);
    if super::visible(s) {
        tick(s);
    }
    // A step can fall just before a second or a lyric cue. Keep the first
    // deadline and let its poll decide the next one, even without a line.
    let step = next_step(s, tx);
    s.controls.seek_due = step;
    match (clock_due, step) {
        (Some(a), Some(b)) => tx.wake_at_key(WAKE, a.min(b)),
        (Some(at), None) | (None, Some(at)) => tx.wake_at_key(WAKE, at),
        (None, None) => tx.cancel_wake(WAKE),
    }
}

fn next_step(s: &State, tx: &Tx) -> Option<f64> {
    let end = duration(s);
    let playing = s.player.as_deref().filter(|p| {
        p.playing
            && p.audible
            && !p.loading
            && p.live().is_none()
            && super::visible(s)
            && !s.controls.seek.held()
    });
    let ms = s.position_ms;
    let (Some(p), Some(end)) = (playing, end.filter(|end| ms < *end)) else {
        return None;
    };
    let now = tx.clock();
    let width = s.controls.seek.width();
    // A covered window still samples the line with the clock each second.
    if !tx.window_visible() {
        if width > 0. {
            set_seek(s, ms as f32 / end as f32, width);
        }
        return None;
    }
    // A poll can precede the very first layout of the line.
    let wait = if width > 0. {
        let pixels = width * tx.scale();
        slide::next_step(ms as f64, end as f64, pixels, f64::from(p.speed))
    } else {
        1. / 30.
    };
    let mut due = now + wait;
    if let Some(armed) = s
        .controls
        .seek_due
        .filter(|due| now + slide::NEAR / 1_000. < *due)
    {
        // Other input and the visualizer may poll faster. Never push the
        // pending step back, even when the minimum interval applies.
        due = due.min(armed);
    } else if width > 0. {
        let at = ms as f32 / end as f32;
        set_seek(s, at, width);
    }
    Some(due)
}

/// The clock runs on while the line is held. Only letting go changes playback,
/// and a change of song takes the line out of the hand.
fn seek_slid(s: &mut State, slid: Slid, _: &mut Tx) {
    match slid {
        Slid::Grab => {
            // A crossfade still shows the last song. The player is in the next
            // one already, so that is the one to seek in.
            s.meet();
            s.controls.scrub = super::playing(s);
        }
        Slid::To(_) => {}
        Slid::Cancel => s.controls.scrub = None,
        Slid::Release(at) => {
            let dragged = s.controls.scrub.take().is_some();
            if let Some(end) = duration(s) {
                let width = s.controls.seek.width();
                let silence = slide::silence(&s.controls.silences, width, at);
                let at = silence.filter(|_| dragged).unwrap_or(at);
                s.seek(place(at, end).min(end));
            }
        }
        Slid::Step(steps) => s.seek_by(i64::from(steps) * 5_000),
        Slid::End(end) => s.seek(if end { State::END } else { 0 }),
    }
}

/// Up and Down are the volume here too, and Shift takes smaller steps.
fn seek_key(s: &mut State, event: &KeyEvent, _: &mut Tx) -> bool {
    let up = event.mods.is_empty();
    let small = event.mods == Mods::SHIFT;
    match event.key {
        Key::Up if up => step(s, 1),
        Key::Down if up => step(s, -1),
        Key::Left if small => s.seek_by(-1_000),
        Key::Right if small => s.seek_by(1_000),
        _ => return false,
    }
    true
}

fn set_seek(s: &State, at: f32, width: f32) {
    let c = &s.controls;
    let light = s.look.light;
    c.seek.set_seek(at, &c.silences, |drawn| {
        if !s.theme.themed || light.band.is_none() {
            return false;
        }
        let bar = Places::new(c.window.get()).width;
        let u = 0.5 + (drawn - 0.5) * width / bar;
        let bg = c.light.under_seek(u).unwrap_or(s.look.bar);
        crate::ui::contrast(light.ink, crate::ui::look::laid(bg, light.seek)) < 3.
    });
}

pub(super) fn seek(s: &State, inks: Inks, p: &Places, whys: &Whys, still: bool) -> El {
    let line = &s.controls.seek;
    let end = duration(s);
    let loading = s.player.as_deref().is_some_and(|p| p.loading);
    let can = match whys.skip() {
        Can::Yes if loading || end.is_none() => Can::Busy,
        can => can,
    };
    let end = end.unwrap_or(0);
    let ms = shown(s, end);
    let marks = &s.controls.silences;
    set_seek(
        s,
        if end > 0 { ms as f32 / end as f32 } else { 0. },
        p.line.1,
    );
    let inks = Inks {
        rail: s.look.light.seek,
        ..inks
    };
    let kind = if p.class == Class::Narrow {
        Kind::Edge
    } else {
        Kind::Seek
    };
    // What a press here would lead to, which in a crossfade is a place in the
    // song that comes.
    let landing = if line.held() {
        end
    } else {
        s.landing().unwrap_or(end)
    };
    let tip = line.pointer().filter(|_| landing > 0).map(|at| {
        let mut more = String::new();
        if kind == Kind::Edge {
            more = featherplay_core::tr!("of {}", length_ms(landing));
        }
        if slide::silence(marks, p.line.1, at).is_some() {
            if !more.is_empty() {
                more.push_str("  ");
            }
            more.push_str(&s.tr("Silence"));
        }
        (moment(place(at, landing)), more)
    });
    let said = if end == 0 {
        moment(ms)
    } else {
        featherplay_core::tr!("{} of {}", moment(ms), length_ms(end))
    };
    let look = tip.as_ref().map(|_| s.look.tip(super::tone(s)));
    slide::slide(
        look.as_ref().unwrap_or(&s.look),
        inks,
        kind,
        Say::new("seek", &s.tr("Seek")).can(can),
        p.line.1,
        Range {
            now: ms.min(end) as f64 / 1000.,
            end: (end as f64 / 1000.).max(1.),
            step: 5.,
            said: &said,
        },
        line,
        Shown {
            silences: marks,
            tip: tip.as_ref().map(|(at, more)| (at.as_str(), more.as_str())),
            // A missing duration alone can last indefinitely, even while paused.
            still: still || (end == 0 && !loading),
            ..Default::default()
        },
        |s: &mut State| &mut s.controls.seek,
        seek_slid,
    )
    .on_key(seek_key)
}

/// Takes what is held out of the hand, and leaves it as it was.
pub(super) fn let_go(s: &mut State) -> bool {
    let seek = s.controls.seek.let_go();
    s.controls.scrub = None;
    let bar = s.controls.volume.let_go() | s.controls.volume_popup.let_go();
    let menu = s.controls.more_volume.let_go();
    if bar || menu {
        restore(s);
    }
    seek || bar || menu
}

pub(super) fn level(s: &State) -> f32 {
    s.player
        .as_ref()
        .map_or(s.settings.volume, |p| p.volume)
        .clamp(0., 1.)
}

fn set(s: &mut State, value: f32, save: bool) {
    s.wheel.stop_volume();
    let value = value.clamp(0., 1.);
    // Saving what the wheel has set is no change.
    if (value - level(s)).abs() > 1e-6 {
        s.controls.volume_popup.changed();
    }
    if s.send(Action::SetVolume {
        value,
        save,
        asked: 0,
    }) && save
    {
        // A release, mute or accessible value replaces a pending wheel save.
        s.controls.volume_hint = VolumeHint::Off;
    }
}

fn stepped(value: f32, step: u8, steps: i32) -> f32 {
    let grid = f32::from(step.max(1)) / 100.;
    let at = value / grid;
    let from = if steps > 0 {
        (at + 0.01).floor()
    } else {
        (at - 0.01).ceil()
    };
    ((from + steps as f32) * grid).clamp(0., 1.)
}

pub(crate) fn step(s: &mut State, steps: i32) {
    go(s, s.settings.volume_step, steps);
}

/// By this many percent, whatever the listener's own step is.
pub(super) fn by(s: &mut State, points: i32) {
    if points.abs() == 1 {
        go(s, 1, points);
    } else {
        let value = (level(s) + points as f32 / 100.).clamp(0., 1.);
        change(s, value);
    }
}

fn go(s: &mut State, grid: u8, steps: i32) {
    if steps != 0 {
        let value = stepped(level(s), grid, steps);
        change(s, value);
    }
}

/// Off by Mute, rather than turned down to nothing.
pub(super) fn muted(s: &State) -> bool {
    level(s) <= 0. && s.controls.silenced
}

/// The level, or the one that comes back after a mute.
pub(super) fn kept(s: &State) -> f32 {
    match s.controls.unmuted {
        Some(level) if muted(s) => level,
        _ => level(s),
    }
}

/// The level to show, and whether it is off. It is where the wheel leads, at
/// once, and while it is muted the one that comes back.
pub(crate) fn shows(s: &State) -> (f32, bool) {
    let left = s.wheel.volume_left() * f32::from(s.settings.volume_step) / 100.;
    let to = (level(s) + left).clamp(0., 1.);
    match to {
        _ if to > 0. => (to, false),
        _ if muted(s) => (kept(s), true),
        _ => (0., true),
    }
}

fn change(s: &mut State, value: f32) {
    s.controls.silenced &= value <= 0.;
    s.controls.volume_popup.changed();
    if s.send(Action::SetVolume {
        value,
        save: false,
        asked: 0,
    }) {
        s.controls.volume_hint = VolumeHint::Pending;
    }
}

pub(super) fn wheel(s: &mut State, outside: bool, e: WheelEvent, tx: &mut Tx) -> bool {
    if s.hidden
        || s.controls.panel.is_some()
        || s.controls.volume_drag.is_some()
        || e.cancelled
        || e.momentum
    {
        return false;
    }
    let turned = crate::wheel::volume(s, outside, e, tx);
    if turned {
        s.controls.volume_popup.changed();
    }
    turned
}

pub(crate) fn wheel_step(s: &mut State, ticks: f32) {
    // The glide supplies fractions of a notch, so never snap to a grid.
    let value = (level(s) + ticks * f32::from(s.settings.volume_step) / 100.).clamp(0., 1.);
    change(s, value);
}

/// The level before a drag, and whether it was off by Mute.
pub(super) type Before = (f32, bool);

fn before(s: &State) -> Before {
    (level(s), s.controls.silenced)
}

/// Back to where a drag began. A change by the wheel before it is kept.
fn back(s: &mut State, before: Option<Before>) {
    if let Some((original, silenced)) = before {
        let save = s.controls.volume_hint.unsaved();
        set(s, original, save);
        s.controls.silenced = silenced;
    }
}

fn restore(s: &mut State) {
    let before = s.controls.volume_drag.take();
    back(s, before);
}

/// What a hand did to a volume slider, or to the button as one.
pub(super) fn slid(s: &mut State, slid: Slid, tx: &mut Tx) {
    if matches!(slid, Slid::To(_) | Slid::Release(_) | Slid::End(_)) {
        // What the hand sets to nothing is not muted.
        s.controls.silenced = false;
    }
    match slid {
        Slid::Grab => s.controls.volume_drag = Some(before(s)),
        Slid::To(at) => set(s, at, false),
        Slid::Release(at) => {
            set(s, at, true);
            if s.controls.volume_drag.take().is_some() {
                s.controls.volume_hint = VolumeHint::Until(tx.clock() + 0.4);
            }
        }
        Slid::Cancel => {
            restore(s);
            s.controls.volume_hint = VolumeHint::Until(tx.clock() + 0.4);
        }
        Slid::Step(steps) => step(s, steps),
        Slid::End(end) => {
            set(s, if end { 1. } else { 0. }, true);
            s.controls.volume_popup.changed();
            s.controls.volume_hint = VolumeHint::Until(tx.clock() + volume::RESTS);
        }
    }
}

#[derive(Default)]
pub(super) enum VolumeHint {
    #[default]
    Off,
    Pending,
    SaveAt(f64),
    Until(f64),
}

impl VolumeHint {
    fn unsaved(&self) -> bool {
        matches!(self, Self::Pending | Self::SaveAt(_))
    }
}

// Hiding or closing can suspend the window clock. Don't persist a drag preview.
pub(crate) fn flush_volume(s: &mut State) {
    let save = s.controls.volume_hint.unsaved();
    if s.controls.volume_drag.is_some() {
        restore(s);
    } else if save {
        let current = level(s);
        set(s, current, true);
    }
    s.controls.volume_hint = VolumeHint::Off;
}

pub(super) fn poll_hint(s: &mut State, tx: &mut Tx) -> bool {
    const HINT: WakeKey = WakeKey::new(u64::from_be_bytes(*b"bar-hint"));
    let now = tx.clock();
    if s.hidden {
        flush_volume(s);
    } else if s.controls.volume_drag.is_none() {
        // Rune polls after input in the same frame. Use a single wake for
        // the save, then the remaining half second of the value's hold.
        if matches!(s.controls.volume_hint, VolumeHint::Pending) {
            s.controls.volume_hint = VolumeHint::SaveAt(now + 1.);
        }
        if let VolumeHint::SaveAt(at) = s.controls.volume_hint
            && now >= at
        {
            let current = level(s);
            set(s, current, true);
            s.controls.volume_hint = VolumeHint::Until(at + 0.5);
        }
    }
    let mut dirty = false;
    let wake = match s.controls.volume_hint {
        _ if s.controls.volume_drag.is_some() => None,
        VolumeHint::SaveAt(at) => Some(at),
        VolumeHint::Until(end) if now < end => Some(end),
        VolumeHint::Until(_) => {
            s.controls.volume_hint = VolumeHint::Off;
            // One value for a reader, once the changes stop. The slider that
            // has the focus tells its own.
            if !matches!(tx.focused(), Some("volume" | "more-volume")) {
                tx.announce(volume::said(s), LiveRegion::Polite);
            }
            tx.animated();
            dirty = true;
            None
        }
        _ => None,
    };
    if s.controls.volume_wake != wake {
        s.controls.volume_wake = wake;
        if let Some(at) = wake {
            tx.wake_at_key(HINT, at);
        } else {
            tx.cancel_wake(HINT);
        }
    }
    dirty
}

pub(super) fn volume_changing(s: &State) -> bool {
    s.controls.volume_drag.is_some() || !matches!(s.controls.volume_hint, VolumeHint::Off)
}

pub(super) fn percent(value: f32) -> String {
    format!("{} %", (value * 100.).round() as u8)
}

pub(super) fn mute_label(s: &State) -> (String, Glyph) {
    match level(s) {
        level if level <= 0. => (s.tr("Unmute"), Glyph::Muted),
        level if level < 0.5 => (s.tr("Mute"), Glyph::VolumeLow),
        _ => (s.tr("Mute"), Glyph::Volume),
    }
}

pub(super) fn mute(s: &mut State) {
    if s.controls.volume_drag.is_some() {
        return;
    }
    let current = level(s);
    if current > 0. {
        s.controls.unmuted = Some(current);
        set(s, 0., true);
        s.controls.silenced = true;
    } else {
        s.controls.silenced = false;
        let restore = s.controls.unmuted.take().unwrap_or(0.7);
        set(s, restore, true);
    }
    s.controls.volume_hint = VolumeHint::Until(s.clock + volume::RESTS);
}

/// What another window of the app does to the volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Turned {
    /// It is in the hand.
    Grab,
    /// It is dragged there.
    To(f32),
    /// It was let go there.
    Set(f32),
    /// It goes back to where a drag began.
    Cancel,
    /// So many of the listener's own steps, and so many points.
    Step(i32),
    By(i32),
    Mute,
}

pub(crate) fn turned(s: &mut State, turned: Turned) {
    match turned {
        Turned::Grab => {
            // The mini player stays open when the main window hides. Finish its
            // pending wheel save before a drag can replace the level with a preview.
            s.wheel.stop_volume();
            if s.controls.volume_hint.unsaved() {
                set(s, level(s), true);
            }
            s.controls.far_drag = Some(before(s));
        }
        Turned::To(at) | Turned::Set(at) => {
            let save = matches!(turned, Turned::Set(_));
            if save {
                s.controls.far_drag = None;
            }
            s.controls.silenced = false;
            set(s, at, save);
        }
        Turned::Cancel => {
            let before = s.controls.far_drag.take();
            back(s, before);
        }
        Turned::Step(steps) => step(s, steps),
        Turned::By(points) => by(s, points),
        Turned::Mute => mute(s),
    }
}

/// The one in the capsule and the one in More do the same, and each remembers
/// its own pointer and length. `cover` uncovers what is drawn of the first.
pub(super) fn volume(
    s: &State,
    inks: Inks,
    width: f32,
    key: &str,
    cover: Option<&dyn Fn(El) -> El>,
    still: bool,
) -> El {
    let value = level(s);
    let (kind, line, get): (_, _, fn(&mut State) -> &mut Slide) = if cover.is_none() {
        (Kind::Volume, &s.controls.more_volume, |s| {
            &mut s.controls.more_volume
        })
    } else {
        (Kind::Level, &s.controls.volume, |s| &mut s.controls.volume)
    };
    let muted = muted(s);
    let (hollow, at) = if kind == Kind::Level {
        (shows(s).1, s.controls.level.value())
    } else {
        (muted, kept(s))
    };
    line.set(at, &[]);
    let said = if muted { s.tr("Muted") } else { percent(value) };
    slide::slide(
        &s.look,
        inks,
        kind,
        Say::new(key, &volume::name(s)),
        width,
        Range {
            now: f64::from(value) * 100.,
            end: 100.,
            step: f64::from(s.settings.volume_step),
            said: &said,
        },
        line,
        Shown {
            still,
            muted: hollow,
            number: &volume::figure(s),
            cover,
            ..Default::default()
        },
        get,
        slid,
    )
    .on_key(volume::key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_steps_by_about_a_pixel_and_with_the_seconds() {
        let step = |ms, end, pixels, speed| {
            let wait = slide::next_step(ms, end, pixels, speed);
            (wait * 10_000.).round() / 10.
        };
        assert_eq!(step(100., 180_000., 600., 1.), 235.3);
        assert_eq!(step(100., 180_000., 600., 2.), 117.7);
        assert_eq!(step(100., 180_000., 900., 1.), 152.);
        // Never more than 30 in a second, at any speed.
        assert_eq!(step(100., 10_000., 900., 1.), 35.3);
        assert!(step(0., 10_000., 900., 4.) > 33.);
        // A timer that is early doesn't lead to a second one.
        assert_eq!(step(998., 180_000., 600., 1.), 337.3);
        // Every whole second is a step.
        for pixels in [40., 333., 600., 1_777.] {
            let mut at = 0.;
            while at < 999. {
                at += step(at, 215_000., pixels, 1.) - 2.;
            }
            assert!((at - 1_000.).abs() < 2., "{pixels}: {at}");
        }
    }

    /// The light of a song on its way comes and goes in the middle of the line.
    #[cfg(feature = "probe")]
    #[test]
    fn a_song_that_loads_lends_its_light_to_nothing_else() {
        use rune::{App, AppSpec, Env, MotionElement, tooling::HeadlessScopeGuard};

        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-home", true).unwrap();
        s.position_ms = 0;
        let size = (900., 100.);
        let spec = AppSpec::without_init("test", size, |s: &State, _| {
            let p = Places::new(900.);
            crate::ui::motion::still(seek(s, Inks::lit(&s.look), &p, &Whys::new(s), false))
        });
        let mut rt = App::new(spec)
            .with_state(s)
            .headless_runtime(size, Env::new(true, 1.));
        rt.frame(0.);
        for loads in [true, false, true, true, false] {
            rt.update(move |s, tx| {
                s.player.as_mut().unwrap().loading = loads;
                tx.animated();
            });
            for frame in 0..14 {
                rt.frame(1. / 120.);
                let mut all = Vec::new();
                rt.motion_elements(&mut all);
                // The line is one shape. Whatever else shows on it is that light.
                let seen = all.iter().find(|e| {
                    let path = rt.element_path(e.id).unwrap_or_default().0;
                    let light = loads && e.is(MotionElement::LOOP);
                    let shows = e.is(MotionElement::PAINTS) && e.opacity > 0.01;
                    path.contains("seek/") && shows && !light
                });
                let seen = seen.map(|e| (rt.element_path(e.id), e.rect, e.opacity));
                assert_eq!(seen, None, "loading {loads}, frame {frame}");
            }
        }
        rt.update(|s, _| {
            let player = s.player.as_mut().unwrap();
            player.playing = false;
            player.current.as_mut().unwrap().duration = None;
        });
        rt.frame(0.);
        let mut all = Vec::new();
        rt.motion_elements(&mut all);
        assert!(
            !all.iter().any(|e| e.is(MotionElement::LOOP)),
            "paused without a duration"
        );
    }

    #[cfg(feature = "probe")]
    #[test]
    fn progress_moves_between_clock_commits_and_stops_on_pause() {
        use rune::{App, AppSpec, Env, tooling::HeadlessScopeGuard};

        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("now-playing", true).unwrap();
        let p = s.player.as_mut().unwrap();
        p.playing = true;
        p.audible = true;
        p.loading = false;
        // Drive the seek line with Rune's virtual clock, independent of how
        // fast the null audio output and the test machine actually run.
        let size = (640., 100.);
        let mut spec = AppSpec::without_init("test", size, |s, _| {
            let p = Places::new(640.);
            seek(s, Inks::lit(&s.look), &p, &Whys::new(s), true)
        });
        spec.poll = Some(|s, _, tx| {
            s.position_ms = (tx.clock() * 1000.) as u64;
            poll(s, tx, None);
            false
        });
        let mut rt = App::new(spec)
            .with_state(s)
            .headless_runtime(size, Env::new(true, 1.5));
        rt.frame(0.);
        assert!(rt.find("seek").is_some());
        let line = |rt: &rune::Runtime<State>| rt.state.controls.seek.at();
        let start = line(&rt);
        let commits = rt.stats.commits;
        for _ in 0..12 {
            rt.frame(1. / 120.);
        }
        let advanced = line(&rt);
        assert_ne!(advanced, start);
        assert_eq!(rt.stats.commits, commits);
        assert!(rt.wake_deadline().is_some());
        rt.state.hidden = true;
        rt.frame(1.);
        assert_eq!(line(&rt), advanced);
        assert!(rt.wake_deadline().is_none());
        rt.state.hidden = false;
        rt.frame(0.);
        let resumed = line(&rt);
        assert_ne!(resumed, advanced);
        assert!(rt.wake_deadline().is_some());
        rt.state.player.as_mut().unwrap().playing = false;
        rt.frame(0.1);
        assert_eq!(line(&rt), resumed);
        assert!(rt.wake_deadline().is_none());
    }

    /// The line moves without a view, so its value is the last view's until one is built.
    #[cfg(feature = "probe")]
    #[test]
    fn a_screen_reader_that_connects_hears_the_time_that_shows() {
        use rune::{AccessibilityLink, App, AppSpec, Env, tooling::HeadlessScopeGuard};

        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("now-playing", true).unwrap();
        let p = s.player.as_mut().unwrap();
        (p.playing, p.audible, p.loading) = (true, true, false);
        p.current.as_mut().unwrap().duration = Some(std::time::Duration::from_secs(181));
        let size = (1100., 104.);
        let mut spec =
            AppSpec::without_init("test", size, |s, cx| crate::controls::bar(s, cx, None));
        spec.poll = Some(|s, _, tx| {
            s.position_ms = 53_000 + (tx.clock() * 1000.) as u64;
            poll(s, tx, None);
            false
        });
        let mut rt = App::new(spec)
            .with_state(s)
            .headless_runtime(size, Env::new(true, 1.));
        rt.frame(0.);
        rt.frame(79.);
        let mut link = AccessibilityLink::new();
        link.activate();
        // A window takes the request, draws and then answers.
        link.service(&mut rt, "test");
        rt.frame(0.);
        let tree = rt.accessibility_tree();
        let seek = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("seek"));
        let seek = &seek.unwrap().1;
        assert_eq!(seek.numeric_value(), Some(132.));
        assert!(
            seek.value().unwrap().starts_with("2:12"),
            "{:?}",
            seek.value()
        );
    }

    #[test]
    fn volume_steps_to_the_next_grid_line_in_either_direction() {
        for (start, grid, delta, expected) in [
            (0.37, 5, 1, 40),
            (0.37, 5, -1, 35),
            (0.4, 5, -1, 35),
            (0.99, 5, 2, 100),
            (0.01, 5, -2, 0),
            (0.372, 1, -1, 37),
            (0.372, 1, 1, 38),
            (0.37, 1, 1, 38),
            (0.37, 10, 1, 40),
            (0.4, 10, -1, 30),
            (0.97, 10, 1, 100),
            (0.04, 10, -1, 0),
        ] {
            let found = (stepped(start, grid, delta) * 100.).round() as i32;
            assert_eq!(found, expected, "{start}, {delta} of {grid} %");
        }
    }

    #[cfg(feature = "probe")]
    #[track_caller]
    fn expect_volume(
        actions: &mut tokio::sync::mpsc::UnboundedReceiver<Action>,
        expected: f32,
        saved: bool,
    ) {
        let Ok(Action::SetVolume { value, save, .. }) = actions.try_recv() else {
            panic!("expected volume {expected}, save={saved}");
        };
        assert!(
            (value - expected).abs() < 1e-6,
            "volume {value}, expected {expected}"
        );
        assert_eq!(save, saved);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn fractional_wheel_over_seek_and_volume_saves_once_after_rest() {
        use rune::{App, AppSpec, Env, tooling::HeadlessScopeGuard};

        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("now-playing", true).unwrap();
        s.settings.volume_step = 5;
        s.player.as_mut().unwrap().volume = 0.5;
        let pos = s.position_ms;
        // Room for the capsule above the bar.
        let size = (1100., 304.);
        let mut spec =
            AppSpec::without_init("test", size, |s, cx| crate::controls::bar(s, cx, None));
        spec.poll = Some(|s, _, tx| {
            let dirty = crate::wheel::poll(s, tx) | poll_hint(s, tx) | volume::poll(s, tx);
            s.controls.followers.at(&s.controls.moves());
            dirty
        });
        let mut rt = App::new(spec)
            .with_state(s)
            .headless_runtime(size, Env::new(true, 1.));
        rt.frame(0.);
        let mut actions = rt.state.transport.capture_actions();
        let (x, y) = rt.find("seek").unwrap();
        rt.wheel_event(WheelEvent::new(0., 20.).ticks(Some(0.5)).at(x, y));
        rt.frame(0.);
        assert_eq!(rt.state.position_ms, pos);
        assert!(actions.is_empty());
        // Observe each 15 ms step. Larger advances can contain several
        // animation frames and thus several distinct preview messages.
        for value in [0.5109375, 0.51875, 0.5234375, 0.525] {
            rt.frame(0.015);
            expect_volume(&mut actions, value, false);
            assert!((level(&rt.state) - value).abs() < 1e-6);
        }
        rt.frame(0.75);
        let (x, y) = rt.find("mute").unwrap();
        rt.state.settings.volume_step = 2;
        rt.wheel_event(WheelEvent::new(0., -15.).precise(true).at(x, y));
        rt.frame(0.);
        assert!((level(&rt.state) - 0.52).abs() < 1e-6);
        expect_volume(&mut actions, 0.52, false);
        rt.frame(0.99);
        assert!(actions.is_empty());
        rt.frame(0.02);
        expect_volume(&mut actions, 0.52, true);
        assert!(matches!(
            rt.state.controls.volume_hint,
            VolumeHint::Until(_)
        ));
        rt.frame(0.52);
        assert!(matches!(rt.state.controls.volume_hint, VolumeHint::Off));
        assert!(rt.find("volume").is_some());
        rt.pointer_leave();
        // The capsule leaves some time after the last change, without a wake
        // left behind.
        for _ in 0..12 {
            rt.frame(0.05);
        }
        assert!(rt.find("volume").is_none());
        assert!(actions.is_empty());
        assert!(rt.wake_deadline().is_none());

        // A drag takes over a pending wheel save. Holding it past the
        // deadline must never persist the preview, only the release.
        rt.pointer_move(x, y);
        for _ in 0..20 {
            rt.frame(0.05);
        }
        let (x, y) = rt.find("volume").unwrap();
        rt.pointer_move(x, y);
        rt.wheel_event(WheelEvent::new(0., 15.).precise(true).at(x, y));
        rt.frame(0.);
        expect_volume(&mut actions, 0.525, false);
        rt.pointer_down(x, y);
        rt.frame(0.);
        // It was taken by its knob, so it moves from where it is.
        while actions.try_recv().is_ok() {}
        rt.pointer_move(x, y + 20.);
        rt.frame(0.);
        expect_volume(&mut actions, 0.38, false);
        rt.frame(1.1);
        rt.frame(1.9);
        assert!(actions.is_empty(), "held for three seconds");
        rt.pointer_up(x, y + 20.);
        rt.frame(0.);
        expect_volume(&mut actions, 0.38, true);
        rt.frame(0.42);
        rt.frame(1.2);
        assert!(matches!(rt.state.controls.volume_hint, VolumeHint::Off));
        assert!(actions.is_empty());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_cancelled_mini_drag_keeps_the_last_wheel_step_on_disk() {
        let mut s = crate::probe::start("still-mini-player", true).unwrap();
        s.player.as_mut().unwrap().volume = 0.5;
        s.settings.volume_step = 5;
        let mut actions = s.transport.capture_actions();
        turned(&mut s, Turned::Step(1));
        turned(&mut s, Turned::Grab);
        turned(&mut s, Turned::To(0.9));
        // The main window goes away while the mini player stays open.
        flush_volume(&mut s);
        turned(&mut s, Turned::Cancel);

        assert_eq!(level(&s), 0.55);
        let saved: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok())
            .filter_map(|a| match a {
                Action::SetVolume {
                    value, save: true, ..
                } => Some(value),
                _ => None,
            })
            .collect();
        assert_eq!(saved, [0.55]);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn wheel_clamps_and_flushes_only_unsaved_volume_on_hide_or_quit() {
        let mut s = crate::probe::start("now-playing", true).unwrap();
        let mut actions = s.transport.capture_actions();
        let mut tx = Tx::default();
        for (dy, expected) in [(6000., 1.), (-6000., 0.)] {
            assert!(wheel(&mut s, false, WheelEvent::new(0., dy), &mut tx));
            assert_eq!(level(&s), expected);
            expect_volume(&mut actions, expected, false);
        }
        poll_hint(&mut s, &mut tx);
        s.hidden = true;
        poll_hint(&mut s, &mut tx);
        assert!(s.controls.volume_wake.is_none());
        expect_volume(&mut actions, 0., true);
        flush_volume(&mut s);
        assert!(actions.is_empty());

        s.hidden = false;
        s.settings.volume_step = 5;
        step(&mut s, 1);
        expect_volume(&mut actions, 0.05, false);
        flush_volume(&mut s);
        expect_volume(&mut actions, 0.05, true);
        step(&mut s, 1);
        expect_volume(&mut actions, 0.1, false);
        set(&mut s, 0.7, true);
        flush_volume(&mut s);
        expect_volume(&mut actions, 0.7, true);
        assert!(actions.is_empty());
    }
}
