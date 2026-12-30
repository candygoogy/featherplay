//! The meter is armed for the lifetime of the popup. Each read consumes the
//! peak since the previous read, including between two window frames.
use featherplay_audio::LimiterReading;
use featherplay_controller::controller::{
    SoundPath, SoundPathDevice as Device, SoundPathHeadphones as Phones,
};
use featherplay_core::tr;
use featherplay_store::{Equalizer, Loudness};
use rune::{Align, El, HasPopup, Tx, WakeKey, el, row as line};

use super::{Edit, Entry, Form, Row, State, open_dropdown, panel, send};
use crate::ui::parts::{self, Glyph, Say, felt, target};
use crate::ui::tokens::Type;
use crate::ui::{figures, motion};

pub(super) const NAME: &str = "Sound path";
const BUTTON: &str = "pref-Sound path";
const WAKE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"snd-path"));
const INTERVAL: f64 = 0.75;

pub(super) struct Watch {
    pub snapshot: Option<Box<SoundPath>>,
    next: f64,
}

fn stop(s: &mut State, tx: &mut Tx) {
    if s.preferences.sound.watch.take().is_some() {
        tx.cancel_wake(WAKE);
        send(s, Edit::WatchSoundPath(false));
    }
}

pub(super) fn poll(s: &mut State, tx: &mut Tx) {
    let Some(watch) = &mut s.preferences.sound.watch else {
        return;
    };
    if s.preferences.dropdown != Some(NAME) {
        return stop(s, tx);
    }
    if tx.clock() >= watch.next {
        watch.next = tx.clock() + INTERVAL;
        tx.wake_at_key(WAKE, watch.next);
        send(s, Edit::RequestSoundPath);
    }
}

fn open(s: &mut State, tx: &mut Tx) {
    if send(s, Edit::WatchSoundPath(true)) {
        let next = tx.clock() + INTERVAL;
        s.preferences.sound.watch = Some(Box::new(Watch {
            snapshot: None,
            next,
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
    let body = panel(
        "sound-path",
        tr!("Sound path"),
        BUTTON,
        width.clamp(220., 376.),
        s,
    )
    .on_unmount(|s: &mut State, tx| {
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
        .child(parts::words(tr!("Sound path"), Type::SettingTitle, look.ink).mb(12.));
    if let Some(path) = s
        .preferences
        .sound
        .watch
        .as_ref()
        .and_then(|w| w.snapshot.as_ref())
    {
        for (i, (glyph, name, value)) in steps(path).into_iter().enumerate() {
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

fn rate(name: &str, hz: Option<u32>) -> String {
    match hz.filter(|&hz| hz > 0) {
        Some(hz) => format!("{name} · {} kHz", decimal((hz as f64 / 1000.).to_string())),
        None => name.to_owned(),
    }
}

fn steps(path: &SoundPath) -> [(Glyph, &'static str, String); 7] {
    let song = path.song.as_ref().map_or_else(
        || tr!("Nothing playing").to_owned(),
        |song| rate(&song.title, song.sample_rate_hz),
    );
    let phones = match &path.headphones {
        Phones::Active {
            display_name,
            strength,
            effective_preamp_db,
        } => {
            let mut name = format!("{display_name} · {strength}%");
            if let Some(gain) = effective_preamp_db {
                name.push_str(&format!("\u{a0}·\u{a0}{}", db(*gain)));
            }
            name
        }
        Phones::Comparing { display_name, .. } => format!("{display_name} · {}", tr!("Original")),
        Phones::ZeroStrength { display_name } => format!("{display_name} · 0%"),
        Phones::Disabled => tr!("Off").to_owned(),
        Phones::MissingCurve { display_name } => {
            format!("{display_name} · {}", tr!("No correction"))
        }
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
        loudness.push(
            loud.song_gain_db
                .map_or_else(|| tr!("Matched").to_owned(), db),
        );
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
            let device = rate(name, Some(*sample_rate_hz));
            if *fallback {
                tr!("Fallback · {}", device)
            } else {
                device
            }
        }
        Device::NetworkSpeaker { name } if name.is_empty() => tr!("Network speaker").to_owned(),
        Device::NetworkSpeaker { name } => name.clone(),
        Device::None => tr!("No output").to_owned(),
    };
    [
        (Glyph::Note, tr!("Song"), song),
        (Glyph::Headphones, tr!("Headphones"), phones),
        (Glyph::Settings, tr!("Equalizer"), eq.to_owned()),
        (Glyph::Lines, tr!("Loudness"), loudness.join(" · ")),
        (
            Glyph::Volume,
            tr!("Volume"),
            format!("{}%", path.volume_percent),
        ),
        (Glyph::Stats, tr!("Limiter"), limiter),
        (Glyph::Speaker, tr!("Device"), device),
    ]
}
