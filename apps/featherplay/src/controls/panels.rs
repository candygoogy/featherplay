//! Short-lived bar dialogs. Discovery and timer updates belong to the controller.
use featherplay_controller::controller::{
    AccountAction, Action, Change, SleepAction, SleepKind, SleepState, SpeakerAction,
    SpeakerOutput, SpeakersState,
};
use featherplay_controller::place::Place;
use featherplay_core::tr;
use featherplay_platform::system::{ClockFormat, LocalTime, clock_format, local_time};
use rune::{Cx, El, Key, KeyEvent, ScrollSpec, Tx, col, el, row};
use std::time::Duration;

use super::bar::Places;
use super::more;
use crate::ui::parts::button::{On, Spot, pill, round};
use crate::ui::parts::choice::Turn;
use crate::ui::parts::menu;
use crate::ui::parts::pop::{Aimed as _, Entry as _};
use crate::ui::parts::{self, Glyph, Inks, Say, pop};
use crate::ui::{
    motion,
    tokens::{Type, height, radius, space::ROW_REACH},
};
use crate::{State, chrome};

pub(super) mod fine;
mod speakers;
pub(crate) use speakers::{SpeakerUi, active_speaker, network_speakers, pick_device, pick_speaker};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Panel {
    More,
    Sleep,
    PlayOn,
    Speed,
}

/// The menu that is open, and the control it hangs on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Open {
    panel: Panel,
    pub from: &'static str,
    /// The row of More that it took the place of, and leads back to.
    back: Option<&'static str>,
}

/// Keep the countdown and its buttons where they were until the panel has
/// closed. An answer from the timer can arrive in the first frame of the exit.
pub(super) struct Closing {
    open: Open,
    countdown: Option<String>,
    rows: Option<parts::rows::Rows>,
}

pub(crate) fn play_on(s: &mut State) {
    open(s, Panel::PlayOn, "more");
}

/// By a press on this control.
pub(super) fn open_by(s: &mut State, tx: &mut Tx, panel: Panel, from: &'static str) {
    open(s, panel, from);
    arrive(s, tx, choice(s, panel));
}

/// The keyboard has the whole of it at once, also when no ring showed yet, and
/// this row of it.
fn arrive(s: &mut State, tx: &mut Tx, row: Option<String>) {
    let keys = tx.press_point().is_none();
    if keys {
        s.controls.pop.open(true, false);
    }
    if let Some(row) = row {
        tx.focus(row, keys);
    }
}

/// What is chosen in it, or its first row. More has nothing to choose.
fn choice(s: &State, panel: Panel) -> Option<String> {
    match panel {
        Panel::More => None,
        Panel::Speed if show(s).is_some() && override_speed(s).is_none() => {
            Some("speed-default".into())
        }
        Panel::Speed if !featherplay_store::Settings::SPEEDS.contains(&speed_now(s)) => {
            Some(fine::KEY.into())
        }
        Panel::Speed => Some(format!("speed-{}", speed_now(s))),
        Panel::Sleep => {
            let kind = s.controls.sleep.map(|timer| timer.kind);
            let player = s.player.as_ref().filter(|p| p.current.is_some());
            let row = match (kind, player) {
                (Some(SleepKind::ChapterEnd), Some(_))
                    if crate::browse::podcasts::chapters(s).is_some() =>
                {
                    "sleep-chapter"
                }
                (Some(SleepKind::SongEnd), Some(_)) => "sleep-song",
                (Some(SleepKind::ListEnd), Some(p)) if !p.radio => "sleep-list",
                _ => "sleep-15",
            };
            Some(row.to_owned())
        }
        Panel::PlayOn => Some(speakers::choice(s)),
    }
}

pub(super) fn open(s: &mut State, panel: Panel, from: &'static str) {
    set(
        s,
        Some(Open {
            panel,
            from,
            back: None,
        }),
    );
}

/// From one panel to another in the same place: by this row of More, or back to
/// the row that led here.
pub(super) fn turn(s: &mut State, tx: &mut Tx, panel: Panel, by: Option<&'static str>) {
    let Some(open) = s.controls.panel else {
        return;
    };
    let next = Open {
        panel,
        back: by,
        ..open
    };
    set(s, Some(next));
    let row = choice(s, panel).or(open.back.map(str::to_owned));
    arrive(s, tx, row);
}

pub(crate) fn close(s: &mut State) {
    set(s, None);
}

/// The speeds close when the room's pace takes over, as an open list in Settings does.
pub(super) fn room_changed(s: &mut State) {
    if crate::rooms::paced(s) {
        close_speed(s);
    }
}

pub(super) fn close_speed(s: &mut State) {
    if s.controls
        .panel
        .is_some_and(|open| open.panel == Panel::Speed)
    {
        close(s);
    }
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn toggle_more(s: &mut State) {
    if s.controls.panel.is_some() {
        close(s);
    } else {
        open(s, Panel::More, "more");
    }
}

fn set(s: &mut State, open: Option<Open>) {
    fine::cancel(s);
    if let Some(next) = open {
        let last = s
            .controls
            .panel
            .or_else(|| s.controls.last_panel.take().map(|p| p.open));
        let reduced = s.wheel.reduced.get();
        if last.is_some_and(|last| last.from != next.from) {
            s.controls.pop.restart(reduced);
        } else {
            if let Some(open) = last.filter(|last| last.panel != next.panel)
                && s.controls.pop.shown()
            {
                let (rows, seen) = s.controls.pop.turn(reduced);
                // A very early reversal can arrive before any new row was
                // visible. Keep the picture that was actually on screen.
                if seen >= 0.4 || s.controls.last_panel.is_none() {
                    s.controls.last_panel = Some(Box::new(Closing {
                        open,
                        countdown: None,
                        rows: Some(rows),
                    }));
                }
            }
            if s.controls.panel.is_none() {
                s.controls.pop.open(false, reduced);
            }
        }
        s.held = Default::default();
    } else if let Some(open) = s.controls.panel {
        let countdown = s
            .controls
            .sleep
            .filter(|_| open.panel == Panel::Sleep)
            .map(|timer| sleep_line(s, timer, album(s)));
        s.controls.last_panel = Some(Box::new(Closing {
            open,
            countdown,
            rows: None,
        }));
    }
    let lists = |open: Option<Open>| open.is_some_and(|open| open.panel == Panel::PlayOn);
    let had = lists(std::mem::replace(&mut s.controls.panel, open));
    s.controls.more_volume = Default::default();
    match (had, lists(open)) {
        (true, false) => {
            s.send(Action::Speakers(SpeakerAction::StopDiscovery));
        }
        (false, true) => {
            s.controls.speaker_ui.opened();
            crate::preferences::scan_devices(s);
            if s.settings.find_speakers {
                s.send(Action::Speakers(SpeakerAction::StartDiscovery));
            }
        }
        _ => {}
    }
}

pub(super) fn active(output: &SpeakerOutput) -> Option<&str> {
    match output {
        SpeakerOutput::Connecting { id, .. } | SpeakerOutput::Playing { id, .. } => Some(id),
        SpeakerOutput::Lost { .. } | SpeakerOutput::ThisPc => None,
    }
}

pub(super) fn speakers_changed(s: &mut State, next: &SpeakersState) {
    let old = s.controls.speakers.as_ref().map(|state| &state.output);
    if old.and_then(active) != active(&next.output) {
        // A gesture or saved mute level for one output must not change another.
        s.controls.volume_drag = None;
        s.controls.volume.let_go();
        s.controls.more_volume.let_go();
        s.controls.volume_popup.let_go();
        s.controls.silenced = false;
        s.controls.volume_hint = super::sliders::VolumeHint::Off;
        s.controls.unmuted = None;
    }
    s.controls.speaker_ui.answered |= !next.searching;
    if old != Some(&next.output) {
        speakers::changed(s, &next.output);
    }
    s.controls.speakers = Some(next.clone());
}

fn pause_time(now: LocalTime, left: Duration, format: ClockFormat) -> String {
    let minutes = u64::from(now.hour) * 60 + u64::from(now.minute);
    let seconds = Duration::new(u64::from(now.second), u32::from(now.millis) * 1_000_000);
    format.time(minutes + (seconds + left).as_secs() / 60)
}

pub(super) fn sleep_changed(s: &mut State, timer: Option<SleepState>) {
    // The controller sends only visible changes. Adding a previous estimate
    // to the clock on each popup open would move the deadline.
    if let Some(t) = timer.filter(|t| t.kind == SleepKind::Time && !t.fading)
        && let Some(left) = t.left
    {
        s.controls.sleep_at = pause_time(local_time(), left, clock_format());
    }
    s.controls.sleep = timer;
}

fn sleep_line(s: &State, timer: SleepState, album: bool) -> String {
    if timer.fading {
        return s.tr("Fading out");
    }
    if timer.left.is_none() {
        return s.tr("No time estimate yet");
    }
    let minutes = timer.minutes;
    let left = || crate::ui::times::episode_minutes(minutes.into(), true);
    match timer.kind {
        SleepKind::Time => tr!("Pauses at {} (in {} min)", s.controls.sleep_at, minutes),
        SleepKind::ChapterEnd => tr!("Pauses when this chapter ends (in {})", left()),
        SleepKind::SongEnd if super::order::is_episode(s.current()) => {
            tr!("Pauses when this episode ends (in {})", left())
        }
        SleepKind::SongEnd => tr!("Pauses when this song ends (in {} min)", minutes),
        SleepKind::ListEnd if super::order::is_episode(s.current()) => {
            tr!("Pauses when this list ends (in {})", left())
        }
        SleepKind::ListEnd if album => tr!("Pauses when this album ends (in {} min)", minutes),
        SleepKind::ListEnd => tr!("Pauses when this list ends (in {} min)", minutes),
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_episode_sleep_timer_also_reports_hours() {
    let s = crate::probe::start("still-listening-podcast", true).unwrap();
    for kind in [
        SleepKind::ChapterEnd,
        SleepKind::SongEnd,
        SleepKind::ListEnd,
    ] {
        let timer = SleepState {
            kind,
            minutes: 212,
            fading: false,
            left: Some(Duration::from_secs(212 * 60)),
        };
        assert!(sleep_line(&s, timer, false).ends_with("(in 3 h 32 min)"));
    }
}

/// How far it stands above the bar.
const CLEAR: f32 = 8.;

/// More, or one of its lists. It comes up from behind the bar, so it is drawn
/// under it.
pub(crate) fn popup(s: &State, cx: &Cx<State>) -> Option<El> {
    let live = s.controls.panel;
    let open = live.or_else(|| {
        s.controls
            .last_panel
            .as_ref()
            .filter(|_| s.controls.pop.shown())
            .map(|p| p.open)
    })?;
    let look = &s.look;
    let window = cx.window_size();
    let [bar_x, bar_y, bar_w, _] = super::outer(window);
    let room = bar_y - CLEAR - chrome::BELOW;
    let p = &Places::new(window.0);
    let from = if open.from == "more" {
        Some([
            bar_x + p.more(),
            bar_y + p.middle - 18.,
            super::bar::TOOL.0,
            36.,
        ])
    } else {
        rune::memo::window_layout(open.from)
    };
    let from = s.controls.pop.opener(from);
    let list = |open, live| {
        let (base, wide) = contents(s, cx, open, live);
        let middle = from.map_or(bar_x + bar_w * 0.5, |[x, _, w, _]| x + w * 0.5);
        let left = (middle - wide * 0.5).clamp(bar_x, (bar_x + bar_w - wide).max(bar_x));
        (base, wide, left.floor())
    };
    let (base, wide, left) = list(open, live.is_some());
    let base = if live.is_some() {
        // The modal receives these keys instead of the window, as song menus do.
        menu::at_chosen(base).chain_on_key_preview(|s: &mut State, event, tx| {
            s.controls.scrub.is_none()
                && s.controls.volume_drag.is_none()
                && crate::appearance::zoom_key(s, event, tx)
        })
    } else {
        base
    };
    // As tall as its rows, from its foot up.
    let inside = col().size(wide, room).justify_end().child(base);
    let ground = look.menu(el()).key("bar-popup-ground");
    let measure = live.is_some() && s.controls.pop.measure_on_mount();
    let mut popup = s.controls.pop.view(
        &s.presses,
        live.is_some(),
        window,
        (from.map(pop::seed), [left, chrome::BELOW]),
        crate::frosted::Surface::Panel.apply(s, ground),
        inside,
    );
    if live.is_some()
        && s.controls.pop.turning()
        && let Some(old) = &s.controls.last_panel
        && let Some(rows) = &old.rows
    {
        let (base, wide, left) = list(old.open, false);
        let picture = col()
            .size(wide, room)
            .justify_end()
            .child(base)
            .absolute(left, chrome::BELOW);
        popup = popup.child(s.controls.pop.leaving(window, rows, picture));
    }
    if measure {
        // The menu keeps its key when its contents change. Mount a reader
        // for the new list after layout, while the ground can still follow it.
        popup = popup.child(
            el().absolute(0., 0.)
                .size(0., 0.)
                .key(format!("measure-bar-popup-{}", open.panel as u8))
                .on_mount(|_: &mut State, tx| {
                    tx.read_layout("bar-popup", |s: &mut State, rect, tx| {
                        if let Some(rect) = rect {
                            s.controls.pop.fits(rect);
                        }
                        tx.live_only();
                    });
                    tx.live_only();
                }),
        );
    }
    Some(popup)
}

fn contents(s: &State, cx: &Cx<State>, open: Open, live: bool) -> (El, f32) {
    let look = &s.look;
    let window = cx.window_size();
    let [_, bar_y, bar_w, _] = super::outer(window);
    let room = bar_y - CLEAR - chrome::BELOW;
    // At full zoom the shortest window leaves 254 points. Keep both timer
    // actions in sight even with a two-line countdown and three end choices.
    let p = &Places::new(window.0);
    let compact = open.panel == Panel::Sleep && room < 306.;
    let speed_width = bar_w.min(348.);
    let (label, wide, rows) = match open.panel {
        Panel::More => ("More", menu::WIDTH, more::view(s, p)),
        Panel::Speed => ("Playback speed", speed_width, speed(s, speed_width)),
        Panel::Sleep => ("Sleep timer", menu::PANEL, sleep(s, compact)),
        Panel::PlayOn => ("Play on", menu::PANEL, speakers::view(s)),
    };
    let wide = wide.min(bar_w);
    let label = s.tr(label);
    // On its way out it is no longer the menu, which gives the focus back.
    let key = if live { "bar-popup" } else { "bar-popup-gone" };
    let mut base = menu::on(col().hit(), key, &label, open.from, wide)
        .shrink()
        .min_h(0.);
    if live && s.controls.pop.can_measure_on_layout() {
        // The ground has not moved yet. Learn where it is going without
        // laying out the whole window twice.
        base = base.on_layout_tx(|s: &mut State, rect, tx| {
            s.controls.pop.fits(rect);
            tx.live_only();
        });
    } else if live
        && !s.controls.pop.measure_on_mount()
        && let Some(rect) = cx.layout(key)
    {
        // Keep following changes to a menu already on screen.
        s.controls.pop.fits(rect);
    }
    if live {
        base = base
            .modal_tx(true, |s: &mut State, tx| {
                // Keep this input inside the modal. The posted close changes
                // the view, so there is no need to build the open menu again.
                s.post().send(close);
                tx.live_only();
                tx.request_poll();
            })
            .modal_wheel_outside(true);
    }
    if open.panel != Panel::More {
        let back = open.back.map(|_| {
            let name = s.tr("Back");
            let say = Say::new("bar-popup-back", &name);
            round(
                look,
                Inks::plain(look),
                Spot::Head,
                say,
                Glyph::Left,
                On::Never,
            )
            .on_entry(|s: &mut State, tx: &mut Tx| turn(s, tx, Panel::More, None))
        });
        if open.back.is_some() {
            // One level at a time. A press outside still closes it all.
            base = base.on_key_preview(|s: &mut State, event: &KeyEvent, tx| {
                let escape = event.key == Key::Escape && event.mods.is_empty();
                if escape && !tx.key_repeat() {
                    turn(s, tx, Panel::More, None);
                }
                escape
            });
        }
        let head = if matches!(open.panel, Panel::Speed | Panel::Sleep) {
            menu::head(look, &label, None)
                .pr(4.)
                .children((open.panel == Panel::Speed).then(|| fine::readout(s)))
                .child(el().grow(1.))
                .children(back)
        } else {
            menu::head(look, &label, back)
        };
        let head = if compact { head.h(height::TAB) } else { head };
        base = base.role("dialog").child(head);
    }
    let base = base.child(menu::guarded(
        // As tall as its rows, and shorter where the window is.
        col()
            .key("bar-popup-content")
            .w_full()
            .shrink()
            .min_h(0.)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .children(rows),
    ));
    (base, wide)
}

pub(crate) fn speed_label(value: u8) -> String {
    crate::ui::figures::decimal(&format!("{}×", f32::from(value) / 100.))
}

/// Short choices side by side.
fn side_by_side(choices: impl IntoIterator<Item = El>) -> El {
    let choices = choices.into_iter().map(|el| el.px(0.).grow(1.).min_w(0.));
    row()
        .w_full()
        .py(6.)
        .px(ROW_REACH)
        .gap(6.)
        .children(choices)
}

fn choice_row(s: &State, say: Say<'_>, chosen: bool) -> El {
    let row = menu::Row {
        chosen: Some(chosen),
        ..menu::Row::default()
    };
    menu::item(&s.look, say, row)
}

fn current_entry(s: &State) -> Option<featherplay_core::queue::EntryId> {
    s.player.as_ref()?.queue.current
}

fn can_change_pitch(s: &State) -> bool {
    !crate::rooms::paced(s)
        && s.current()
            .is_none_or(|t| t.video_type != featherplay_core::model::VideoType::Episode)
}

fn show(s: &State) -> Option<&featherplay_core::model::PlaylistId> {
    if !s.browse.episodes.available
        || crate::rooms::paced(s)
        || s.player.as_ref()?.queue.current.is_none()
    {
        return None;
    }
    s.current()?.podcast_id()
}

fn override_speed(s: &State) -> Option<u8> {
    s.browse.episodes.speeds.get(show(s)?).copied()
}

pub(super) fn speed_now(s: &State) -> u8 {
    fine::held(s)
        .or_else(|| override_speed(s))
        .unwrap_or(s.settings.playback_speed)
}

fn speed(s: &State, wide: f32) -> Vec<El> {
    let target = fine::target(s);
    let rate = if target.is_some() {
        fine::held(s).or_else(|| override_speed(s))
    } else {
        Some(speed_now(s))
    };
    let choose = |value| {
        let show = target.clone();
        move |s: &mut State, tx: &mut Tx| {
            if !pop::meant(s, tx) {
                return;
            }
            fine::choose(s, show.clone(), value);
            close(s);
        }
    };
    let choices = featherplay_store::Settings::SPEEDS.map(|value| {
        let selected = rate == Some(value);
        let key = format!("speed-{value}");
        let name = speed_label(value);
        let say = Say::new(&key, &name);
        let mark = row()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .radius(radius::control(height::TAB))
            .fill(s.look.solid)
            .group_fill(s.look.solid.mix(s.look.on_solid, 0.1))
            .center()
            .child(parts::say(&name, Type::Button, s.look.on_solid))
            .a11y_hidden();
        pill(&s.look, say, false, None)
            .child(motion::lit(mark, selected, s.wheel.reduced.get()))
            .checked(selected)
            .on_aimed_press(current_entry, choose(Some(value)))
    });
    let mut out = Vec::new();
    if target.is_some() {
        out.push(menu::sub(&s.look, &s.tr("This show")).pt(0.).pb(2.));
    }
    out.push(side_by_side(choices));
    out.push(fine::view(s, wide));
    if target.is_some() {
        let label = tr!(
            "Use default speed ({})",
            speed_label(s.settings.playback_speed)
        );
        out.push(
            choice_row(s, Say::new("speed-default", &label), rate.is_none())
                .on_aimed_press(current_entry, choose(None)),
        );
    } else if can_change_pitch(s) {
        let key = "speed-pitch";
        let name = s.tr("Pitch follows speed");
        let row = menu::Row {
            turn: Some(Turn::of(s, key, s.settings.pitch_follows_speed)),
            ..menu::Row::default()
        };
        out.push(
            menu::item(&s.look, Say::new(key, &name), row).on_aimed_press(
                current_entry,
                |s, tx| {
                    if !pop::meant(s, tx) || !can_change_pitch(s) {
                        return;
                    }
                    let on = !s.settings.pitch_follows_speed;
                    if s.send(Action::Account(AccountAction::Set(
                        Change::PitchFollowsSpeed(on),
                    ))) {
                        s.settings.pitch_follows_speed = on;
                    }
                },
            ),
        );
    }
    out
}

pub(super) fn album(s: &State) -> bool {
    s.player.as_deref().is_some_and(|p| {
        p.current.is_some()
            && !p.radio
            && matches!(p.queue.playing_from.page, Some(Place::Album(_)))
    })
}

fn sleep(s: &State, compact: bool) -> Vec<El> {
    let look = &s.look;
    let timer = s.controls.sleep;
    let player = s.player.as_deref().filter(|p| p.current.is_some());
    let album = album(s);
    let set = |el: El, action: SleepAction| {
        el.on_entry(move |s: &mut State, _| {
            if s.send(Action::Sleep(action)) {
                close(s);
            }
        })
    };
    let short = |key: &str, label: &'static str, action| {
        let name = s.tr(label);
        let say = Say::new(key, &name);
        if action == SleepAction::AddQuarter
            && let Some(t) = timer
            && !t.can_extend()
        {
            let why = if t.left.is_none() {
                tr!("No time estimate yet")
            } else {
                tr!("You can extend the timer up to 12 hours.")
            };
            return pill(look, say.can(parts::Can::No(why)), false, None);
        }
        set(pill(look, say, false, None), action)
    };
    let end_row = |key, label: &'static str, kind| {
        let chosen = timer.is_some_and(|t| t.kind == kind);
        let row = choice_row(s, Say::new(key, &s.tr(label)), chosen);
        if compact { row.min_h(height::TAB) } else { row }
    };
    let pills = |row: El| if compact { row.py(2.) } else { row };
    let mut out = Vec::new();
    let countdown = match &s.controls.last_panel {
        Some(closing) if s.controls.panel.is_none() => closing.countdown.clone(),
        _ => timer.map(|timer| sleep_line(s, timer, album)),
    };
    if let Some(text) = &countdown {
        let line = parts::words(text, Type::SecondLine, look.ink2);
        let line = col()
            .w_full()
            .px(ROW_REACH)
            .pb(if compact { 0. } else { 2. })
            .child(line);
        out.push(line);
    }
    let presets = side_by_side(
        [
            (15, "15 min"),
            (30, "30 min"),
            (45, "45 min"),
            (60, "1 hour"),
        ]
        .map(|(minutes, label)| {
            let key = format!("sleep-{minutes}");
            short(&key, label, SleepAction::Minutes(minutes))
        }),
    );
    // The first focus ring needs four points above it inside the scroller.
    // Borrow from the lower gap so the active timer footer stays in reach.
    out.push(if compact {
        presets.pt(4.).pb(0.)
    } else {
        presets
    });
    if let Some(p) = player {
        if let Some(entry) = p.queue.current
            && let Some(starts) = crate::browse::podcasts::chapters(s)
        {
            out.push(
                end_row(
                    "sleep-chapter",
                    /* tr */ "End of chapter",
                    SleepKind::ChapterEnd,
                )
                .on_aimed_press(current_entry, move |s: &mut State, tx| {
                    if pop::meant(s, tx) && s.send(Action::SleepChapter(entry, starts.clone())) {
                        close(s);
                    }
                }),
            );
        }
        let (kind, action) = (SleepKind::SongEnd, SleepAction::SongEnd);
        let end = if super::order::is_episode(s.current()) {
            "End of episode"
        } else {
            "End of song"
        };
        out.push(set(end_row("sleep-song", end, kind), action));
        if !p.radio {
            let label = if album {
                /* tr */
                "End of album"
            } else {
                /* tr */
                "End of list"
            };
            let (kind, action) = (SleepKind::ListEnd, SleepAction::ListEnd);
            out.push(set(end_row("sleep-list", label, kind), action));
        }
    }
    if countdown.is_some() {
        if !compact {
            out.push(menu::line(look));
        }
        out.push(pills(side_by_side([
            short("sleep-add", "+15 min", SleepAction::AddQuarter),
            short("sleep-off", "Turn off", SleepAction::Off),
        ])));
    }
    out
}

#[test]
fn pause_time_uses_the_exact_time_left_across_midnight() {
    let now = LocalTime {
        hour: 23,
        minute: 50,
        second: 59,
        millis: 900,
        ..Default::default()
    };
    let left = Duration::from_millis(22 * 60_000 + 200);
    assert_eq!(pause_time(now, left, ClockFormat::H12), "12:13 AM");
    assert_eq!(pause_time(now, left, ClockFormat::H24), "00:13");
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn choices_line_up_and_the_timer_reply_does_not_move_a_closing_row() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, pill, choice) in [
        ("still-listening-sleep", "sleep-15", "sleep-chapter"),
        ("still-listening-speed", "speed-50", "speed-default"),
    ] {
        let mut s = crate::probe::start(page, true).unwrap();
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        let mut rt = crate::probe::mount(s, (480., 600.));
        crate::probe::ceilings::settle(&mut rt);
        let elements = rt.elements();
        let edge = rt.presented(pill).unwrap().0[0];
        for path in ["/bar-popup/", choice] {
            let label = elements
                .iter()
                .find(|e| e.path.contains(path) && e.text.is_some())
                .unwrap();
            assert!(
                (label.rect[0] - edge).abs() < 0.5,
                "{page}: {path} at {:?}, pills at {edge}",
                label.rect
            );
        }
        if page.ends_with("sleep") {
            let before = rt.presented("bar-popup").unwrap().0;
            rt.update(|s, _| {
                close(s);
                sleep_changed(
                    s,
                    Some(SleepState {
                        kind: SleepKind::SongEnd,
                        minutes: 5,
                        left: Some(Duration::from_secs(300)),
                        fading: false,
                    }),
                );
            });
            rt.frame(0.);
            assert_eq!(rt.presented("bar-popup-gone").unwrap().0, before);
            assert!(featherplay_core::i18n::select("pt-BR"));
            rt.update(|s, _| {
                s.settings.zoom = 150;
                open(s, Panel::Sleep, "more");
            });
            crate::probe::ceilings::settle(&mut rt);
            let [_, top, _, high] = rt.presented("bar-popup-content").unwrap().0;
            let [_, y, _, h] = rt.presented("sleep-off").unwrap().0;
            assert!(y + h <= top + high, "timer buttons below the fold");
            rt.update(|s, _| sleep_changed(s, None));
            crate::probe::ceilings::settle(&mut rt);
            let top = rt.presented("bar-popup-content").unwrap().0[1];
            let first = rt.presented("sleep-30").unwrap().0[1];
            assert!(
                first >= top + 4.,
                "clipped preset ring at {first} below {top}"
            );
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn episode_choices_name_the_current_show_and_chapter_without_changing_music() {
    use featherplay_core::queue::EntryId;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, key) in [
        ("still-listening-speed", "speed-150"),
        ("still-listening-sleep", "sleep-chapter"),
    ] {
        let mut s = crate::probe::start(page, true).unwrap();
        s.settings.zoom = 150;
        let mut rt = crate::probe::reduced(s, (480., 600.));
        let mut actions = rt.state.transport.capture_actions();
        rt.frame(0.25);
        let [x, y, w, h] = rt.presented("bar-popup").unwrap().0;
        let [left, top, width, _] = rt.presented("player-bar").unwrap().0;
        assert!(
            x >= left - 1. && x + w <= left + width + 1. && y >= 0. && y + h <= top,
            "{page}: {x} {y} {w} {h}"
        );
        if page.ends_with("speed") {
            assert!(rt.find("speed-pitch").is_none());
            assert_eq!(
                choice(&rt.state, Panel::Speed).as_deref(),
                Some("speed-default")
            );
            let (x, y) = rt.find(fine::KEY).unwrap();
            let wheel = rune::WheelEvent::new(0., -60.).notch(true).ticks(Some(-1.));
            for _ in 0..7 {
                rt.wheel_event(wheel.at(x, y));
                rt.frame(0.);
            }
            assert_eq!(override_speed(&rt.state), Some(93));
            assert!(rt.accessibility_tree().nodes.iter().any(|(_, n)| {
                n.author_id() == Some(fine::KEY)
                    && n.label() == Some("Playback speed")
                    && n.value() == Some("0.93×")
            }));
        }
        rt.click(key);
        rt.frame(0.);
        let requests: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok()).collect();
        if page.ends_with("speed") {
            let picked = requests.iter().any(|a| {
                matches!(a, Action::ShowSpeed(EntryId(1), id, Some(150), _) if id.0 == "MPSPPLSoundings")
            });
            assert!(picked, "{requests:?}");
            rt.update(|s, _| open(s, Panel::Speed, "more"));
            rt.frame(0.25);
            assert_eq!(
                choice(&rt.state, Panel::Speed).as_deref(),
                Some("speed-150")
            );
            assert_eq!(speed_now(&rt.state), 150);
            rt.click("speed-default");
            rt.frame(0.);
            let reset=std::iter::from_fn(|| actions.try_recv().ok()).any(|a| {
                matches!(a, Action::ShowSpeed(EntryId(1), id, None, _) if id.0 == "MPSPPLSoundings")
            });
            assert!(reset);
        } else {
            let offered = requests.iter().any(|a| {
                matches!(a, Action::SleepChapter(EntryId(1), starts) if starts.len() == 5 && starts[1] == Duration::from_secs(268))
            });
            assert!(offered, "{requests:?}");
            rt.update(|s, _| {
                let p = s.player.as_mut().unwrap();
                p.current.as_mut().unwrap().id.0 = "soundings01".into();
                p.queue.current = Some(EntryId(2));
                open(s, Panel::Sleep, "more");
            });
            rt.frame(0.25);
            assert!(rt.find("sleep-chapter").is_none());
            assert!(rt.find("sleep-song").is_some());
        }
        assert_eq!(rt.state.settings.playback_speed, 100);
        rt.state.transport.restore_actions();
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn all_panels_from_more_fit_above_the_bar_at_full_zoom() {
    use crate::probe::press;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    assert!(featherplay_core::i18n::select("pt-BR"));
    assert_eq!([75, 200].map(speed_label), ["0,75×", "2×"]);
    s.settings.sleep_timer = true;
    s.settings.output_device = None;
    s.settings.zoom = 150;
    let mut rt = crate::probe::reduced(s, (480., 600.));
    let _actions = rt.state.transport.capture_actions();
    rt.update(|_, tx| tx.focus("more", true));
    press(&mut rt, Key::Enter);
    for (from, first) in [
        ("more-play-on", "play-local"),
        ("more-sleep", "sleep-15"),
        ("more-speed", "speed-100"),
    ] {
        rt.update(move |_, tx| tx.focus(from, true));
        rt.step_headless(0.1);
        press(&mut rt, Key::Enter);
        rt.step_headless(0.1);
        assert_eq!(rt.presented_focus_key(), Some(first));
        for zoom in [150, 100, 150] {
            rt.update(move |s, _| s.settings.zoom = zoom);
            rt.step_headless(0.25);
            let [x, y, w, h] = rt.presented("bar-popup").unwrap().0;
            let [left, top, width, _] = rt.presented("player-bar").unwrap().0;
            assert!(
                x >= left - 1. && x + w <= left + width + 1. && y >= 0. && y + h <= top,
                "{from} at {x} + {w} over {left} + {width} at {zoom}%"
            );
        }
        if first == "speed-100" {
            for _ in 0..featherplay_store::Settings::SPEEDS.len() {
                if rt.presented_focus_key() == Some("speed-200") {
                    break;
                }
                press(&mut rt, Key::Down);
            }
            assert_eq!(rt.presented_focus_key(), Some("speed-200"));
            assert!(rt.find("speed-200").is_some());
            press(&mut rt, Key::Down);
            assert_eq!(rt.presented_focus_key(), Some("speed-fine"));
            for (key, value) in [
                (Key::Left, 99),
                (Key::Right, 100),
                (Key::Up, 101),
                (Key::Down, 100),
                (Key::PageDown, 95),
                (Key::PageUp, 100),
                (Key::End, 200),
                (Key::Home, 50),
            ] {
                press(&mut rt, key);
                assert_eq!(rt.state.settings.playback_speed, value);
            }
            let [x, y, w, h] = rt.presented("speed-fine").unwrap().0;
            let (x, y) = (x + w / 2., y + h / 2.);
            rt.pointer_down(x, y);
            for (offset, value) in [(0., 100), (-0.007, 99), (0.007, 101), (0., 100)] {
                rt.pointer_move(x + w * offset, y);
                rt.frame(0.);
                assert_eq!(rt.state.settings.playback_speed, 50);
                assert_eq!(speed_now(&rt.state), value);
            }
            rt.pointer_up(x, y);
            rt.frame(0.);
            assert_eq!(rt.state.settings.playback_speed, 100);
            rt.update(|_, tx| tx.focus("speed-fine", true));
            rt.frame(0.);
            press(&mut rt, Key::Tab);
            assert_eq!(rt.presented_focus_key(), Some("speed-pitch"));
            press(&mut rt, Key::Enter);
            assert!(rt.state.settings.pitch_follows_speed);
            assert_eq!(rt.state.settings.playback_speed, 100);
            assert_eq!(rt.presented_focus_key(), Some("speed-pitch"));
            rt.click("speed-pitch");
            rt.frame(0.);
            assert!(!rt.state.settings.pitch_follows_speed);
        }
        press(&mut rt, Key::Escape);
        rt.step_headless(0.1);
        assert_eq!(rt.presented_focus_key(), Some(from));
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn outside_wheel_closes_bar_popups_without_scrolling_or_changing_volume() {
    use rune::{WheelEvent, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.settings.sleep_timer = true;
    s.settings.playback_speed = 125;
    s.settings.find_speakers = false;
    let mut rt = crate::probe::reduced(s, (1100., 760.));
    let wheel = WheelEvent::new(0., -60.).notch(true).ticks(Some(-1.));
    let (page_x, page_y) = rt.find("home-feed").unwrap();
    let (bar_x, bar_y) = rt.find("mute").unwrap();
    let volume = rt.state.player.as_ref().unwrap().volume;
    let offset = rt.scroll_offset_f64("home-feed").unwrap().1;
    for (trigger, x, y) in [("more", page_x, page_y), ("word-speed", bar_x, bar_y)] {
        rt.click(trigger);
        rt.frame(0.);
        assert!(rt.find("bar-popup").is_some(), "{trigger}");
        rt.wheel_event(wheel.at(x, y));
        rt.frame(0.);
        assert!(rt.state.controls.panel.is_none(), "{trigger}");
        assert_eq!(rt.scroll_offset_f64("home-feed").unwrap().1, offset);
        assert_eq!(rt.state.player.as_ref().unwrap().volume, volume);
    }

    // Both targets should respond to subsequent notches.
    rt.wheel_event(wheel.at(bar_x, bar_y));
    rt.frame(0.);
    assert!(
        rt.state.player.as_ref().unwrap().volume < volume,
        "volume at {:?} after wheel at ({bar_x}, {bar_y}), popup {:?}, reduced {}",
        rt.presented("mute"),
        rt.presented("bar-popup"),
        rt.state.wheel.reduced.get(),
    );
    rt.frame(0.5);
    rt.wheel_event(wheel.at(page_x, page_y));
    rt.frame(0.);
    assert!(rt.scroll_offset_f64("home-feed").unwrap().1 > offset);
}

/// A double click on a row opens its list and does nothing in there. Who goes back to
/// the row by a key means it when they press it again, however soon.
#[cfg(all(test, feature = "probe"))]
#[test]
fn a_double_click_opens_a_list_and_one_after_escape_opens_it_again() {
    use rune::{Key, Runtime, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut slid_under = 0;
    for (row, list) in [
        ("more-play-on", Panel::PlayOn),
        ("more-sleep", Panel::Sleep),
        ("more-speed", Panel::Speed),
    ] {
        let mut s = crate::probe::start("still-home", true).unwrap();
        s.settings.sleep_timer = true;
        let mut rt = crate::probe::reduced(s, (1100., 760.));
        rt.click("more");
        rt.frame(1.);
        let (x, y) = rt.find(row).unwrap();
        let press = |rt: &mut Runtime<State>| {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.05);
            rt.state.controls.panel.map(|open| open.panel)
        };
        let again = |rt: &mut Runtime<State>| {
            rt.key(Key::Escape.into());
            rt.key_up(Key::Escape.into());
            // Only as many frames as a window draws for it.
            for _ in 0..9 {
                if !rt.frame(1. / 60.) && !rt.stale() {
                    break;
                }
            }
            assert!(rt.state.controls.panel.map(|open| open.panel) == Some(Panel::More));
            assert!(press(rt) == Some(list), "{row} after Escape");
        };
        rt.pointer_move(x, y);
        assert!(press(&mut rt) == Some(list), "{row}");
        again(&mut rt);
        again(&mut rt);
        // Beside the list a press closes it.
        let ([left, top, w, h], _) = rt.presented("bar-popup").unwrap();
        if x > left && x < left + w && y > top && y < top + h {
            slid_under += 1;
            assert!(press(&mut rt) == Some(list), "a double click on {row}");
        }
    }
    assert!(slid_under > 1, "{slid_under}");
}

/// The second press of a double click does nothing in the list the first one opened. What
/// counts is where and when the two went down, not how each was let go.
#[cfg(all(test, feature = "probe"))]
#[test]
fn a_double_click_on_sleep_timer_sets_no_time() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    let mut wrong = Vec::new();
    // When the second goes down and how far beside the first, when each comes up and how
    // far from where it went down, and whether it sets a time.
    for (down, beside, up, slides, sets) in [
        (0.15, 1., [0., 0.15], [0., 0.], false),
        (0.15, 4., [0., 0.15], [0., 0.], false),
        (0.15, 9., [0., 0.15], [0., 0.], true),
        (0.15, 0., [0., 0.15], [3., -3.], false),
        (0.45, 0., [0.04, 0.57], [0., 0.], false),
        (0.61, 0., [0.4, 0.69], [0., 0.], true),
    ] {
        let mut s = crate::probe::start("still-home", true).unwrap();
        s.settings.sleep_timer = true;
        // With an end of the list to stop at, the times lie over the row.
        s.player.as_mut().unwrap().radio = false;
        let mut rt = crate::probe::reduced(s, (1100., 760.));
        rt.click("more");
        rt.frame(1.);
        let ([x, y, w, h], _) = rt.presented("more-sleep").unwrap();
        rt.click("more-sleep");
        rt.frame(1.);
        // Where one of the times comes to lie over the row.
        let over = ["sleep-15", "sleep-30", "sleep-45", "sleep-60"].map(|key| {
            let ([left, top, wide, high], _) = rt.presented(key).unwrap();
            let (from, to) = (left.max(x), (left + wide).min(x + w));
            let (above, below) = (top.max(y), (top + high).min(y + h));
            (to - from > 20. && below - above > 4.).then_some((from + 5., (above + below) * 0.5))
        });
        let (x, y) = over
            .into_iter()
            .flatten()
            .next()
            .expect("a time over the row");
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
        rt.frame(1.);
        rt.frame(1.);
        let panel = |s: &State| s.controls.panel.map(|open| open.panel);
        assert!(panel(&rt.state) == Some(Panel::More));

        let mut sent = rt.state.transport.capture_actions();
        let mut now = 0.;
        for (x, down, up, slides) in [
            (x, 0., up[0], slides[0]),
            (x + beside, down, up[1], slides[1]),
        ] {
            rt.pointer_move(x, y);
            rt.frame(down - now);
            rt.pointer_down(x, y);
            rt.frame(0.);
            rt.pointer_move(x + slides, y);
            rt.frame(up - down);
            rt.pointer_up(x + slides, y);
            rt.frame(0.);
            now = up;
        }
        let sent = std::iter::from_fn(|| sent.try_recv().ok());
        let times = sent
            .filter(|action| matches!(action, Action::Sleep(_)))
            .count();
        let stays = panel(&rt.state) == Some(Panel::Sleep);
        if (times, stays) != (usize::from(sets), !sets) {
            wrong.push(format!(
                "down {down} s later {beside} beside it, up {up:?}, {slides:?} off: {times} set"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Another row of a menu that just opened is meant, whatever Up next does meanwhile.
#[cfg(all(test, feature = "probe"))]
#[test]
fn a_quick_press_on_a_row_counts_while_more_songs_come() {
    use featherplay_controller::controller::QueueAction;
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-home", true).unwrap();
    let mut rt = crate::probe::reduced(s, (1100., 760.));
    let press = |rt: &mut rune::Runtime<State>, (x, y): (f32, f32)| {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    };
    let more = rt.find("more").unwrap();
    press(&mut rt, more);
    rt.frame(0.1);
    rt.frame(0.);
    let row = rt.find("more-speed").unwrap();
    rt.pointer_move(row.0, row.1);
    rt.frame(0.05);
    let songs = |s: &State| s.player.as_ref().map(|p| p.upcoming.ids().to_vec());
    let was = songs(&rt.state);
    let song = rt.state.current().unwrap().clone();
    let source = rt.state.source();
    assert!(
        rt.state
            .edit_queue(QueueAction::Enqueue(vec![song]), source)
    );
    crate::probe::wait(&mut rt.state, |s| Ok(songs(s) != was)).unwrap();
    rt.update(|_, _| {});
    rt.frame(0.05);
    press(&mut rt, row);
    rt.frame(0.);
    assert!(
        rt.state
            .controls
            .panel
            .is_some_and(|open| open.panel == Panel::Speed)
    );
}

/// In every frame of the opening a press is for the entry that comes to lie there, and
/// the second one of a double click for nothing.
#[cfg(all(test, feature = "probe"))]
#[test]
fn a_press_on_the_way_takes_what_will_be_there_and_only_once() {
    use rune::{Runtime, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let press = |rt: &mut Runtime<State>, (x, y): (f32, f32)| {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
    };
    let panel = |rt: &Runtime<State>| rt.state.controls.panel.map(|open| open.panel);
    let mut row = None;
    for frames in [0, 1, 2, 3, 4, 6, 9, 14, 30] {
        let mut s = crate::probe::start("still-home", true).unwrap();
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        s.settings.find_speakers = false;
        let speed = s.settings.playback_speed;
        let mut rt = crate::probe::mount(s, (1100., 760.));
        let more = rt.find("more").unwrap();
        rt.pointer_move(more.0, more.1);
        press(&mut rt, more);
        press(&mut rt, more);
        assert!(
            panel(&rt).is_none_or(|p| p == Panel::More),
            "a double click"
        );
        if panel(&rt).is_none() {
            // It closed it again.
            for _ in 0..30 {
                rt.frame(1. / 60.);
            }
            rt.pointer_move(more.0 + 9., more.1);
            press(&mut rt, (more.0 + 9., more.1));
        }
        for _ in 0..frames {
            rt.frame(1. / 60.);
        }
        // Where it is once the menu is there.
        let at = rt.find("more-speed").unwrap();
        assert!(
            row.is_none_or(|row: (f32, f32)| (row.0 - at.0).hypot(row.1 - at.1) < 1.),
            "it rides: {at:?} after {frames} frames, was {row:?}"
        );
        row = Some(at);
        rt.pointer_move(at.0, at.1);
        press(&mut rt, at);
        let expected = Some(Panel::Speed);
        assert!(panel(&rt) == expected, "after {frames} frames");
        for _ in 0..4 {
            press(&mut rt, at);
            // It may lie beside the list that is there now, and close that. What
            // is behind it takes the next one.
            let now = panel(&rt);
            assert!(
                now.is_none() || now == expected,
                "a second press, {frames} frames"
            );
            assert_eq!(rt.state.settings.playback_speed, speed);
            if now.is_none() {
                break;
            }
            rt.frame(1. / 60.);
        }
    }

    // What takes the place of one that is hardly there takes the next one as soon.
    let (rate, back) = ("speed-150", "bar-popup-back");
    let list = |frames: usize| {
        let mut s = crate::probe::start("still-home", true).unwrap();
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        let mut rt = crate::probe::mount(s, (1100., 760.));
        for (key, frames) in [("more", 1), ("more-speed", frames)] {
            let at = rt.find(key).unwrap();
            rt.pointer_move(at.0, at.1);
            press(&mut rt, at);
            (0..frames).for_each(|_| _ = rt.frame(1. / 60.));
        }
        rt
    };
    let there = list(30);
    for key in [rate, back] {
        let at = there.find(key).unwrap();
        for frames in [0, 3] {
            let mut rt = list(frames);
            rt.pointer_move(at.0, at.1);
            press(&mut rt, at);
            let taken = if key == rate {
                rt.state.settings.playback_speed == 150 && panel(&rt).is_none()
            } else {
                panel(&rt) == Some(Panel::More)
            };
            assert!(taken, "{key} after {frames} frames");
        }
    }
}

/// What shows of a menu on its way is the menu: where the focus is, what the pointer is on and
/// what it holds down, also when it is built again.
#[cfg(all(test, feature = "probe"))]
#[test]
fn a_menu_on_its_way_answers_like_one_that_is_there() {
    use rune::{ElementInfo, Key, Runtime, tooling::HeadlessScopeGuard};

    const TICK: f64 = 1. / 60.;
    let _scope = HeadlessScopeGuard::enter();
    for (page, high, opener, first, row) in [
        ("still-queue", 760., "more", "more-play-on", "more-speed"),
        (
            "settings/playback",
            960.,
            "pref-Skip silence",
            "pref-Skip silence-1",
            "pref-Skip silence-1",
        ),
    ] {
        let start = || {
            let mut s = crate::probe::start(page, true).unwrap();
            s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
            let mut rt = crate::probe::mount(s, (1100., high));
            crate::probe::ceilings::settle(&mut rt);
            if opener == "pref-Skip silence" {
                let [_, top, _, height] = rt.presented(opener).unwrap().0;
                assert!(top + height <= rt.presented("bar-around").unwrap().0[1]);
            }
            let (x, y) = rt.find(opener).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.);
            rt.frame(TICK);
            rt
        };
        // All that can be seen of this entry.
        let seen = |rt: &Runtime<State>, key: &str| -> Vec<ElementInfo> {
            let all = rt.elements().into_iter();
            all.filter(|e| {
                let is = e.key.as_deref().is_some_and(|k| k.starts_with(key));
                is && e.opacity * e.layer_opacity > 0.3
            })
            .collect()
        };
        let mut rt = start();
        rt.key(Key::Down.into());
        let (views, mut way) = (rt.stats.rebuilds, 0);
        for frame in 0..40 {
            rt.frame(TICK);
            let focus = rt.presented_focus_key().unwrap().to_owned();
            assert_ne!(focus, opener);
            let all = seen(&rt, &focus);
            way += usize::from(!all.is_empty());
            assert!(
                all.iter().all(|e| e.focus_visible),
                "{focus}, frame {frame}"
            );
        }
        assert!(way > 30, "{first}: {way}");
        assert!(
            rt.stats.rebuilds <= views + 2,
            "{opener}: it is built again"
        );

        let mut rt = start();
        let (x, y) = rt.find(row).unwrap();
        rt.pointer_move(x, y);
        for frame in 0..40 {
            match frame {
                8 => rt.update(|s, _| s.position_ms += 1),
                11 => rt.pointer_down(x, y),
                _ => {}
            }
            rt.frame(TICK);
            let all = seen(&rt, row);
            // It takes a few frames to light up.
            let lit = |e: &ElementInfo| e.effective_fill.is_some_and(|fill| fill.a > 0.);
            assert!(frame < 4 || all.iter().all(lit), "{row}, frame {frame}");
        }
    }
}
