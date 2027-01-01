//! The meter is armed while the popup is visible. Each read consumes the
//! peak since the previous read, including between two window frames.
use featherplay_audio::LimiterReading;
use featherplay_controller::controller::{
    SoundPath, SoundPathDevice as Device, SoundPathHeadphones as Phones, SoundPathSong,
};
use featherplay_core::tr;
use featherplay_store::{Equalizer, Loudness};
use rune::{Align, El, HasPopup, Tx, WakeKey, el, row as line};

use super::{Action, Entry, Form, HeadphoneAction, Row, State, open_dropdown, panel};
use crate::ui::parts::{self, Glyph, Say, felt, target};
use crate::ui::tokens::Type;
use crate::ui::{figures, motion};

pub(super) const NAME: &str = "Sound path";
const BUTTON: &str = "pref-Sound path";
const WAKE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"snd-path"));
const INTERVAL: f64 = 0.75;

pub(super) struct Watch {
    pub snapshot: Option<Box<SoundPath>>,
    pub next: Option<f64>,
}

fn pause(s: &mut State, tx: &mut Tx) {
    if let Some(watch) = &mut s.preferences.sound.watch
        && watch.next.take().is_some()
    {
        tx.cancel_wake(WAKE);
        s.send(Action::Headphones(HeadphoneAction::WatchSoundPath(false)));
    }
}

fn stop(s: &mut State, tx: &mut Tx) {
    pause(s, tx);
    s.preferences.sound.watch = None;
}

pub(super) fn poll(s: &mut State, tx: &mut Tx) {
    let Some(watch) = &mut s.preferences.sound.watch else {
        return;
    };
    if s.preferences.dropdown != Some(NAME) {
        return stop(s, tx);
    }
    if !tx.window_visible() {
        return pause(s, tx);
    }
    if watch.next.is_some_and(|at| tx.clock() < at) {
        return;
    }
    let next = tx.clock() + INTERVAL;
    tx.wake_at_key(WAKE, next);
    if watch.next.replace(next).is_some() {
        s.send(Action::Headphones(HeadphoneAction::RequestSoundPath));
    } else {
        // Enabling the meter also returns the first fresh reading.
        s.send(Action::Headphones(HeadphoneAction::WatchSoundPath(true)));
    }
}

fn open(s: &mut State, tx: &mut Tx) {
    if s.send(Action::Headphones(HeadphoneAction::WatchSoundPath(true))) {
        let next = tx.clock() + INTERVAL;
        s.preferences.sound.watch = Some(Box::new(Watch {
            snapshot: None,
            next: Some(next),
        }));
        tx.wake_at_key(WAKE, next);
        open_dropdown(s, NAME, tx);
    }
}

pub(in crate::preferences) fn row(f: &Form<'_>, _: &Entry) -> Row {
    if f.reads {
        return Row::default();
    }
    Row::new([link(f.s, f.page, tr!("Open"))]).safe(BUTTON)
}

pub(in crate::preferences) fn button(s: &State, width: f32) -> El {
    link(s, width, tr!("Sound path"))
}

fn link(s: &State, width: f32, text: &str) -> El {
    let look = &s.look;
    let shown = s.preferences.dropdown == Some(NAME);
    let button = target(look, Say::new(BUTTON, tr!("Sound path")), false)
        .has_popup(HasPopup::Dialog)
        .expanded(shown)
        .gap(4.)
        .radius(8.)
        .px(6.)
        .h(32.)
        .hover_fill(look.hover)
        .child(Glyph::Lines.el(18., look.ink2).group_color(look.ink))
        .child(parts::say(text, Type::Button, look.ink2).group_color(look.ink));
    let button = felt(button, 0.97).on_press(open);
    if !shown {
        return button;
    }
    let wide = width.clamp(220., 376.);
    let body =
        panel("sound-path", tr!("Sound path"), BUTTON, wide, s).on_unmount(|s: &mut State, tx| {
            if s.preferences.dropdown != Some(NAME) {
                stop(s, tx);
            }
            tx.live_only();
        });
    let mut list = crate::ui::low_scroll("sound-steps")
        .w_full()
        .px(8.)
        .py(6.)
        .focusable(true)
        .autofocus()
        .no_focus_ring()
        .on_key(|_: &mut State, e, tx| parts::menu::page_key("sound-steps", e, tx))
        .child(parts::words(tr!("Sound path"), Type::SettingTitle, look.ink).mb(12.));
    if let Some(path) = s
        .preferences
        .sound
        .watch
        .as_ref()
        .and_then(|w| w.snapshot.as_ref())
    {
        for (i, (glyph, name, value)) in steps(path, wide).into_iter().enumerate() {
            let peaks = i == 5 && matches!(path.limiter, LimiterReading::Reducing { .. });
            let style = if peaks {
                Type::Button
            } else {
                Type::SecondLine
            };
            let ink = if peaks { look.ink } else { look.ink2 };
            let reading = parts::words(&value, style, ink)
                .wrap_anywhere()
                .align(Align::End)
                .grow(1.)
                .min_w(0.)
                .flex_basis(0.)
                .key(format!("sound-reading-{i}-{value}"));
            let reading = figures::in_line(reading, &value);
            let mut step = line()
                .key(format!("sound-step-{i}"))
                .w_full()
                .center_y()
                .min_h(38.)
                .py(5.)
                .gap(10.)
                .mount_whole()
                .child(glyph.el(20., look.ink))
                .child(parts::say(name, Type::RowTitle, look.ink))
                .child(motion::answers(reading, s.wheel.reduced.get()));
            if i > 0 {
                step = step.child(
                    el().pin(Some(30.), Some(0.), Some(0.), None)
                        .h(1.)
                        .fill(look.hair)
                        .a11y_hidden(),
                );
            }
            if i < 6 {
                step = step.child(
                    el().pin(Some(9.5), None, None, Some(-6.))
                        .size(1., 12.)
                        .fill(look.hair)
                        .a11y_hidden(),
                );
            }
            list = list.child(step);
        }
    } else {
        list = list.child(motion::waiting(parts::words(
            tr!("Loading…"),
            Type::Text,
            look.ink2,
        )));
    }
    button
        .fill(look.hover)
        .portal("home-popup", body.child(list))
}

fn decimal(number: String) -> String {
    number
        .replace('.', tr!("decimal separator" => "."))
        .replace('-', "−")
}

pub(super) fn db(gain: f32) -> String {
    decimal(format!("{gain:.1}\u{a0}dB"))
}

fn detail(name: &str, value: &str, room: f32) -> String {
    if name.trim().is_empty() {
        return value.to_owned();
    }
    let line = format!("{name} · {value}");
    if figures::wide(&line, Type::SecondLine) <= room {
        line
    } else {
        format!("{name}\n{value}")
    }
}

fn rate(name: &str, hz: Option<u32>, room: f32) -> String {
    match hz.filter(|&hz| hz > 0) {
        Some(hz) => detail(
            name,
            &format!("{}\u{a0}kHz", decimal((hz as f64 / 1000.).to_string())),
            room,
        ),
        None => detail(name, tr!("Not known yet"), room),
    }
}

fn source_detail(song: &SoundPathSong, room: f32) -> String {
    let Some(value) = song.format.and_then(crate::controls::stream_format) else {
        return rate(&song.title, song.sample_rate_hz, room);
    };
    detail(&song.title, &rate(&value, song.sample_rate_hz, room), room)
}

fn steps(path: &SoundPath, wide: f32) -> [(Glyph, &'static str, String); 7] {
    // Panel and list insets, the icon, two gaps and the translated label.
    let room =
        |label| wide - 32. - 20. - 20. - parts::slots::wide(label, Type::RowTitle.style(), 0.);
    let source = tr!("Source");
    let headphones = tr!("Headphones");
    let device_label = tr!("Device");
    let song = path.song.as_ref().map_or_else(
        || tr!("Nothing playing").to_owned(),
        |song| source_detail(song, room(source)),
    );
    let model = |name: &str, value: &str| detail(name, value, room(headphones));
    let phones = match &path.headphones {
        Phones::Active {
            display_name,
            strength,
            effective_preamp_db,
        } => {
            let mut value = format!("{strength}%");
            if let Some(gain) = effective_preamp_db {
                value.push_str(&format!("\u{a0}·\u{a0}{}", db(*gain)));
            }
            model(display_name, &value)
        }
        Phones::Comparing { display_name, .. } => model(display_name, tr!("Original")),
        Phones::ZeroStrength { display_name } => model(display_name, "0%"),
        Phones::Disabled => tr!("Off").to_owned(),
        Phones::MissingCurve { display_name } => model(display_name, tr!("No correction")),
        Phones::UnavailableOnNetworkSpeaker => tr!("Network speaker").to_owned(),
        Phones::None => tr!("No correction").to_owned(),
    };
    let eq = match path.equalizer {
        Equalizer::Off => tr!("Off"),
        Equalizer::Bass => tr!("Bass"),
        Equalizer::Treble => tr!("Treble"),
        Equalizer::Vocal => tr!("Vocal"),
        Equalizer::Custom => tr!("Custom"),
    };
    let loud = &path.loudness;
    let mut loudness = Vec::new();
    if loud.match_volumes {
        loudness.push(match loud.song_gain_db {
            Some(0.0) => tr!("Matched").to_owned(),
            Some(gain) => db(gain),
            None => tr!("Not known yet").to_owned(),
        });
    }
    if loud.compressor != Loudness::Off {
        let amount = if loud.compressor == Loudness::Light {
            tr!("Light")
        } else {
            tr!("Strong")
        };
        loudness.push(tr!("Compression · {}", amount));
    }
    if loudness.is_empty() {
        loudness.push(tr!("Off").to_owned());
    }
    let limiter = match path.limiter {
        LimiterReading::Off => tr!("Off").to_owned(),
        LimiterReading::Ready => tr!("Ready").to_owned(),
        LimiterReading::Reducing { reduction_db } => tr!("Reducing peaks · {}", db(reduction_db)),
    };
    let device = match &path.device {
        Device::Local {
            name,
            sample_rate_hz,
            fallback,
        } => {
            let name = super::output_name(name);
            let device = if *fallback {
                tr!("Fallback · {}", name)
            } else {
                name.to_owned()
            };
            rate(&device, Some(*sample_rate_hz), room(device_label))
        }
        Device::NetworkSpeaker { name } if name.is_empty() => tr!("Network speaker").to_owned(),
        Device::NetworkSpeaker { name } => name.clone(),
        Device::None => tr!("No output").to_owned(),
    };
    [
        (Glyph::Note, source, song),
        (Glyph::Headphones, headphones, phones),
        (Glyph::Settings, tr!("Equalizer"), eq.to_owned()),
        (Glyph::Lines, tr!("Loudness"), loudness.join(" · ")),
        (
            Glyph::Volume,
            tr!("Volume"),
            format!("{}%", path.volume_percent),
        ),
        (Glyph::Stats, tr!("Limiter"), limiter),
        (Glyph::Speaker, device_label, device),
    ]
}
