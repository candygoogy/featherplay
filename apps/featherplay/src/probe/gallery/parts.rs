//! One entry for each shared part, with the states it can be in.

use rune::{El, Side, Tx, col, el, row};

use super::{Entry, Gallery, Ground, Hand, Shown};
use crate::State;
use crate::playing::Seen;
use crate::ui::light;
use crate::ui::motion;
use crate::ui::parts::button::{On, Spot};
use crate::ui::parts::choice::Turn;
use crate::ui::parts::list::{Card, Frame, Now, Song};
use crate::ui::parts::setting::{self, Hue};
use crate::ui::parts::slide::{Kind, Range, Slid, Slide, silence};
use crate::ui::parts::{
    Can, Glyph, Inks, Say, button, choice, cover, dropdown, float, list, menu, quiet, slide,
};

const REST: Hand = Hand::Off;
const OVER: Hand = Hand::Over(0.5);
const DOWN: Hand = Hand::Down(0.5);
const KEYS: Hand = Hand::Keys;
const HANDS: [(&str, Hand); 4] = [
    ("rest", REST),
    ("hover", OVER),
    ("press", DOWN),
    ("focus", KEYS),
];

const HOST: Can<'static> = Can::No("Only the host chooses the songs");

fn count(s: &mut State) {
    if let Some(g) = &mut s.gallery {
        g.presses += 1;
    }
}

/// `key` names the control the hand is on.
fn shown(state: &'static str, hand: Hand, key: String, make: impl FnOnce(&str) -> El) -> Shown {
    let el = make(&key);
    Shown {
        state,
        hand,
        key,
        el,
    }
}

/// The same part under each hand, then in each of its other states.
fn each<T: Copy>(
    name: &str,
    states: &[(&'static str, Hand, T)],
    make: impl Fn(&str, T) -> El,
) -> Vec<Shown> {
    states
        .iter()
        .enumerate()
        .map(|(i, &(state, hand, of))| {
            shown(state, hand, format!("{name}:{i}"), |key| make(key, of))
        })
        .collect()
}

fn hands<T: Copy>(of: T, more: &[(&'static str, Hand, T)]) -> Vec<(&'static str, Hand, T)> {
    let mut all: Vec<_> = HANDS
        .iter()
        .map(|&(state, hand)| (state, hand, of))
        .collect();
    all.extend(more);
    all
}

fn round(s: &State, key: &str, inks: Inks, spot: Spot, say: Say<'_>, glyph: Glyph, on: On) -> El {
    button::round(&s.look, inks, spot, Say { key, ..say }, glyph, on).on_press(count)
}

const SONG_END: f64 = 317.;
const QUIET: [(f32, f32); 3] = [(0., 0.012), (0.55, 0.6), (0.985, 1.)];

fn at<const N: usize>(s: &mut State) -> &mut Slide {
    &mut s.gallery.as_mut().expect("the gallery").slides[N]
}

fn slid<const N: usize>(s: &mut State, slid: Slid, _: &mut Tx) {
    let slide = at::<N>(s);
    let to = match slid {
        Slid::Release(at) => at,
        Slid::Step(steps) => slide.at() + steps as f32 * 0.01,
        Slid::End(end) => f32::from(end),
        Slid::Grab | Slid::To(_) | Slid::Cancel => return,
    };
    slide.set(to, &[]);
}

fn clock(at: f32) -> String {
    let sec = (f64::from(at) * SONG_END) as u64;
    format!("{}:{:02}", sec / 60, sec % 60)
}

fn seek<const N: usize>(
    s: &State,
    g: &Gallery,
    key: &str,
    (kind, can, marks): (Kind, Can<'_>, &[(f32, f32)]),
) -> El {
    let slide = &g.slides[N];
    if slide.at() == 0. && !slide.held() && can != HOST {
        slide.set(0.42, marks);
    }
    let wide = 420.;
    let now = clock(slide.at());
    let over = slide.pointer().map(clock);
    let quiet = slide.pointer().and_then(|at| silence(marks, wide, at));
    let tip = over.as_deref().map(|time| {
        (
            time,
            if quiet.is_some() {
                "Silence"
            } else {
                "of 5:17"
            },
        )
    });
    // Room for the tip over the line.
    el().size(wide, 60.)
        .child(el().absolute(0., 34.).child(slide::slide(
            &s.look,
            Inks::lit(&s.look),
            kind,
            Say::new(key, "Seek").can(can),
            wide,
            Range {
                now: f64::from(slide.at()) * SONG_END,
                end: SONG_END,
                step: 1.,
                said: &now,
            },
            slide,
            slide::Shown {
                silences: marks,
                tip,
                still: s.wheel.reduced.get(),
                ..Default::default()
            },
            at::<N>,
            slid::<N>,
        )))
}

fn level<const N: usize>(s: &State, g: &Gallery, key: &str, kind: Kind, can: Can<'_>) -> El {
    let slide = &g.slides[N];
    if slide.at() == 0. && !slide.held() {
        slide.set(0.7, &[]);
    }
    let said = format!("{:.0} %", slide.at() * 100.);
    let over = kind == Kind::Volume && slide.pointer().is_some();
    let number = format!("{:.0}", slide.at() * 100.);
    let (wide, inks) = match kind {
        Kind::Level => (176., Inks::plain(&s.look)),
        Kind::Volume => (76., Inks::lit(&s.look)),
        Kind::Hue => (320., Inks::plain(&s.look)),
        _ => (148., Inks::plain(&s.look)),
    };
    let (room, above) = if matches!(kind, Kind::Band | Kind::Level) {
        ((kind.height(), wide), 0.)
    } else {
        ((wide, 64.), 32.)
    };
    el().size(room.0, room.1)
        .child(el().absolute(0., above).child(slide::slide(
            &s.look,
            inks,
            kind,
            Say::new(key, "Volume").can(can),
            wide,
            Range {
                now: f64::from(slide.at()) * 100.,
                end: 100.,
                step: 1.,
                said: &said,
            },
            slide,
            slide::Shown {
                tip: over.then_some((said.as_str(), "")),
                number: &number,
                still: s.wheel.reduced.get(),
                ..Default::default()
            },
            at::<N>,
            slid::<N>,
        )))
}

fn more_menu(s: &State, key: &str) -> El {
    let look = &s.look;
    let row = |name: &str, can, of| {
        let key = format!("{key}/{name}");
        menu::item(look, Say::new(&key, name).can(can), of).on_press(count)
    };
    let item = |name: &str, glyph, end, can| {
        let of = menu::Row {
            glyph: Some(glyph),
            end,
            ..Default::default()
        };
        row(name, can, of)
    };
    let turn = |name: &str, glyph, on, can| {
        let of = menu::Row {
            glyph: Some(glyph),
            turn: Some(Turn::of(s, &format!("{key}/{name}"), on)),
            ..Default::default()
        };
        row(name, can, of)
    };
    menu::menu(look, key, "More", "menu-trigger", 264.)
        .child(item("Not for me", Glyph::ThumbDown, "", Can::Yes))
        .child(turn("Shuffle", Glyph::Shuffle, false, HOST))
        .child(turn("Desktop lyrics", Glyph::Words, true, Can::Yes))
        .child(menu::line(look))
        .child(item("Speed", Glyph::Speed, "1×", Can::Yes))
        .child(item("Sleep timer", Glyph::Timer, "Off", Can::Yes))
        .child(item("Listen together", Glyph::People, "", Can::Yes))
        .child(item("Mini player", Glyph::Mini, "Ctrl M", Can::Yes))
}

fn speakers(s: &State, key: &str) -> El {
    let look = &s.look;
    let inks = Inks::plain(look);
    let back = format!("{key}/back");
    let item = |name: &str, small, chosen| {
        let key = format!("{key}/{name}");
        let of = menu::Row {
            small,
            chosen: Some(chosen),
            ..Default::default()
        };
        menu::item(look, Say::new(&key, name), of).on_press(count)
    };
    let back = round(
        s,
        &back,
        inks,
        Spot::Head,
        Say::new("", "Back"),
        Glyph::Left,
        On::Never,
    );
    menu::menu(look, key, "Play on", "menu-trigger", menu::PANEL)
        .child(menu::head(look, "Play on", Some(back)))
        .child(menu::sub(look, "This PC"))
        .child(item("System default", "", false))
        .child(item("USB headphones", "", false))
        .child(menu::sub(look, "On your network"))
        .child(item("Kitchen", "A few seconds behind", true))
        .child(item("Living room TV", "", false))
}

fn set(s: &mut State, open: bool) {
    if let Some(g) = &mut s.gallery {
        g.open = open;
    }
}

fn picture(g: &Gallery, i: usize) -> Option<&rune::Pixels> {
    Some(&g.sleeves[i % g.sleeves.len()].picture)
}

fn song(s: &State, g: &Gallery, key: &str, (of, can): (Song<'_>, Can<'static>)) -> El {
    let inks = Inks::plain(&s.look);
    let end = |part: &str, name: &str, glyph, on| {
        let key = format!("{key}/{part}");
        round(s, &key, inks, Spot::Row, Say::new("", name), glyph, on)
    };
    let add = end("add", "Add to playlist", Glyph::Plus, On::Never);
    let like = if of.liked {
        end("like", "Remove like", Glyph::Liked, On::Icon)
    } else {
        end("like", "Like", Glyph::Heart, On::Off)
    };
    let name = format!("{}, {}", of.title, of.by);
    let art = cover::cover(&s.look, 40., picture(g, of.title.len()));
    let row = list::song_with(
        &s.look,
        Say::new(key, &name).can(can),
        of,
        of.number.is_none().then_some(art),
        end("more", "More", Glyph::More, On::Never),
        list::SongSlots {
            actions: Some([add, like]),
            ..Default::default()
        },
    );
    el().w(440.).child(row.on_press(count))
}

const PAPER: Song<'static> = Song {
    title: "Paper Lanterns",
    by: "Nadia Okafor",
    time: "3:48",
    number: None,
    playing: None,
    said: "",
    chosen: false,
    liked: false,
    held: false,
};

fn card(s: &State, g: &Gallery, key: &str, (now, can): (Now, Can<'static>)) -> El {
    let look = &s.look;
    let playing = Seen::still(look, now);
    let (play, more) = (format!("{key}/play"), format!("{key}/more"));
    list::card(
        look,
        Say::new(key, "Harbour Lights").can(can),
        Card {
            side: 136.,
            playing: (now != Now::No).then_some(&playing),
            by: "The Tidewater Band",
            end: "2019",
            ..Card::default()
        },
        cover::cover(look, 136., picture(g, 1)),
        Some(list::card_play(Say::new(&play, "Play"), 136.).on_press(count)),
        list::card_more(Say::new(&more, "More"), 136.).on_press(count),
        |mark| mark,
    )
    .on_press(count)
}

macro_rules! entry {
    ($name:literal, $ground:ident, $view:expr) => {
        Entry {
            name: $name,
            ground: Ground::$ground,
            moves: false,
            view: $view,
        }
    };
}

pub(super) const ENTRIES: &[Entry] = &[
    entry!("bar-button", Bar, |s, _| {
        let plain = (Glyph::Shuffle, "Shuffle", On::Off, Can::Yes);
        let on = (Glyph::Shuffle, "Shuffle", On::Tone, Can::Yes);
        let states = hands(
            plain,
            &[
                ("on", REST, on),
                ("on, hover", OVER, on),
                ("off", REST, (Glyph::Heart, "Like", On::Off, Can::Yes)),
                (
                    "liked",
                    REST,
                    (Glyph::Liked, "Remove like", On::Icon, Can::Yes),
                ),
                (
                    "off",
                    REST,
                    (Glyph::ThumbDown, "Not for me", On::Off, Can::Yes),
                ),
                (
                    "on",
                    REST,
                    (Glyph::Disliked, "Remove “Not for me”", On::Icon, Can::Yes),
                ),
                ("dimmed", REST, (Glyph::Next, "Next", On::Never, HOST)),
                (
                    "dimmed, focus",
                    KEYS,
                    (Glyph::Next, "Next", On::Never, HOST),
                ),
            ],
        );
        each("bar-button", &states, |key, (glyph, name, on, can)| {
            let say = Say::new("", name).hint("Ctrl S").can(can);
            round(s, key, Inks::lit(&s.look), Spot::Bar, say, glyph, on)
        })
    }),
    entry!("play", Bar, |s, _| {
        let states = hands(
            (false, Can::Yes),
            &[
                ("playing", REST, (true, Can::Yes)),
                ("playing, hover", OVER, (true, Can::Yes)),
                ("dimmed", REST, (false, Can::No("Nothing to play yet"))),
            ],
        );
        each("play", &states, |key, (playing, can)| {
            let name = if playing { "Pause" } else { "Play" };
            let say = Say::new(key, name).hint("Space").can(can);
            button::play(&s.look, say, button::PLAY, playing, button::still(playing))
                .on_press(count)
        })
    }),
    entry!("tool-button", Song, |s, _| {
        let states = hands(
            (Glyph::Grow, "Whole window", On::Never, Can::Yes),
            &[
                (
                    "on",
                    REST,
                    (
                        Glyph::Translate,
                        "Pronunciation and translation",
                        On::Tone,
                        Can::Yes,
                    ),
                ),
                (
                    "on, hover",
                    OVER,
                    (
                        Glyph::Translate,
                        "Pronunciation and translation",
                        On::Tone,
                        Can::Yes,
                    ),
                ),
                (
                    "dimmed",
                    REST,
                    (
                        Glyph::Lyrics,
                        "Lyrics",
                        On::Off,
                        Can::No("Lyrics are off in Settings"),
                    ),
                ),
                ("rest", REST, (Glyph::Close, "Close", On::Never, Can::Yes)),
                ("rest", REST, (Glyph::More, "More", On::Never, Can::Yes)),
            ],
        );
        each("tool-button", &states, |key, (glyph, name, on, can)| {
            let say = Say::new("", name).can(can);
            round(s, key, Inks::lit(&s.look), Spot::Tool, say, glyph, on)
        })
    }),
    entry!("small-button", Page, |s, _| {
        let mut all = Vec::new();
        for (name, spot, glyph) in [
            ("Next page", Spot::Head, Glyph::Right),
            ("Like", Spot::Row, Glyph::Heart),
            ("Play", Spot::Cover, Glyph::Play),
        ] {
            let states = hands(Can::Yes, &[("dimmed", REST, Can::No("You are offline"))]);
            all.extend(each(name, &states, |key, can| {
                round(
                    s,
                    key,
                    Inks::plain(&s.look),
                    spot,
                    Say::new("", name).can(can),
                    glyph,
                    On::Never,
                )
            }));
        }
        all
    }),
    entry!("pill", Page, |s, _| {
        let tone = ("Shuffle", false, Some(Glyph::Shuffle), Can::Yes);
        let solid = ("Play", true, Some(Glyph::Play), Can::Yes);
        let mut states = hands(tone, &[]);
        states.extend(hands(
            solid,
            &[
                ("no icon", REST, ("Undo", false, None, Can::Yes)),
                (
                    "dimmed",
                    REST,
                    ("Play", true, Some(Glyph::Play), Can::No("You are offline")),
                ),
                ("busy", REST, ("Connecting…", false, None, Can::Busy)),
            ],
        ));
        each("pill", &states, |key, (name, solid, glyph, can)| {
            button::pill(&s.look, Say::new(key, name).can(can), solid, glyph).on_press(count)
        })
    }),
    entry!("quiet-button", Page, |s, _| {
        let states = hands("Show more", &[]);
        each("quiet-button", &states, |key, name| {
            button::quiet(&s.look, Say::new(key, name))
                .child(crate::ui::parts::say(
                    name,
                    crate::ui::tokens::Type::Button,
                    s.look.ink,
                ))
                .on_press(count)
        })
    }),
    entry!("text-button", Page, |s, _| {
        let states = hands(
            ("Show all", false, Can::Yes),
            &[
                ("among text", REST, ("Try again", true, Can::Yes)),
                (
                    "dimmed",
                    REST,
                    ("Show all", false, Can::No("You are offline")),
                ),
            ],
        );
        each("text-button", &states, |key, (name, lined, can)| {
            let say = Say::new(key, name).can(can);
            button::words(Inks::plain(&s.look), &s.look, say, lined).on_press(count)
        })
    }),
    entry!("seek", Bar, |s, g| {
        const PLAIN: (Kind, Can<'static>, &[(f32, f32)]) = (Kind::Seek, Can::Yes, &[]);
        let k = |i: usize| format!("seek:{i}");
        vec![
            shown("rest", REST, k(0), |key| seek::<0>(s, g, key, PLAIN)),
            shown("hover", Hand::Over(0.7), k(1), |key| {
                seek::<1>(s, g, key, PLAIN)
            }),
            shown("dragged to the end", Hand::Down(0.99), k(2), |key| {
                seek::<2>(s, g, key, PLAIN)
            }),
            shown("focus", KEYS, k(3), |key| seek::<3>(s, g, key, PLAIN)),
            shown("silences", REST, k(4), |key| {
                seek::<4>(s, g, key, (Kind::Seek, Can::Yes, &QUIET))
            }),
            shown("silences, hover", Hand::Over(0.57), k(5), |key| {
                seek::<5>(s, g, key, (Kind::Seek, Can::Yes, &QUIET))
            }),
            shown("busy", REST, k(6), |key| {
                seek::<6>(s, g, key, (Kind::Seek, Can::Busy, &[]))
            }),
            shown("dimmed", REST, k(7), |key| {
                seek::<7>(s, g, key, (Kind::Seek, HOST, &[]))
            }),
            shown("narrow", REST, k(8), |key| {
                seek::<8>(s, g, key, (Kind::Edge, Can::Yes, &[]))
            }),
            shown("narrow, hover", Hand::Over(0.7), k(9), |key| {
                seek::<9>(s, g, key, (Kind::Edge, Can::Yes, &[]))
            }),
        ]
    }),
    entry!("volume", Bar, |s, g| {
        let k = |i: usize| format!("volume:{i}");
        vec![
            shown("rest", REST, k(0), |key| {
                level::<0>(s, g, key, Kind::Volume, Can::Yes)
            }),
            shown("hover", OVER, k(1), |key| {
                level::<1>(s, g, key, Kind::Volume, Can::Yes)
            }),
            shown("held", Hand::Down(0.3), k(2), |key| {
                level::<2>(s, g, key, Kind::Volume, Can::Yes)
            }),
            shown("focus", KEYS, k(3), |key| {
                level::<3>(s, g, key, Kind::Volume, Can::Yes)
            }),
            shown("capsule", REST, k(4), |key| {
                level::<4>(s, g, key, Kind::Level, Can::Yes)
            }),
            shown("capsule, focus", KEYS, k(5), |key| {
                level::<5>(s, g, key, Kind::Level, Can::Yes)
            }),
        ]
    }),
    entry!("setting-slider", Page, |s, g| {
        let k = |i: usize| format!("setting:{i}");
        vec![
            shown("rest", REST, k(0), |key| {
                level::<0>(s, g, key, Kind::Setting, Can::Yes)
            }),
            shown("held", Hand::Down(0.3), k(1), |key| {
                level::<1>(s, g, key, Kind::Setting, Can::Yes)
            }),
            shown("focus", KEYS, k(2), |key| {
                level::<2>(s, g, key, Kind::Setting, Can::Yes)
            }),
            shown("dimmed", REST, k(3), |key| {
                level::<3>(s, g, key, Kind::Setting, Can::No("Crossfade is off"))
            }),
        ]
    }),
    entry!("side-slider", Page, |s, g| {
        vec![
            shown("rest", REST, "sides:0".into(), |key| {
                level::<0>(s, g, key, Kind::Sides, Can::Yes)
            }),
            shown("focus", KEYS, "sides:1".into(), |key| {
                level::<1>(s, g, key, Kind::Sides, Can::Yes)
            }),
            shown("upright", REST, "band:0".into(), |key| {
                level::<2>(s, g, key, Kind::Band, Can::Yes)
            }),
            shown("upright, focus", KEYS, "band:1".into(), |key| {
                level::<3>(s, g, key, Kind::Band, Can::Yes)
            }),
            shown("colours", REST, "hues:0".into(), |key| {
                level::<4>(s, g, key, Kind::Hue, Can::Yes)
            }),
            shown("colours, focus", KEYS, "hues:1".into(), |key| {
                level::<5>(s, g, key, Kind::Hue, Can::Yes)
            }),
        ]
    }),
    entry!("shortcut", Page, |s, _| {
        let states = hands(
            None,
            &[
                ("listening", REST, Some("Press the new keys")),
                ("listening, focus", KEYS, Some("Press the new keys")),
            ],
        );
        each("shortcut", &states, |key, listening| {
            let say = Say::new(key, "Quick search");
            setting::recorder(&s.look, say, "Ctrl+Alt+Space", listening).on_press(count)
        })
    }),
    entry!("theme", Page, |s, _| {
        let states = hands(
            (false, Can::Yes),
            &[
                ("chosen", REST, (true, Can::Yes)),
                ("chosen, focus", KEYS, (true, Can::Yes)),
            ],
        );
        each("theme", &states, |key, (chosen, can)| {
            let (look, say) = (&s.look, Say::new(key, "Default").can(can));
            setting::tile(look, say, look, look.solid, chosen)
                .w(140.)
                .on_press(count)
        })
    }),
    entry!("answer", Page, |s, _| {
        let states = hands(
            (false, Can::Yes),
            &[
                ("chosen", REST, (true, Can::Yes)),
                ("chosen, focus", KEYS, (true, Can::Yes)),
                ("dimmed", REST, (false, Can::No("Needs Crossfade"))),
                ("chosen, dimmed", REST, (true, Can::No("Needs Crossfade"))),
            ],
        );
        each("answer", &states, |key, (chosen, can)| {
            let of = choice::Answers {
                label: "Card size",
                key: "answer",
                names: &["Standard"],
                keys: &|_| key.to_owned(),
                chosen: chosen.then_some(0),
                room: choice::Room::UpTo(f32::INFINITY),
                can,
            };
            choice::answers(s, &of, |s, _, _| count(s))
        })
    }),
    entry!("act", Page, |s, _| {
        let states = hands(
            (false, Can::Yes),
            &[
                ("the answer", REST, (true, Can::Yes)),
                ("dimmed", REST, (false, Can::No("Needs the API server"))),
            ],
        );
        each("act", &states, |key, (solid, can)| {
            setting::act(&s.look, Say::new(key, "Copy token").can(can), solid).on_press(count)
        })
    }),
    entry!("way", Page, |s, _| {
        let states = hands(
            Can::Yes,
            &[("dimmed", REST, Can::No("Needs Listening stats"))],
        );
        each("way", &states, |key, can| {
            setting::way(&s.look, Say::new(key, "Open").can(can)).on_press(count)
        })
    }),
    entry!("colour", Page, |s, _| {
        let teal = Hue::Plain(rune::Color::srgb(0x1fa294));
        let states = hands(
            (teal, false),
            &[
                ("chosen", REST, (teal, true)),
                ("chosen, focus", KEYS, (teal, true)),
                ("from the cover", REST, (Hue::Cover, false)),
                ("any", REST, (Hue::Any, false)),
            ],
        );
        each("colour", &states, |key, (hue, chosen)| {
            setting::dot(&s.look, Say::new(key, "Teal"), hue, chosen).on_press(count)
        })
    }),
    entry!("setting-words", Page, |s, _| {
        let look = &s.look;
        vec![
            shown("off", REST, "quiet".into(), |_| setting::quiet(look, "Off")),
            shown("wrong", REST, "wrong".into(), |_| {
                col().w(320.).child(setting::wrong(
                    look,
                    "featherplay already uses Ctrl+Alt+Space for Quick search.",
                ))
            }),
            shown("at work", REST, "progress".into(), |_| {
                col()
                    .w(320.)
                    .child(setting::progress(look, "Fetching your history", 0.4))
            }),
        ]
    }),
    entry!("tip", Bar, |s, _| {
        let states = [
            ("name and keys", OVER, ("Shuffle", "Ctrl S", Can::Yes)),
            ("name", OVER, ("Up next", "", Can::Yes)),
            ("with the reason", OVER, ("Next", "", HOST)),
        ];
        let mut all = each("tip", &states, |key, (name, hint, can)| {
            let say = Say::new("", name).hint(hint).can(can);
            let button = round(
                s,
                key,
                Inks::lit(&s.look),
                Spot::Bar,
                say,
                Glyph::Shuffle,
                On::Never,
            );
            row()
                .size(290., 104.)
                .items_end()
                .justify_center()
                .child(button.help_delay(0.))
        });
        all.push(shown("the time", REST, "tip:3".into(), |_| {
            float::stamp(&s.look, "2:41", "of 5:17")
        }));
        all.push(shown("a level", REST, "tip:4".into(), |_| {
            float::stamp(&s.look, "70 %", "")
        }));
        all
    }),
    entry!("menu", Page, |s, _| {
        vec![
            shown("rest", REST, "menu:0".into(), |key| more_menu(s, key)),
            shown("hover", OVER, "menu:1/Speed".into(), |_| {
                more_menu(s, "menu:1")
            }),
            shown("focus", KEYS, "menu:2/Speed".into(), |_| {
                more_menu(s, "menu:2")
            }),
            shown("panel", REST, "menu:3".into(), |key| speakers(s, key)),
        ]
    }),
    entry!("info", Page, |s, _| {
        each(
            "info",
            &hands(false, &[("open", REST, true)]),
            |key, open| {
                crate::ui::parts::info::button(s, Say::new(key, "More about Autoplay"), open)
                    .on_press(count)
            },
        )
    }),
    entry!("menu-open", Page, |s, g| {
        vec![shown("press it", REST, "menu-trigger".into(), |key| {
            let on = if g.open { On::Tone } else { On::Never };
            let say = Say::new("", "More");
            let mut button = round(
                s,
                key,
                Inks::plain(&s.look),
                Spot::Tool,
                say,
                Glyph::More,
                on,
            )
            .has_popup(rune::HasPopup::Menu)
            .expanded(g.open)
            .on_press(|s: &mut State| set(s, true));
            if g.open {
                let menu = more_menu(s, "menu-opened")
                    .modal(true, |s: &mut State| set(s, false))
                    .anchored_fit("menu-trigger", Side::Bottom, rune::Align::Start, 8.);
                button = button.portal("gallery", motion::pop(menu, s.wheel.reduced.get()));
            }
            el().size(300., 330.).child(button)
        })]
    }),
    entry!("notice", Page, |s, _| {
        let look = &s.look;
        let undo = |key: &str| {
            let key = format!("{key}/undo");
            float::action(look, Say::new(&key, "Undo")).on_press(count)
        };
        let long = "Added to “Songs for a very long drive along the coast in October”";
        vec![
            shown("a line", REST, "notice:0".into(), |key| {
                float::notice(look, key, "Link copied", None)
            }),
            shown("with an action", REST, "notice:1".into(), |key| {
                float::notice(look, key, "Added to Late night", Some(undo(key)))
            }),
            shown("cut short", REST, "notice:2".into(), |key| {
                float::notice(look, key, long, Some(undo(key)))
            }),
            shown("told in full", REST, "notice:3".into(), |key| {
                let close = format!("{key}/close");
                let again = format!("{key}/again");
                float::report(
                    look,
                    key,
                    368.,
                    (
                        "Kitchen stopped answering",
                        "The music goes on here, on this PC. Check that the speaker is on and in the same network.",
                    ),
                    Some(float::action(look, Say::new(&again, "Try again")).on_press(count)),
                    round(
                        s,
                        &close,
                        Inks::plain(look),
                        Spot::Head,
                        Say::new("", "Close"),
                        Glyph::Close,
                        On::Never,
                    ),
                )
            }),
        ]
    }),
    entry!("dialog", Page, |s, _| {
        let look = &s.look;
        let pill = |key: &str, name: &str, solid| {
            button::pill(look, Say::new(key, name), solid, None).on_press(count)
        };
        vec![shown("a question", REST, "dialog:0".into(), |key| {
            float::dialog(
                look,
                key,
                WINDOW,
                (
                    "Delete “Late night”?",
                    "Its 42 songs stay in your library. This cannot be undone.",
                ),
                None,
                vec![
                    pill("dialog/no", "Cancel", false),
                    pill("dialog/yes", "Delete", true),
                ],
            )
        })]
    }),
    entry!("tab", Page, |s, _| { chips(s, "tab", true) }),
    entry!("chip", Page, |s, _| { chips(s, "chip", false) }),
    entry!("switch", Page, |s, _| {
        let states = hands(
            (false, Can::Yes),
            &[
                ("on", REST, (true, Can::Yes)),
                ("on, focus", KEYS, (true, Can::Yes)),
                ("dimmed", REST, (false, Can::No("Needs the GPU renderer"))),
                (
                    "on, dimmed",
                    REST,
                    (true, Can::No("Needs the GPU renderer")),
                ),
            ],
        );
        each("switch", &states, |key, (on, can)| {
            let say = Say::new(key, "Frosted glass").can(can);
            choice::switch(&s.look, say, Turn::of(s, key, on)).on_press(count)
        })
    }),
    entry!("field", Page, |s, g| {
        let states = [
            ("empty", REST, (0, None, Can::Yes)),
            ("filled", REST, (1, None, Can::Yes)),
            ("focus", KEYS, (2, None, Can::Yes)),
            (
                "wrong",
                REST,
                (3, Some("A port goes up to 65535"), Can::Yes),
            ),
            ("dimmed", REST, (4, None, Can::No("Signed out"))),
        ];
        each("field", &states, |key, (i, wrong, can)| {
            let say = Say::new(key, "Name").can(can);
            choice::field(&s.look, say, &g.edits[i], "Playlist name", wrong)
                .w(200.)
                .on_edit(EDITS[i])
        })
    }),
    entry!("value", Page, |s, _| {
        let states = hands(
            ("System default", false, Can::Yes),
            &[
                ("open", REST, ("System default", true, Can::Yes)),
                (
                    "long name",
                    REST,
                    ("Speakers (USB Audio Device, front)", false, Can::Yes),
                ),
                (
                    "dimmed",
                    REST,
                    ("System default", false, Can::No("Signed out")),
                ),
            ],
        );
        let mut all = each("value", &states, |key, (now, open, can)| {
            dropdown::face(s, Say::new(key, "Output").can(can), now, 240., open)
                .role("combobox")
                .on_press(count)
        });
        all.push(shown("its list", REST, "value:list".into(), |key| {
            let mut list = dropdown::List::new("value-rows", menu::WIDTH, "option");
            for (i, name) in ["System default", "USB headphones", "Monitor"]
                .iter()
                .enumerate()
            {
                let key = format!("{key}/{name}");
                list.add(&s.look, Say::new(&key, name), &key, "", i == 0, |s, _| {
                    count(s)
                });
            }
            list.sample(&s.look, key)
        }));
        all
    }),
    entry!("song-row", Page, |s, g| {
        let [playing, paused] = [Now::Playing, Now::Paused].map(|now| Seen::still(&s.look, now));
        let states = hands(
            (PAPER, Can::Yes),
            &[
                (
                    "playing, liked",
                    REST,
                    (
                        Song {
                            playing: Some(&playing),
                            liked: true,
                            ..PAPER
                        },
                        Can::Yes,
                    ),
                ),
                (
                    "paused",
                    REST,
                    (
                        Song {
                            playing: Some(&paused),
                            ..PAPER
                        },
                        Can::Yes,
                    ),
                ),
                (
                    "chosen",
                    REST,
                    (
                        Song {
                            chosen: true,
                            ..PAPER
                        },
                        Can::Yes,
                    ),
                ),
                (
                    "not to be had",
                    REST,
                    (PAPER, Can::No("Not available in your country")),
                ),
            ],
        );
        each("song-row", &states, |key, of| song(s, g, key, of))
    }),
    entry!("album-row", Page, |s, g| {
        let playing = Seen::still(&s.look, Now::Playing);
        let track = Song {
            number: Some(7),
            by: "",
            ..PAPER
        };
        let states = hands(
            (track, Can::Yes),
            &[(
                "playing",
                REST,
                (
                    Song {
                        playing: Some(&playing),
                        ..track
                    },
                    Can::Yes,
                ),
            )],
        );
        each("album-row", &states, |key, of| song(s, g, key, of))
    }),
    entry!("card", Page, |s, g| {
        let states = hands(
            (Now::No, Can::Yes),
            &[("playing", REST, (Now::Playing, Can::Yes))],
        );
        each("card", &states, |key, of| card(s, g, key, of))
    }),
    entry!("section-head", Page, |s, _| {
        vec![shown("with its buttons", REST, "head:0".into(), |key| {
            let inks = Inks::plain(&s.look);
            let end = |part: &str, name: &str, glyph, can| {
                let key = format!("{key}/{part}");
                round(
                    s,
                    &key,
                    inks,
                    Spot::Head,
                    Say::new("", name).can(can),
                    glyph,
                    On::Never,
                )
            };
            el().w(560.).child(list::head(
                &s.look,
                "Made for you",
                vec![
                    end("back", "Back", Glyph::Left, Can::No("This is the start")),
                    end("on", "Further", Glyph::Right, Can::Yes),
                ],
            ))
        })]
    }),
    entry!("quiet", Page, |s, _| {
        let page = |name, state, of, title: &'static str, narrow| {
            shown(name, REST, format!("quiet:{state}"), move |key| {
                let action = format!("{key}/go");
                let act = button::pill(&s.look, Say::new(&action, "Try again"), true, None);
                let line = Some("Check the connection, then try again.");
                quiet::quiet(&s.look, of, title, line, Some(act.on_press(count)), narrow)
            })
        };
        let (full, empty) = (Glyph::Offline, Glyph::Library);
        vec![
            page(
                "did not come",
                0,
                Some(full),
                "Can't reach the music service",
                false,
            ),
            page(
                "nothing yet",
                1,
                Some(empty),
                "Your library starts here",
                false,
            ),
            page(
                "narrow",
                2,
                Some(full),
                "Can't reach the music service",
                true,
            ),
            page("under a head", 3, None, "The songs didn't load", false),
        ]
    }),
    entry!("empty", Page, |s, _| {
        vec![shown("one way on", REST, "empty:0".into(), |key| {
            let action = format!("{key}/go");
            list::empty(
                &s.look,
                "No playlists yet",
                "Songs you add to a playlist are kept here, in your order.",
                button::pill(
                    &s.look,
                    Say::new(&action, "New playlist"),
                    false,
                    Some(Glyph::Plus),
                )
                .on_press(count),
            )
        })]
    }),
    entry!("placeholder", Page, |s, _| {
        vec![
            shown("songs", REST, "place:0".into(), |_| {
                col()
                    .w(440.)
                    .children((0..4).map(|i| list::song_place(&s.look, i)))
            }),
            shown("cards", REST, "place:1".into(), |_| {
                row().gap(16.).children(
                    [Frame::Square, Frame::Round, Frame::Soft]
                        .map(|frame| list::card_place(&s.look, 136., frame)),
                )
            }),
            shown("album", REST, "place:2".into(), |_| {
                col()
                    .w(440.)
                    .child(list::collection_places(&s.look, true, 0.))
            }),
        ]
    }),
    entry!("cover", Page, |s, g| {
        let look = &s.look;
        let still = |state, i: usize, el| Shown {
            state,
            hand: REST,
            key: format!("cover:{i}"),
            el,
        };
        vec![
            still("40", 0, cover::cover(look, 40., picture(g, 0))),
            still("56", 1, cover::cover(look, 56., picture(g, 1))),
            still("136", 2, cover::cover(look, 136., picture(g, 2))),
            still(
                "the open song's",
                3,
                cover::sleeve(look, 280., picture(g, 0)),
            ),
            still("none", 4, cover::cover(look, 40., None)),
            still("none", 5, cover::cover(look, 136., None)),
            still("artist", 6, cover::portrait(look, 136., picture(g, 1))),
        ]
    }),
    entry!("light", Page, |s, g| {
        let look = &s.look;
        let Some(band) = look.light.band else {
            return Vec::new();
        };
        let mut all = Vec::new();
        for (i, sleeve) in g.sleeves.iter().enumerate() {
            let cells = light::cast(Some(&sleeve.cells), band);
            let sleeve = cover::sleeve(look, 160., Some(&sleeve.picture));
            let key = format!("light:{i}");
            all.push(Shown {
                state: "behind a cover, on the bar",
                hand: REST,
                key,
                el: col()
                    .w(280.)
                    .child(
                        el().size(280., 240.)
                            .child(
                                cover::lay(&cover::room(&cells), (280., 240.), (32., 48.))
                                    .absolute(0., 0.),
                            )
                            .child(sleeve.absolute(70., 40.)),
                    )
                    .child(cover::lay(
                        &cover::bar(&cells, band.dark()),
                        (280., 92.),
                        (0., 0.),
                    )),
            });
        }
        let cells = light::cast(None, band);
        all.push(Shown {
            state: "with no cover",
            hand: REST,
            key: "light:none".into(),
            el: cover::lay(&cover::room(&cells), (280., 120.), (32., 24.)),
        });
        all
    }),
    entry!("glyphs", Page, |s, _| {
        let all = Glyph::ALL.iter().map(|g| g.el(20., s.look.ink));
        vec![shown("all", REST, "glyphs".into(), |_| {
            row().flex_wrap().w(900.).gap(20.).children(all)
        })]
    }),
];

const WINDOW: f32 = 1100.;

fn edit<const N: usize>(s: &mut State) -> &mut rune::TextEdit {
    &mut s.gallery.as_mut().expect("the gallery").edits[N]
}

const EDITS: [fn(&mut State) -> &mut rune::TextEdit; 5] =
    [edit::<0>, edit::<1>, edit::<2>, edit::<3>, edit::<4>];

fn chips(s: &State, name: &str, tab: bool) -> Vec<Shown> {
    let states = hands(
        (false, Can::Yes),
        &[
            ("chosen", REST, (true, Can::Yes)),
            ("chosen, focus", KEYS, (true, Can::Yes)),
            ("dimmed", REST, (false, Can::No("You are offline"))),
        ],
    );
    each(name, &states, |key, (chosen, can)| {
        let say = Say::new(key, "Playlists").can(can);
        let of = choice::Chips {
            key,
            names: &["Playlists"],
            chosen: chosen.then_some(0),
            tab,
            room: 200.,
            still: true,
        };
        choice::chips(&s.look, el(), &of, |_| {
            crate::ui::parts::target(&s.look, say, false).on_press(count)
        })
    })
}
