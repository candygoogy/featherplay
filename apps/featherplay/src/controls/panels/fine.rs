//! Fine adjustment shares the preset menu's target and the balance slider's centre.
use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{AccountAction, Action, Change};
use featherplay_core::{model::PlaylistId, queue::EntryId};
use rune::{El, Key, KeyEvent, Tx, WheelEvent, el, row};
use std::sync::Arc;

use super::{can_change_pitch, current_entry, show, speed_label, speed_now};
use crate::State;
use crate::ui::parts::slide::{Kind, Range, Shown, Slid, Slide, slide};
use crate::ui::parts::{Inks, Say, menu, pop};
use crate::ui::tokens::{Type, space::ROW_REACH};

pub(super) const KEY: &str = "speed-fine";

pub(super) fn readout(s: &State) -> El {
    crate::ui::figures::label(&speed_label(speed_now(s)), Type::Button, s.look.ink2)
        .w(40.)
        .a11y_hidden()
}

#[derive(Default)]
pub(crate) struct Fine {
    slide: Slide,
    turned: f32,
    heard: Option<u8>,
}

fn position(value: u8) -> f32 {
    (f32::from(value) / 100.).log2() * 0.5 + 0.5
}

fn percent(at: f32) -> u8 {
    // A little wider than half a step, still short of both neighbours.
    if (at - 0.5).abs() < 0.005 {
        100
    } else {
        (100. * (2. * at - 1.).exp2()).round() as u8
    }
}

pub(super) fn held(s: &State) -> Option<u8> {
    let line = &s.controls.fine.slide;
    line.held().then(|| percent(line.at()))
}

pub(crate) fn cancel(s: &mut State) {
    s.controls.fine.slide.let_go();
    s.controls.fine.turned = 0.;
    if s.controls.fine.heard.take().is_some() {
        s.send(Action::PreviewSpeed(current_entry(s), None));
    }
}

// One change per frame at most, even with a high polling rate mouse.
pub(crate) fn preview(s: &mut State) {
    if let Some(value) = held(s)
        && s.controls.fine.heard != Some(value)
        && s.send(Action::PreviewSpeed(current_entry(s), Some(value)))
    {
        s.controls.fine.heard = Some(value);
    }
}

type Target = (EntryId, PlaylistId, Arc<Source>);

pub(super) fn target(s: &State) -> Option<Target> {
    Some((current_entry(s)?, show(s)?.clone(), s.source()))
}

pub(super) fn choose(s: &mut State, target: Option<Target>, value: Option<u8>) -> bool {
    if crate::rooms::paced(s) {
        return false;
    }
    if let Some((entry, id, source)) = target {
        if !s.send(Action::ShowSpeed(entry, id.clone(), value, source)) {
            return false;
        }
        if let Some(value) = value {
            s.browse.episodes.speeds.insert(id, value);
        } else {
            s.browse.episodes.speeds.remove(&id);
        }
        return true;
    }
    if let Some(value) = value
        && s.send(Action::Account(AccountAction::Set(Change::PlaybackSpeed(
            value,
        ))))
    {
        s.settings.playback_speed = value;
        return true;
    }
    false
}

fn save(s: &mut State, value: u8) {
    if value != speed_now(s) && choose(s, target(s), Some(value)) {
        s.controls.fine.heard = None;
    } else {
        cancel(s);
    }
}

fn step(s: &mut State, by: i32) {
    if !s.controls.fine.slide.held() {
        save(
            s,
            i32::from(speed_now(s)).saturating_add(by).clamp(50, 200) as u8,
        );
    }
}

fn moved(s: &mut State, slid: Slid, tx: &mut Tx) {
    match slid {
        Slid::Grab | Slid::Release(_) if !pop::fresh_press(s) => cancel(s),
        Slid::Grab => {
            s.controls.fine.turned = 0.;
        }
        Slid::To(_) => {
            tx.request_poll();
        }
        Slid::Cancel => cancel(s),
        Slid::Release(at) => save(s, percent(at)),
        Slid::Step(by) => step(s, by.clamp(-5, 5)),
        Slid::End(end) => step(s, if end { 200 } else { -200 }),
    }
}

fn wheel(s: &mut State, e: WheelEvent, tx: &mut Tx) -> bool {
    if e.cancelled || e.momentum || e.touch || !e.dy.is_finite() || e.dy == 0. {
        return false;
    }
    let fine = &mut s.controls.fine;
    if fine.slide.held() {
        return true;
    }
    fine.turned += e.ticks.unwrap_or(e.dy / crate::wheel::LINE);
    let whole = fine.turned.trunc();
    fine.turned -= whole;
    if whole != 0. {
        step(s, whole as i32);
    } else {
        tx.live_only();
    }
    true
}

pub(super) fn view(s: &State, wide: f32) -> El {
    let line = &s.controls.fine.slide;
    let value = speed_now(s);
    let name = s.tr("Playback speed");
    let range = Range {
        now: value.into(),
        end: 200.,
        step: 1.,
        said: &speed_label(value),
    };
    line.set(position(value), &[]);
    let slider = slide(
        &s.look,
        Inks::plain(&s.look),
        Kind::Sides,
        Say::new(KEY, &name),
        wide - 2. * (menu::INSET + ROW_REACH),
        range,
        line,
        Shown {
            still: s.wheel.reduced.get(),
            ..Shown::default()
        },
        |s: &mut State| &mut s.controls.fine.slide,
        moved,
    )
    .range_value(value.into(), 50., 200.)
    .on_set_value(|s: &mut State, v, _| save(s, v.round().clamp(50., 200.) as u8))
    .on_wheel(wheel)
    .on_key(|s: &mut State, event: &KeyEvent, tx| {
        if event.key != Key::Tab || event.mods.ctrl || event.mods.alt || event.mods.logo {
            return false;
        }
        let next = if event.mods.shift {
            "speed-200"
        } else if show(s).is_some() {
            "speed-default"
        } else if can_change_pitch(s) {
            "speed-pitch"
        } else {
            "speed-50"
        };
        tx.focus(next, true);
        true
    });
    let mark = el()
        .size(2., 10.)
        .absolute((wide - 2. * menu::INSET) * 0.5 - 1., 11.)
        .radius(1.)
        .fill(s.look.ink2)
        .inert()
        .a11y_hidden();
    row().w_full().px(ROW_REACH).child(mark).child(slider)
}
