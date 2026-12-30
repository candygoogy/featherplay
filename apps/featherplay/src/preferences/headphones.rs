//! The current output comes from the audio stream. The device preference is
//! only a request and may still name a disconnected device.
mod path;
mod picker;

use std::collections::VecDeque;

use featherplay_audio::ActiveOutput;
use featherplay_controller::controller::{
    Action, HeadphoneAction, HeadphoneEdit as Edit, HeadphoneSelection, HeadphoneState,
    HeadphoneStatus as Status, UiEvent,
};
use featherplay_core::tr;
use rune::{Align, El, HasPopup, Side, Tx, col, el, row as line};

use super::form::{Form, Row};
use super::table::Entry;
use super::{State, close_dropdown, open_dropdown};
use crate::Page;
use crate::ui::parts::pop::Aimed as _;
use crate::ui::parts::slide::{Kind, Range, Shown, Slid, Slide, slide};
use crate::ui::parts::slots::{self, Ground, Slots};
use crate::ui::parts::{self, Can, Glyph, Inks, Say, felt, float, pop, target};
use crate::ui::tokens::Type;
use crate::ui::{figures, motion};

pub(super) use path::{button as path_button, row as path_row};

pub(super) const MODEL: &str = "Tuned for your headphones";
const BUTTON: &str = "pref-Tuned for your headphones";
const COMPARE: &str = "pref-compare";

#[derive(Default)]
pub(super) struct Sound {
    output: Option<Box<HeadphoneState>>,
    generation: u64,
    pub(super) picker: Option<Box<picker::Picker>>,
    watch: Option<Box<path::Watch>>,
    strength: Option<Box<Strength>>,
}

#[derive(Default)]
struct Strength {
    slider: Slide,
    before: (u8, bool),
    /// Expected replies, scoped to this output and curve. The same value
    /// can occur twice before the controller catches up with a comparison.
    pending: VecDeque<(u8, bool)>,
}

impl Sound {
    fn preview(&mut self, level: u8, comparing: bool) {
        if let Some(choice) = self.output.as_mut().and_then(|o| o.selection.as_mut())
            && let Some(control) = &mut self.strength
        {
            choice.strength = level;
            choice.comparing = comparing;
            control.pending.push_back((level, comparing));
        }
    }

    pub(super) fn leave(&mut self) {
        self.output = None;
        self.strength = None;
        // The next poll disarms a live meter and cancels its wake together.
    }
}

fn send(s: &mut State, edit: Edit) -> bool {
    let Some(output) = s
        .preferences
        .sound
        .output
        .as_ref()
        .and_then(|state| state.output.local_key())
    else {
        return false;
    };
    s.send(Action::Headphones(HeadphoneAction::Edit {
        output: output.to_owned(),
        edit,
    }))
}

pub(super) fn refresh(s: &mut State) {
    s.send(Action::Headphones(HeadphoneAction::RefreshOutput));
}

/// Keep the latest output for a return to Sound, even when the reply
/// needs no view. A search can show Sound while another tab is selected.
pub(crate) fn quiet_sound_update(s: &State, event: &UiEvent) -> bool {
    let p = &s.preferences;
    match event {
        UiEvent::Headphones(next) => {
            s.hidden
                || s.page != Page::Settings
                || p.sound.output.as_ref() == Some(next)
                || (!p.output_shown.get() && !search_mentions(s, next))
        }
        UiEvent::SoundPath(next) => {
            s.hidden
                || s.page != Page::Settings
                || p.dropdown != Some(path::NAME)
                || p.sound.watch.as_ref().is_none_or(|watch| {
                    watch.next.is_none() || watch.snapshot.as_ref() == Some(next)
                })
        }
        _ => false,
    }
}

/// A hidden row can appear when one of the query words first occurs in
/// the reply. The rest of the words can come from the section or label.
fn search_mentions(s: &State, next: &HeadphoneState) -> bool {
    if s.preferences.counts.get().is_none() {
        return false;
    }
    let query = super::filter::Query::new(&s.preferences.search.text, 2);
    let mentions = |text: &str| !query.ranges(text).is_empty();
    let row = description(s, Some(next));
    mentions(&row.answers)
        || row.text.as_deref().is_some_and(mentions)
        || row.info.is_some_and(|info| mentions(&info.text))
        || using_output(&next.output, s.settings.output_device.is_none())
            .as_deref()
            .is_some_and(mentions)
}

pub(super) fn event(s: &mut State, event: &UiEvent) {
    match event {
        UiEvent::Headphones(state) if s.library() == Page::Settings => {
            let sound = &mut s.preferences.sound;
            let previous = sound.output.as_deref();
            if previous.and_then(|out| out.output.local_key()) != state.output.local_key()
                || previous.and_then(|out| out.selection.as_ref().map(|one| &one.curve_id))
                    != state.selection.as_ref().map(|one| &one.curve_id)
            {
                if s.preferences.dropdown == Some(MODEL) {
                    s.preferences.dropdown = None;
                }
                sound.picker = None;
                sound.strength = None;
                sound.generation = sound.generation.wrapping_add(1);
            }
            let mut next = state.clone();
            if let Some(choice) = &mut next.selection {
                sound.strength.get_or_insert_default().acknowledge(choice);
            }
            sound.output = Some(next);
        }
        UiEvent::SoundPath(snapshot) if s.preferences.dropdown == Some(path::NAME) => {
            if let Some(watch) = &mut s.preferences.sound.watch
                && watch.next.is_some()
            {
                watch.snapshot = Some(snapshot.clone());
            }
        }
        _ => {}
    }
}

pub(super) fn poll(s: &mut State, tx: &mut Tx) {
    if tx.focused() == Some(COMPARE) && selected(s).is_some_and(|p| p.strength == 0) {
        tx.focus("pref-strength", tx.focus_visible());
    }
    let sound = &s.preferences.sound;
    if sound.picker.is_none() && sound.watch.is_none() {
        return;
    }
    if s.hidden || !s.library_live() || s.page != Page::Settings {
        close_dropdown(s);
    }
    if s.preferences.dropdown != Some(MODEL) {
        s.preferences.sound.picker = None;
    }
    path::poll(s, tx);
}

pub(super) fn output_name(name: &str) -> &str {
    if name.trim().is_empty() {
        tr!("Unnamed output")
    } else {
        name
    }
}

pub(super) fn using(s: &State, default: bool) -> Option<String> {
    using_output(&s.preferences.sound.output.as_ref()?.output, default)
}

fn using_output(output: &ActiveOutput, default: bool) -> Option<String> {
    let ActiveOutput::Local { name, fallback, .. } = output else {
        return None;
    };
    let name = output_name(name);
    if *fallback {
        Some(tr!("Not connected. Using {}.", name))
    } else {
        default.then(|| tr!("Using {}.", name))
    }
}

fn selected(s: &State) -> Option<&HeadphoneSelection> {
    s.preferences.sound.output.as_ref()?.selection.as_ref()
}

fn panel(key: &str, label: &str, trigger: &str, wide: f32, s: &State) -> El {
    let panel = float::surface(&s.look, pop::CORNER)
        .key(key)
        .role("dialog")
        .label(label)
        .w(wide)
        .padding(8.)
        .focus_return(trigger)
        .modal(true, close_dropdown)
        .modal_wheel_outside(true)
        .anchored_fit(trigger, Side::Bottom, Align::End, 6.)
        .anchored_margin(10.)
        .anchored_in("page-body");
    // Apply menu motion before adding options. Menu autofocus would take
    // the cursor out of the search field on the first result.
    let panel = crate::frosted::Surface::Menu.apply(s, panel);
    motion::pop(panel, s.wheel.reduced.get())
}

fn description(s: &State, state: Option<&HeadphoneState>) -> Row {
    let current = state.and_then(|out| out.selection.as_ref());
    let mut of = Row {
        answers: current.map_or_else(|| s.tr("Choose model"), HeadphoneSelection::display_name),
        turns: true,
        ..Row::default()
    };
    if state.is_some_and(|state| state.newer_file) {
        return of.text(
            s.tr("A newer version saved your headphone settings. You can’t change them here."),
        );
    }
    let output = state.map(|state| &state.output);
    if !matches!(output, Some(out) if out.local_key().is_some()) {
        let (reason, more) = match output {
            Some(ActiveOutput::NetworkSpeaker) => (
                s.tr("Unavailable on network speakers."),
                s.tr("Network playback skips headphone correction. Switch to an output on this PC to use it."),
            ),
            Some(ActiveOutput::Local { .. }) => (
                s.tr("This output can’t be identified."),
                s.tr("To keep each model on the right output, featherplay needs a device it can identify. Try choosing a specific output device."),
            ),
            _ => return of.text(s.tr("Start playback to choose a model.")),
        };
        of.info = Some(Box::new(parts::info::Info::new(more)));
        return of.text(reason);
    }
    if state.is_some_and(|o| o.at_limit) {
        return of.text(tr!(
            "You’ve saved models for {} outputs. To use this one, forget a model on another output.",
            featherplay_store::headphones::MAX_OUTPUTS
        ));
    }
    of.text = match current.map(|p| p.status) {
        Some(Status::MissingCurve) => {
            Some(s.tr("The saved curve is no longer listed. Choose another curve or model."))
        }
        Some(Status::CatalogueUnavailable) => {
            Some(s.tr("The headphone list is unavailable. Your choice is saved."))
        }
        Some(Status::Disabled) => {
            Some(s.tr("Correction is off. Choose the model again to turn it on."))
        }
        _ => None,
    };
    of.safe(BUTTON)
}

pub(super) fn row(f: &Form<'_>, e: &Entry) -> Row {
    let s = f.s;
    let sound = &s.preferences.sound;
    let mut of = description(s, sound.output.as_deref());
    if f.reads || of.safe.is_none() {
        return of;
    }
    let name = &of.answers;
    let open = s.preferences.dropdown == Some(MODEL);
    let label = e.label(s);
    let look = f.look;
    let mut button = target(look, Say::new(BUTTON, &label), false)
        .has_popup(HasPopup::Dialog)
        .expanded(open)
        .a11y_value(name)
        .max_w(f.col.min(340.))
        .shrink()
        .h(32.)
        .radius(16.)
        .pl(12.)
        .pr(8.)
        .gap(6.)
        .fill(if open { look.tone_hover } else { look.tone })
        .hover_fill(look.tone_hover)
        .child(Glyph::Headphones.el(18., look.ink))
        .child(motion::answers(
            parts::say(name, Type::Button, look.ink)
                .key(name)
                .shrink()
                .min_w(0.)
                .help_when_truncated(name),
            f.still,
        ))
        .child(motion::Arrow::new(16.).el(look.ink2, open, f.still));
    if let Some(edge) = look.edge {
        button = button.border(1., edge);
    }
    let mut button = felt(button, 0.97).on_press(picker::show);
    if open && let Some(picker) = &sound.picker {
        button = button.portal("home-popup", picker.view(f));
    }
    of.controls.push(button);
    if let (Some(choice), Some(strength)) = (selected(s), &sound.strength)
        && matches!(
            choice.status,
            Status::Active | Status::Comparing | Status::ZeroStrength
        )
    {
        of.below.push(strength.view(f, choice));
    }
    of
}

impl Strength {
    fn acknowledge(&mut self, choice: &mut HeadphoneSelection) {
        if !matches!(
            choice.status,
            Status::Active | Status::Comparing | Status::ZeroStrength
        ) {
            self.pending.clear();
            return;
        }
        if self.pending.front() == Some(&(choice.strength, choice.comparing)) {
            self.pending.pop_front();
        }
        if let Some(&(level, comparing)) = self.pending.back() {
            choice.strength = level;
            choice.comparing = comparing;
        }
    }

    fn view(&self, f: &Form<'_>, choice: &HeadphoneSelection) -> El {
        let look = f.look;
        let name = f.tr("Strength");
        let label = slots::wide(&name, Type::RowTitle.style(), 0.);
        let number = figures::wide("100%", Type::Time).max(38.);
        let names = [tr!("Original"), tr!("Tuned")];
        let half = names
            .iter()
            .map(|name| slots::wide(name, Type::Button.style(), 12.))
            .fold(73., f32::max)
            .min((f.col - 4.) / 2.);
        let pair = Slots::new([half; 2], 28., 0., f32::INFINITY).inset(2.);
        let room = f.col - label - number - 28.;
        // A short rail makes fine adjustments difficult. Let it have a line
        // of its own on a phone-sized window and with larger text.
        let beside = f.col >= 240. + pair.wide() + 28. && room >= pair.wide() + 128.;
        let width = (room - if beside { pair.wide() + 28. } else { 0. }).max(48.);
        let now = if self.slider.held() {
            percent(self.slider.at())
        } else {
            self.slider.set(f32::from(choice.strength) / 100., &[]);
            choice.strength
        };
        let value = format!("{now}%");
        let slider = slide(
            look,
            Inks::plain(look),
            Kind::Setting,
            Say::new("pref-strength", &name),
            width,
            Range {
                now: now.into(),
                end: 100.,
                step: 1.,
                said: &value,
            },
            &self.slider,
            Shown {
                still: f.still,
                ..Shown::default()
            },
            |s: &mut State| &mut s.preferences.sound.strength.get_or_insert_default().slider,
            slid,
        );
        let level = line()
            .center_y()
            .gap(14.)
            .child(
                parts::say(&name, Type::RowTitle, look.ink)
                    .w(label)
                    .a11y_hidden(),
            )
            .child(slider)
            .child(
                line()
                    .w(number)
                    .justify_end()
                    .child(figures::label(&value, Type::Time, look.ink).a11y_hidden()),
            );
        col()
            .w_full()
            .pt(2.)
            .gap(12.)
            .child(el().w_full().h(1.).fill(look.hair).a11y_hidden())
            .child(
                line()
                    .w_full()
                    .flex_wrap()
                    .justify_end()
                    .center_y()
                    .gap(if beside { 28. } else { 12. })
                    .child(level)
                    .child(compare(f, choice, names, pair)),
            )
    }
}

fn percent(at: f32) -> u8 {
    (at.clamp(0., 1.) * 100.).round() as u8
}

fn slid(s: &mut State, slid: Slid, tx: &mut Tx) {
    let Some(choice) = selected(s) else { return };
    let now = choice.strength;
    let comparing = choice.comparing;
    let Some(strength) = &mut s.preferences.sound.strength else {
        return;
    };
    let next = match slid {
        Slid::Grab => {
            strength.before = (now, comparing);
            return;
        }
        Slid::To(at) | Slid::Release(at) => percent(at),
        Slid::Step(by) => i32::from(now).saturating_add(by).clamp(0, 100) as u8,
        Slid::End(end) => {
            if end {
                100
            } else {
                0
            }
        }
        Slid::Cancel => strength.before.0,
    };
    let restore = matches!(slid, Slid::Cancel).then_some(strength.before.1);
    if next == now && matches!(slid, Slid::To(_)) {
        tx.live_only();
    } else if next != now {
        if !send(s, Edit::SetStrength(next)) {
            return;
        }
        s.preferences.sound.preview(next, comparing && next != 0);
    }
    // Crossing zero turns off Original, even if the drag came back up.
    if let Some(original) = restore
        && next > 0
        && original != comparing
        && send(s, Edit::SetCompare(original))
    {
        s.preferences.sound.preview(next, original);
    }
}

fn compare(f: &Form<'_>, choice: &HeadphoneSelection, names: [&str; 2], slots: Slots) -> El {
    let tuned = !choice.comparing && choice.strength > 0;
    let at = usize::from(tuned);
    let label = tr!("Compare at about the same loudness");
    let can = if choice.strength == 0 {
        Can::No(tr!("No correction at 0%."))
    } else {
        Can::Yes
    };
    let ink = &f.look.answers;
    let base = target(f.look, Say::new(COMPARE, label).can(can), false)
        .role("switch")
        .checked(tuned)
        .a11y_value(names[at])
        .radius(16.)
        .fill(ink.ground)
        .border(1., ink.edge);
    let words = |i: usize, color| {
        line()
            .center()
            .a11y_hidden()
            .child(parts::say(names[i], Type::Button, color))
    };
    let lit = |i| words(i, ink.ink);
    let knob = Ground {
        at,
        el: ink.knob.paint(el().radius(14.)),
        radius: 14.,
        lit: &lit,
    };
    let names = (0..2).map(|i| motion::covered(words(i, f.look.ink2), i == at, f.still));
    let button = slots.row(base, COMPARE, None, Some(knob), f.still, names);
    if let Can::No(reason) = can {
        return button
            .tab_index(-1)
            .keyboard_focus_only()
            .opacity(if f.look.edge.is_some() { 1. } else { 0.58 })
            .help(reason);
    }
    // The device can change between pointer-down and delivery of the press.
    // Remember the output and curve that were on screen.
    let generation = f.s.preferences.sound.generation;
    felt(button, 0.98)
        .hover_fill(f.look.tone_hover)
        .help(if tuned {
            tr!("Switch to Original")
        } else {
            tr!("Switch to Tuned")
        })
        .on_aimed_press(
            move |_| generation,
            move |s, _| {
                if s.preferences.sound.generation == generation
                    && let Some(choice) = selected(s)
                    && choice.strength > 0
                {
                    let original = !choice.comparing;
                    let level = choice.strength;
                    if send(s, Edit::SetCompare(original)) {
                        s.preferences.sound.preview(level, original);
                    }
                }
            },
        )
}
