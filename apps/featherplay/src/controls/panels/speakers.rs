//! Play on and the output choices shared with Sound settings.
use featherplay_controller::controller::{
    Action, Change, LostWhy, Speaker, SpeakerAction, SpeakerOutput,
};
use featherplay_controller::task;
use featherplay_core::tr;
use rune::{El, col};

use super::{active, close, play_on};
use crate::messages::{Message, Topic};
use crate::ui::parts::menu::{self, Row};
use crate::ui::parts::pop::Entry as _;
use crate::ui::parts::{self, Glyph, Say};
use crate::ui::tokens::Type;
use crate::{Page, State, preferences};

#[derive(Default)]
pub(crate) struct SpeakerUi {
    pub(super) answered: bool,
    told_delay: bool,
    asked_back: bool,
    /// The bar no longer tells that a speaker was lost.
    lost: bool,
}

impl SpeakerUi {
    pub(super) fn opened(&mut self) {
        self.answered = false;
        self.lost = true;
    }

    pub(in crate::controls) fn see_lost(&mut self) {
        self.lost = true;
    }

    pub(in crate::controls) fn seen_lost(&self) -> bool {
        self.lost
    }
}

pub(crate) fn active_speaker(s: &State) -> Option<&str> {
    active(&s.controls.speakers.as_ref()?.output)
}

pub(crate) fn network_speakers(s: &State) -> &[Speaker] {
    s.controls
        .speakers
        .as_ref()
        .filter(|_| s.settings.find_speakers)
        .map_or(&[], |state| &state.speakers)
}

pub(crate) fn pick_device(s: &mut State, id: Option<String>) {
    if active_speaker(s).is_some() {
        if !s.send(Action::Speakers(SpeakerAction::Disconnect)) {
            return;
        }
        s.controls.speaker_ui.asked_back = true;
    }
    if s.settings.output_device != id {
        preferences::save(s, Change::OutputDevice(id));
    }
}

pub(crate) fn pick_speaker(s: &mut State, id: &str) {
    if active_speaker(s) != Some(id) && network_speakers(s).iter().any(|speaker| speaker.id == id) {
        s.send(Action::Speakers(SpeakerAction::Connect(id.to_owned())));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpeakerNotice {
    Resume,
    Pause,
    Why,
}

pub(super) fn changed(s: &mut State, output: &SpeakerOutput) {
    s.withdraw_of(Topic::Speaker);
    let said = |text| Message::new(text).glyph(Glyph::Speaker);
    let ui = &mut s.controls.speaker_ui;
    ui.lost = false;
    let asked_back = ui.asked_back;
    if matches!(output, SpeakerOutput::ThisPc | SpeakerOutput::Lost { .. }) {
        ui.asked_back = false;
    }
    match output {
        SpeakerOutput::Playing { name, .. } if !ui.told_delay => {
            ui.told_delay = true;
            s.tell(said(tr!("Playing on {}. It's a few seconds behind.", name)));
        }
        SpeakerOutput::ThisPc if asked_back => {
            s.tell(said(tr!("Playing on this PC").to_owned()));
        }
        SpeakerOutput::Lost { name, why } => {
            let (message, action) = if *why != LostWhy::Gone {
                (
                    tr!("Couldn't reach {}. Still playing here.", name),
                    SpeakerNotice::Why,
                )
            } else if s.settings.keep_playing_on_output_device_change
                && s.player.as_ref().is_some_and(|p| p.playing)
            {
                (
                    tr!("{} stopped answering. Playing on this PC.", name),
                    SpeakerNotice::Pause,
                )
            } else {
                (
                    tr!("{} stopped answering. Paused on this PC.", name),
                    SpeakerNotice::Resume,
                )
            };
            let message = said(message).failed().topic(Topic::Speaker);
            let name = s.tr(match action {
                SpeakerNotice::Resume => "Resume",
                SpeakerNotice::Pause => "Pause",
                SpeakerNotice::Why => "Why?",
            });
            let act = move |s: &mut State| answer(s, action);
            s.tell(message.button("speaker-notice", name, true, act));
        }
        _ => {}
    }
}

fn answer(s: &mut State, action: SpeakerNotice) {
    if action == SpeakerNotice::Why {
        play_on(s);
    } else if s
        .player
        .as_ref()
        .is_some_and(|p| p.current.is_some() && p.playing == (action == SpeakerNotice::Pause))
    {
        s.send(Action::Toggle);
    }
}

fn output_row(s: &State, key: &str, name: &str, checked: bool, detail: Option<String>) -> El {
    let row = Row {
        small: detail.as_deref().unwrap_or(""),
        chosen: Some(checked),
        ..Row::default()
    };
    menu::item(&s.look, Say::new(key, name), row)
}

/// A line between the rows that is read and not pressed.
fn told(s: &State, key: &str, text: &str) -> El {
    let line = parts::words(text, Type::SecondLine, s.look.ink2);
    col().key(key).w_full().px(10.).py(4.).child(line)
}

/// The row of what plays now.
pub(super) fn choice(s: &State) -> String {
    if let Some(id) = active_speaker(s) {
        return format!("play-speaker-{id}");
    }
    let id = s.settings.output_device.as_ref();
    id.map_or("play-local".into(), |id| format!("play-device-{id}"))
}

fn local(s: &State) -> Vec<El> {
    let selected = s.settings.output_device.as_deref();
    let using_pc = active_speaker(s).is_none();
    let device = |id: Option<&str>, name: &str, detail| {
        let key = id.map_or("play-local".into(), |id| format!("play-device-{id}"));
        let item = output_row(s, &key, name, using_pc && selected == id, detail);
        let id = id.map(str::to_owned);
        item.on_entry(move |s: &mut State, _| {
            pick_device(s, id.clone());
            close(s);
        })
    };
    let mut list = vec![
        menu::sub(&s.look, &s.tr("This PC")),
        device(None, &s.tr("System default"), None),
    ];
    let devices = preferences::devices(s);
    for d in devices {
        list.push(device(Some(&d.id), &d.name, None));
    }
    if let Some(id) = selected
        && !devices.iter().any(|d| d.id == id)
    {
        let detail = Some(s.tr("Not connected"));
        list.push(device(Some(id), id, detail));
    }
    list
}

fn speaker_row(s: &State, id: &str, name: &str, output: &SpeakerOutput) -> El {
    let selected = active(output) == Some(id);
    let connecting = selected && matches!(output, SpeakerOutput::Connecting { .. });
    let detail = selected.then(|| {
        s.tr(if connecting {
            "Connecting…"
        } else {
            "A few seconds behind"
        })
    });
    let item = output_row(s, &format!("play-speaker-{id}"), name, selected, detail);
    let id = id.to_owned();
    item.on_entry(move |s: &mut State, _| {
        if !connecting {
            pick_speaker(s, &id);
            close(s);
        }
    })
}

fn hint(output: &SpeakerOutput) -> Option<LostWhy> {
    match output {
        SpeakerOutput::Lost { why, .. } if *why != LostWhy::Gone => Some(*why),
        _ => None,
    }
}

fn help(s: &mut State) {
    let Some(page) = s
        .controls
        .speakers
        .as_ref()
        .and_then(|state| hint(&state.output))
        .and_then(LostWhy::help_page)
    else {
        return;
    };
    close(s);
    if !cfg!(feature = "probe") {
        let post = s.post();
        task::blocking_detached(&s.transport.runtime, move || {
            if featherplay_platform::open::url(page).is_err() {
                post.send(|s| s.notice(s.tr("Couldn't open the link.")));
            }
        });
    }
}

fn network(s: &State, list: &mut Vec<El>) {
    let output = s
        .controls
        .speakers
        .as_ref()
        .map_or(&SpeakerOutput::ThisPc, |state| &state.output);
    let found = network_speakers(s);
    list.push(menu::sub(&s.look, &s.tr("On your network")));
    for speaker in found {
        list.push(speaker_row(s, &speaker.id, &speaker.name, output));
    }
    // A renderer can still be playing even when it misses a discovery scan.
    if let SpeakerOutput::Connecting { id, name } | SpeakerOutput::Playing { id, name, .. } = output
        && !found.iter().any(|speaker| speaker.id == *id)
    {
        list.push(speaker_row(s, id, name, output));
    }
    let reason = hint(output);
    if found.is_empty() && active(output).is_none() {
        if !s.controls.speaker_ui.answered {
            list.push(told(s, "play-looking", &s.tr("Looking for speakers…")));
        } else if reason.is_none() {
            list.push(told(s, "play-empty", &s.tr("No speakers found")));
            let same = s.tr("They need to be on the same network as this PC.");
            list.push(told(s, "play-network", &same));
        }
    }
    if let Some(why) = reason {
        list.push(told(s, "play-why", &s.tr(why.message())));
        if why.help_page().is_some() {
            let name = s.tr("Open firewall settings");
            let say = Say::new("play-help", &name);
            list.push(menu::item(&s.look, say, Row::default()).on_entry(|s, _| help(s)));
        }
    }
}

pub(super) fn view(s: &State) -> Vec<El> {
    let mut list = local(s);
    if s.settings.find_speakers {
        network(s, &mut list);
    }
    let row = |key: &str, name: &str, glyph, page| {
        let row = Row {
            glyph: Some(glyph),
            ..Row::default()
        };
        menu::item(&s.look, Say::new(key, name), row).on_entry(move |s: &mut State, _| {
            close(s);
            s.navigate(page);
        })
    };
    list.push(menu::line(&s.look));
    let name = s.tr("Settings");
    list.push(row("play-settings", &name, Glyph::Settings, Page::Settings));
    if s.live().is_none() {
        let name = s.tr("Listen together");
        list.push(row("play-room", &name, Glyph::People, Page::Room));
    }
    list
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use featherplay_controller::controller::{AccountAction, SpeakersState, UiEvent};
    use rune::{Env, Key, Runtime, tooling::HeadlessScopeGuard};

    fn window() -> Runtime<State> {
        let mut s = crate::probe::start("still-home", true).unwrap();
        s.settings.find_speakers = true;
        let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        rt
    }

    fn report(rt: &mut Runtime<State>, output: SpeakerOutput, searching: bool) {
        rt.update(|s, _| {
            s.event(UiEvent::Speakers(SpeakersState {
                output,
                searching,
                speakers: Vec::new(),
            }))
        });
        rt.frame(0.);
    }

    fn lost(why: LostWhy) -> SpeakerOutput {
        SpeakerOutput::Lost {
            name: "Kitchen".into(),
            why,
        }
    }

    #[test]
    fn lost_speaker_controls_never_reverse_a_later_playback_change() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window();
        let mut actions = rt.state.transport.capture_actions();
        for keep in [false, true] {
            for playing in [false, true] {
                report(&mut rt, SpeakerOutput::ThisPc, false);
                rt.state.settings.keep_playing_on_output_device_change = keep;
                rt.state.player.as_mut().unwrap().playing = true;
                report(&mut rt, lost(LostWhy::Gone), false);
                let expected = if keep { "Pause" } else { "Resume" };
                let act = rt.find_by_role_in("notice", "button", expected);
                assert_eq!(act.unwrap().key.as_deref(), Some("speaker-notice"));
                rt.state.player.as_mut().unwrap().playing = playing;
                rt.click("speaker-notice");
                assert_eq!(
                    matches!(actions.try_recv(), Ok(Action::Toggle)),
                    keep == playing
                );
                assert!(!rt.state.tells_of(Topic::Speaker));
            }
        }
    }

    #[test]
    fn failed_handoff_explains_why_during_search_and_only_links_to_available_help() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window();
        for why in [LostWhy::Refused, LostWhy::Unfetched] {
            report(&mut rt, lost(why), false);
            assert!(rt.find_by_role("button", "Why?").is_ok());
            rt.click("speaker-notice");
            report(&mut rt, lost(why), true);
            assert!(!rt.state.tells_of(Topic::Speaker));
            assert!(rt.find("play-why").is_some());
            assert_eq!(rt.find("play-help").is_some(), why.help_page().is_some());
            rt.key(Key::Escape.into());
        }
    }

    #[cfg(windows)]
    #[test]
    fn play_on_help_can_be_reached_and_opened_by_keyboard() {
        use crate::probe::press;
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window();
        report(&mut rt, lost(LostWhy::Unfetched), false);
        rt.update(|_, tx| tx.focus("more", true));
        rt.frame(0.);
        press(&mut rt, Key::Enter);
        press(&mut rt, Key::Down);
        assert_eq!(rt.presented_focus_key(), Some("more-play-on"));
        press(&mut rt, Key::Enter);
        press(&mut rt, Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some("more-play-on"));
        press(&mut rt, Key::Enter);
        press(&mut rt, Key::End);
        press(&mut rt, Key::Up);
        press(&mut rt, Key::Up);
        assert_eq!(rt.presented_focus_key(), Some("play-help"));
        press(&mut rt, Key::Enter);
        rt.frame(0.25);
        assert!(rt.find("bar-popup").is_none());
        assert_eq!(rt.presented_focus_key(), Some("more"));
    }

    #[test]
    fn repeat_search_keeps_the_last_answer_and_a_missing_active_output() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window();
        rt.click("more");
        rt.click("more-play-on");
        assert!(
            rt.find("bar-popup").is_some(),
            "focus {:?}",
            rt.presented_focus_key()
        );
        for (searching, looking) in [(true, true), (false, false), (true, false)] {
            report(&mut rt, SpeakerOutput::ThisPc, searching);
            assert_eq!(
                rt.find("play-looking").is_some(),
                looking,
                "searching {searching}, answered {}, popup {:?}, speakers {:?}",
                rt.state.controls.speaker_ui.answered,
                rt.presented("bar-popup"),
                rt.state.controls.speakers,
            );
            assert_eq!(rt.find("play-empty").is_some(), !looking);
        }
        // Back in More.
        rt.key(Key::Escape.into());
        rt.click("more-play-on");
        report(&mut rt, SpeakerOutput::ThisPc, true);
        assert!(rt.find("play-looking").is_some());
        let playing = SpeakerOutput::Playing {
            id: "tv".into(),
            name: "Kitchen".into(),
            volume: None,
        };
        report(&mut rt, playing.clone(), false);
        assert!(rt.find("play-speaker-tv").is_some());
        assert!(rt.find("play-empty").is_none());
        assert!(rt.state.said().unwrap().contains("Kitchen"));
        let mut actions = rt.state.transport.capture_actions();
        rt.state.settings.output_device = Some("previous".into());
        rt.click("play-local");
        assert!(matches!(
            actions.try_recv(),
            Ok(Action::Speakers(SpeakerAction::Disconnect))
        ));
        assert!(matches!(
            actions.try_recv(),
            Ok(Action::Account(AccountAction::Set(Change::OutputDevice(
                None
            ))))
        ));
        assert!(matches!(
            actions.try_recv(),
            Ok(Action::Speakers(SpeakerAction::StopDiscovery))
        ));
        report(&mut rt, SpeakerOutput::ThisPc, false);
        assert_eq!(rt.state.said().unwrap(), "Playing on this PC");
        rt.state.dismiss_notice();
        report(&mut rt, playing, false);
        assert_eq!(rt.state.said(), None, "delay already announced");
    }
}
