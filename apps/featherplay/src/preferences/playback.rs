//! How it sounds and where it plays: the balance, the devices and who is left
//! out.

use featherplay_controller::controller::{Action, Change};
use featherplay_controller::task;
use featherplay_core::model::ArtistRef;
use featherplay_core::{tr, trn};
use featherplay_store::{Equalizer, Settings, StreamingQuality};
use rune::{El, GrowthSpec, Tx, col, el, row};

use super::equalizer;
use super::form::{Answer, Form, Note, Row};
use super::table::Entry;
use super::{Open, State, save};
use crate::controls;
use crate::ui::parts::slide::{Kind, Range, Shown, Slid, Slide, slide};
use crate::ui::parts::{self, Inks, Say, choice};
use crate::ui::tokens::Type;

pub(super) fn refresh(s: &mut State) {
    super::headphones::refresh(s);
    scan(s);
}

pub(super) fn scan(s: &mut State) {
    if cfg!(feature = "probe") || s.preferences.scanning {
        return;
    }
    s.preferences.scanning = true;
    let post = s.post();
    task::blocking_detached(&s.transport.runtime, move || {
        let devices = featherplay_audio::output_devices();
        post.send(move |s: &mut State| {
            s.preferences.devices = devices;
            s.preferences.scanning = false;
        });
    });
}

pub(super) fn quality(f: &Form<'_>, e: &Entry) -> Row {
    use StreamingQuality::{High, Premium, Standard};

    let s = f.s;
    let premium = match (s.signed_in, s.account.premium) {
        (false, _) => Note::Needs(f.tr("Sign in with Premium")),
        (true, Some(true)) => Note::End(f.tr("256 kbps")),
        // Not known without a connection: what was chosen stays.
        (true, None) if s.settings.streaming_quality == Premium => Note::End(f.tr("256 kbps")),
        (true, _) => Note::Needs(f.tr("Needs YouTube Music Premium")),
    };
    let now = match s.settings.streaming_quality {
        Premium if matches!(premium, Note::Needs(_)) => High,
        quality => quality,
    };
    let answers = [
        (Premium, f.tr("Premium"), premium),
        (High, f.tr("High"), Note::End(f.tr("up to 160 kbps"))),
        (Standard, f.tr("Standard"), Note::End(f.tr("128 kbps"))),
    ]
    .into_iter()
    .map(|(value, label, note)| Answer {
        note: Some(note),
        stands_in: value == now && now != s.settings.streaming_quality,
        ..Answer::new(value, label)
    })
    .collect();
    let mut row = f
        .answers(e, Some(now), None, answers, |s, value| {
            if value != Premium || s.signed_in && s.account.premium == Some(true) {
                save(s, Change::StreamingQuality(value));
            }
        })
        .turns();
    if now == Premium {
        row.text =
            Some(f.tr("Songs are requested with your account. If that fails, they play in High."));
    }
    row
}

#[derive(Clone, PartialEq)]
enum Output {
    Pc(Option<String>),
    Speaker(String),
}

pub(super) fn output(f: &Form<'_>, e: &Entry) -> Row {
    let s = f.s;
    let selected = s.settings.output_device.as_deref();
    let speaker = controls::active_speaker(s);
    let devices = super::devices(s);
    let mut answers = vec![Answer {
        head: Some(f.tr("This PC")),
        ..Answer::new(Output::Pc(None), f.tr("System default"))
    }];
    answers.extend(devices.iter().map(|d| Answer {
        id: Some(format!("pc-{}", d.id)),
        ..Answer::new(
            Output::Pc(Some(d.id.clone())),
            super::headphones::output_name(&d.name).to_owned(),
        )
    }));
    let gone = selected.filter(|id| !devices.iter().any(|d| d.id == *id));
    if let Some(id) = gone {
        answers.push(Answer {
            id: Some(format!("pc-{id}")),
            note: Some(Note::Below(f.tr("Not connected"))),
            ..Answer::new(Output::Pc(Some(id.to_owned())), id.to_owned())
        });
    }
    for (i, speaker) in controls::network_speakers(s).iter().enumerate() {
        answers.push(Answer {
            id: Some(format!("speaker-{}", speaker.id)),
            head: (i == 0).then(|| f.tr("On your network")),
            ..Answer::new(Output::Speaker(speaker.id.clone()), speaker.name.clone())
        });
    }
    let now = match speaker {
        Some(id) => Output::Speaker(id.to_owned()),
        None => Output::Pc(selected.map(str::to_owned)),
    };
    // A list also when there are three of them: names of devices are long.
    let said = answers
        .iter()
        .find(|a| a.value == now)
        .map_or_else(|| f.tr("System default"), |a| a.label.clone());
    let mut row = f.answers(
        e,
        Some(now),
        Some(said),
        answers,
        |s, output| match output {
            Output::Pc(id) => controls::pick_device(s, id),
            Output::Speaker(id) => controls::pick_speaker(s, &id),
        },
    );
    if s.preferences.scanning {
        if let Some(value) = row.controls.pop() {
            row.controls.push(value.busy(true));
        }
        row.text = Some(f.tr("Searching…"));
    } else {
        if speaker.is_none()
            && let Some(using) = super::headphones::using(s, selected.is_none())
        {
            row.text = Some(using);
        } else if gone.is_some() && speaker.is_none() {
            row.text = Some(
                f.tr("Not connected now. Playback moves to the system default until it's back."),
            );
        }
        let refresh = f.word("pref-devices-refresh", &f.tr("Refresh"), refresh);
        row.controls.insert(0, refresh);
    }
    row
}

/// A setting with nothing in its middle, and as much to either side.
#[derive(Clone, Copy)]
pub(super) enum Level {
    Band(usize),
    Balance,
}

impl Level {
    pub(super) fn most(self) -> i8 {
        match self {
            Self::Band(_) => Equalizer::MAX_DB,
            Self::Balance => Settings::BALANCE_MAX,
        }
    }

    fn now(self, p: &Settings) -> i8 {
        match self {
            Self::Band(i) => equalizer::now(p, i),
            Self::Balance => p.balance,
        }
    }

    fn set(self, p: &Settings, value: i8) -> Change {
        let value = value.clamp(-self.most(), self.most());
        match self {
            Self::Balance => Change::Balance(value),
            Self::Band(i) => equalizer::moved(p, i, value),
        }
    }

    pub(super) fn at(self, value: i8) -> f32 {
        (f32::from(value) / f32::from(self.most()) + 1.) * 0.5
    }

    /// The nearest step. The middle holds a little.
    pub(super) fn value(self, at: f32) -> i8 {
        let value = (at * 2. - 1.) * f32::from(self.most());
        if value.abs() < 0.7 {
            0
        } else {
            value.round() as i8
        }
    }

    /// It is heard while it moves. Home is the middle, as the far end would leave
    /// one side or a whole band without a sound.
    pub(super) fn slid(self, s: &mut State, slid: Slid, tx: &mut Tx) {
        let p = &s.settings;
        let now = self.now(p);
        let next = match slid {
            Slid::Release(at) => self.value(at),
            Slid::To(at) => {
                let next = self.value(at);
                if next == now {
                    tx.live_only();
                }
                next
            }
            // A page key would go ten steps at once.
            Slid::Step(by) => {
                let by = if by.abs() < 10 { by } else { 3 * by.signum() };
                now.saturating_add(by as i8)
            }
            Slid::End(true) => self.most(),
            Slid::End(false) => 0,
            Slid::Grab => {
                s.preferences.slides.was = Some(self.whole(p));
                return;
            }
            Slid::Cancel => {
                if let Some(was) = s.preferences.slides.was.take() {
                    save(s, was);
                }
                return;
            }
        };
        if next != now {
            let change = self.set(p, next);
            if let Self::Band(_) = self {
                equalizer::keep(s);
            }
            save(s, change);
        }
    }

    /// All that a move of it changes, as it is now.
    fn whole(self, p: &Settings) -> Change {
        match self {
            Self::Balance => Change::Balance(p.balance),
            Self::Band(_) => Change::Equalizer(p.equalizer, p.equalizer_bands),
        }
    }

    /// Where it stands, also while it is held.
    fn follow(self, s: &State, slide: &Slide) -> i8 {
        if slide.held() {
            return self.value(slide.at());
        }
        let now = self.now(&s.settings);
        slide.set(self.at(now), &[]);
        now
    }
}

/// The sliders of the page.
#[derive(Default)]
pub(super) struct Slides {
    balance: Slide,
    pub curve: equalizer::Curve,
    pub hue: Slide,
    /// What was set before one was taken in the hand, for when that is called off.
    was: Option<Change>,
    /// The colour in the hand, which the window has on.
    pub tried: Option<featherplay_store::AccentColour>,
}

pub(super) fn balance(f: &Form<'_>, e: &Entry) -> Row {
    let slider = &f.s.preferences.slides.balance;
    let now = Level::Balance.follow(f.s, slider);
    let share = u32::from(now.unsigned_abs()) * 100 / Settings::BALANCE_MAX as u32;
    let said = match now {
        0 => f.tr("Centre"),
        1.. => tr!("{}% right", share),
        _ => tr!("{}% left", share),
    };
    let key = format!("pref-{}", e.name);
    let label = e.label(f.s);
    let range = Range {
        now: now.into(),
        end: Settings::BALANCE_MAX.into(),
        step: 1.,
        said: &said,
    };
    let shown = Shown {
        still: f.still,
        ..Shown::default()
    };
    let slider = slide(
        f.look,
        Inks::plain(f.look),
        Kind::Sides,
        Say::new(&key, &label),
        if f.col < 500. { 140. } else { 160. },
        range,
        slider,
        shown,
        |s: &mut State| &mut s.preferences.slides.balance,
        |s: &mut State, slid, tx| Level::Balance.slid(s, slid, tx),
    );
    let end = |side: &str, whole: &'static str| {
        parts::say(side, Type::Time, f.look.ink2)
            .help(f.tr(whole))
            .a11y_hidden()
    };
    let line = row().gap(6.).center_y();
    let line = line
        .child(end(tr!("balance" => "L"), "Left"))
        .child(slider)
        .child(end(tr!("balance" => "R"), "Right"));
    // The slider announces its own value. Keep the row's instructions
    // visible and attached to the control as its description.
    let value = parts::say(&said, Type::Time, f.look.ink2).a11y_hidden();
    Row::new([col().items_center().child(line).child(value)]).safe(key)
}

const ARTIST: f32 = 44.;

pub(super) fn blocked(f: &Form<'_>, e: &Entry) -> Row {
    let artists = &f.s.filters.artists;
    if artists.is_empty() {
        return Row::default()
            .text(f.tr("None yet. Block an artist from a song's menu or the artist's page."));
    }
    let n = artists.len();
    let count = trn!("{n} artist" | "{n} artists" % n);
    let open = f.s.preferences.open == Some(Open::Blocked);
    let (key, label) = (format!("pref-{}", e.name), e.label(f.s));
    let fold = choice::disclosure(f.look, Say::new(&key, &label), &count, open, f.still)
        .mr(-8.)
        .on_press(|s: &mut State| super::editor::turn(s, Open::Blocked));
    let list = open.then(|| {
        // The newest first.
        let nth = |s: &State, i: usize| -> Option<ArtistRef> {
            let all = &s.filters.artists;
            all.len()
                .checked_sub(i + 1)
                .and_then(|i| all.get(i))
                .cloned()
        };
        col()
            .key("pref-blocked")
            .role("list")
            .label(&label)
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                n,
                ARTIST,
                move |s: &State, i| {
                    nth(s, i)
                        .map_or_else(String::new, |a| {
                            format!("pref-blocked-{:?}-{}", a.id, a.name)
                        })
                        .into()
                },
                move |s: &State, i| nth(s, i).map_or_else(el, |a| artist(s, a)),
            )
    });
    Row::new([fold]).under(list).safe(key)
}

fn artist(s: &State, artist: ArtistRef) -> El {
    let look = &s.look;
    let label = format!("{}, {}", s.tr("Unblock artist"), artist.name);
    let key = format!("pref-unblock-{:?}-{}", artist.id, artist.name);
    let name = s.tr("Unblock");
    row()
        .role("listitem")
        .w_full()
        .h(ARTIST)
        .gap(12.)
        .center_y()
        .child(
            parts::say(&artist.name, Type::Text, look.ink)
                .grow(1.)
                .flex_basis(0.)
                .help_when_truncated(&artist.name),
        )
        .child(
            parts::button::words(Inks::plain(look), look, Say::new(&key, &name), false)
                .label(label)
                .focus_return("pref-Blocked artists")
                .on_press(move |s: &mut State| {
                    if s.filters.blocks(&artist) {
                        s.send(Action::BlockArtist(artist.clone(), false));
                    }
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::equalizer::preset;
    use super::*;

    #[test]
    fn repeat_edits_preserve_and_bound_the_custom_curve() {
        let mut p = Settings {
            equalizer: Equalizer::Bass,
            ..Settings::default()
        };
        preset(&p, Equalizer::Custom).apply(&mut p);
        assert_eq!(p.equalizer_bands, [8, 0, 0, 0, 0]);
        for by in [1, -1] {
            for _ in 0..30 {
                for level in [Level::Band(0), Level::Balance] {
                    let next = level.now(&p) + by;
                    level.set(&p, next).apply(&mut p);
                    let now = level.now(&p);
                    assert_eq!(level.value(level.at(now)), now);
                }
            }
            assert_eq!(p.balance, by * Settings::BALANCE_MAX);
            assert_eq!(p.equalizer_bands, [by * Equalizer::MAX_DB, 0, 0, 0, 0]);
        }
        preset(&p, Equalizer::Off).apply(&mut p);
        preset(&p, Equalizer::Custom).apply(&mut p);
        assert_eq!(p.equalizer_bands[0], -Equalizer::MAX_DB);
        // A handle of a preset takes the others from it.
        preset(&p, Equalizer::Vocal).apply(&mut p);
        Level::Band(4).set(&p, 5).apply(&mut p);
        assert_eq!(p.equalizer, Equalizer::Custom);
        assert_eq!(p.equalizer_bands, [0, -2, 3, 4, 5]);
    }
}
