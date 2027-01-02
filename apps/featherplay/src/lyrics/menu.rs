//! Song tools and the two menus they open.
use featherplay_controller::controller::Change;
use featherplay_core::tr;
use featherplay_store::LyricsSize;
use rune::{Align, El, Key, ScrollSpec, Side, Tx, col, el, row};

use super::{
    Act, change, finish_taps, immersive, lookup, options, press_line_of, stands, strip, view,
};
use crate::ui::motion;
use crate::ui::parts::button::{On, Spot, pill, round};
use crate::ui::parts::choice::Turn;
use crate::ui::parts::menu::{self, Row};
use crate::ui::parts::{self, Can, Glyph, Inks, Say, float};
use crate::ui::tokens::{Type, radius};
use crate::{Page, State, menus, queue};

pub(super) const TRIGGER: &str = "lyrics-menu";
pub(super) const FULL: &str = "lyrics-immersive";
pub(super) const LANGUAGE: &str = "lyrics-language";
const MENU: &str = "lyrics-settings";
const WIDTH: f32 = 316.;

/// Where the strip was last drawn.
pub(super) struct Drawn(pub rune::Live<[f32; 4]>);

impl Default for Drawn {
    fn default() -> Self {
        Self(rune::Live::new([0.; 4]))
    }
}

/// Where the page's buttons stand.
#[derive(Clone, Copy)]
pub(crate) struct Stand {
    /// Under the song's title, not beside Back.
    pub under: bool,
    pub full: bool,
    /// Keep a place for the languages until the words arrive.
    pub reserve: bool,
    pub language: bool,
    pub resized: bool,
}

/// Where More was as its menu opened, in a window of this size. Another layout
/// moves the button, and the menu stays.
#[derive(Clone, Copy)]
pub(super) struct Hangs {
    window: (f32, f32),
    from: [f32; 4],
    side: Side,
}

pub(crate) fn languages(s: &State) -> bool {
    s.settings.lyrics
        && s.live().is_none()
        && !crate::browse::listening::episode(s)
        && s.lyrics
            .sheet
            .as_ref()
            .is_some_and(|sheet| !sheet.lines.is_empty() || !sheet.plain.is_empty())
}

pub(crate) fn tools(s: &State, stand: Stand, inks: Inks) -> (Vec<El>, Option<El>) {
    let button = |key: &str, name: &str, hint: &str, glyph, on| {
        let say = Say::new(key, name).hint(hint);
        let button = round(&s.look, inks, Spot::Song, say, glyph, on).help_side(Side::Bottom);
        motion::seat(button, stand.resized || !stand.under, s.wheel.reduced.get())
    };
    let l = &s.lyrics;
    let mut out = Vec::new();
    if stand.full {
        let (name, glyph) = if super::immersive(s) {
            (/* tr */ "Exit full screen", Glyph::NotFull)
        } else {
            (/* tr */ "Full screen", Glyph::Full)
        };
        out.push(
            button(FULL, &s.tr(name), "F11", glyph, On::Never)
                .on_press(|s: &mut State| immersive::toggle(s)),
        );
    }
    let language = l.menu && l.language;
    if stand.language {
        let on = language
            || s.settings.lyrics_translation
            || l.non_latin && s.settings.lyrics_romanization;
        let button = button(
            LANGUAGE,
            &s.tr("Pronunciation and translation"),
            "",
            Glyph::Translate,
            if on { On::Tone } else { On::Never },
        )
        .has_popup(rune::HasPopup::Menu)
        .expanded(language)
        .on_press(|s: &mut State| {
            s.lyrics.asked = None;
            s.lyrics.menu = !s.lyrics.menu || !s.lyrics.language;
            s.lyrics.language = s.lyrics.menu;
        });
        // In the header it is the first, so that the others keep their places.
        let at = if stand.under { out.len() } else { 0 };
        // A delayed entrance that is called off would flash.
        out.insert(at, button.enter_delay(0.));
    } else if stand.reserve && stand.under {
        out.push(el().size(44., 44.));
    }
    let open = l.menu && !language && l.asked.is_none();
    let on = if open { On::Tone } else { On::Never };
    let more = button(TRIGGER, &s.tr("More"), "", Glyph::More, on)
        .has_popup(rune::HasPopup::Menu)
        .expanded(open)
        .on_press(|s: &mut State| {
            s.lyrics.asked = None;
            s.lyrics.hangs = None;
            s.lyrics.menu = !s.lyrics.menu || s.lyrics.language;
            s.lyrics.language = false;
        });
    out.push(more);
    let menu = if language && stand.language {
        Some(language_menu(s, stand.under))
    } else {
        open.then(|| panel(s, stand.under))
    };
    (out, menu)
}

fn language_menu(s: &State, above: bool) -> El {
    let (from, side, align) = if above {
        ("now-tools", Side::Top, Align::Start)
    } else {
        (LANGUAGE, Side::Bottom, Align::End)
    };
    let label = s.tr("Pronunciation and translation");
    let base = menu::menu(&s.look, "lyrics-languages", &label, LANGUAGE, 252.)
        .anchored_fit(from, side, align, 8.)
        .padding(6.)
        .modal(true, |s: &mut State| s.post().send(close))
        .modal_wheel_outside(true)
        .children(s.lyrics.non_latin.then(|| language_control(s, false)))
        .child(language_control(s, true));
    motion::pop(
        crate::frosted::Surface::Menu.apply(s, base),
        s.wheel.reduced.get(),
    )
}

/// Keep the switch available to cancel an outstanding request.
fn language_control(s: &State, translation: bool) -> El {
    use lookup::Progress;
    let (key, name, on, kind, toggle) = if translation {
        (
            "lyrics-translation-toggle",
            s.tr("Translation"),
            s.settings.lyrics_translation,
            Some(lookup::language(&s.settings.lyrics_translation_target)),
            translate as fn(&mut State),
        )
    } else {
        (
            "lyrics-romanization-toggle",
            s.tr("Pronunciation"),
            s.settings.lyrics_romanization,
            None,
            romanize as fn(&mut State),
        )
    };
    let progress = lookup::progress(s, kind);
    let why = s.tr(match (progress, translation) {
        (Progress::Waiting, true) => "Translating…",
        (Progress::Waiting, false) => "Getting pronunciation…",
        (Progress::Retry(_), _) if lookup::paused(s) => {
            "Google Translate is limiting requests. Try again later."
        }
        (Progress::Retry(_), true) => "Couldn't translate the lyrics.",
        (Progress::Retry(_), false) => "Couldn't get the pronunciation.",
        (Progress::Unavailable, true) => /* tr */ "Translation unavailable. Press to turn it off.",
        (Progress::Unavailable, false) => /* tr */ "Pronunciation unavailable. Press to turn it off.",
        (Progress::Unchanged, true) => "No different translation to show.",
        (Progress::Unchanged, false) => "No pronunciation available for these lyrics.",
        (_, true) => "Send the lyrics to Google Translate and show the translation under each line.",
        (_, false) => "Show pronunciation in Latin letters. Google Translate may receive lines in other scripts.",
    });
    let retry = matches!(progress, Progress::Retry(_));
    let name = if retry {
        s.tr(if translation {
            "Retry translation"
        } else {
            "Retry pronunciation"
        })
    } else {
        name
    };
    let say = Say::new(key, &name);
    let waiting = progress == Progress::Waiting;
    let ink = s.look.ink;
    let face = || {
        let icon = if translation {
            Glyph::Translate.el(20., ink)
        } else {
            parts::say("あ", Type::RowTitle, ink)
        };
        el().size(20., 20.).center().child(icon)
    };
    let detail = s.tr("In Latin letters");
    let small = match progress {
        Progress::Idle if translation => language(s),
        Progress::Idle => &detail,
        _ => &why,
    };
    let row = Row {
        face: Some(&face),
        small,
        ..Row::default()
    };
    let mut control = menu::item(&s.look, say, row)
        .busy(waiting)
        .description(&*why)
        .help_row(&*why);
    if retry {
        control = control.child(Glyph::Refresh.el(18., ink).key(format!("{key}-retry")));
    } else {
        control = Turn::feels(control.role("menuitemcheckbox").checked(on), key);
        if waiting {
            control = control.child(motion::waiting(
                Glyph::More.el(18., ink).key(format!("{key}-waiting")),
            ));
        } else if on {
            control = control.child(Glyph::Check.el(18., ink));
        }
    }
    if let Progress::Retry(id) = progress {
        control.on_press(move |s: &mut State| lookup::retry_translation(s, kind, id))
    } else {
        control.on_press(toggle)
    }
}

pub(super) fn romanize(s: &mut State) {
    let on = s.settings.lyrics_romanization;
    change(s, Change::LyricsRomanization(!on));
}

pub(super) fn translate(s: &mut State) {
    let on = s.settings.lyrics_translation;
    change(s, Change::LyricsTranslation(!on));
}

fn language(s: &State) -> &'static str {
    let lang = lookup::language(&s.settings.lyrics_translation_target);
    featherplay_core::i18n::languages()
        .iter()
        .find(|l| l.code == lang)
        .map_or("English", |l| l.name)
}

pub(super) fn close(s: &mut State) {
    s.lyrics.menu = false;
    s.lyrics.language = false;
    s.lyrics.asked = None;
}

/// What can be done with one line, where it was asked for.
pub(crate) fn line_menu(s: &State) -> Option<El> {
    let (of, line) = s.lyrics.asked.as_ref().filter(|_| s.lyrics.menu)?;
    let of = *of;
    let look = &s.look;
    let item = |key: &str, name: &'static str| {
        menu::item(look, Say::new(key, &s.tr(name)), Row::default())
    };
    let play = line
        .line
        .filter(|_| super::act(s) == Act::Seek)
        .map(|index| {
            item("line-play", /* tr */ "Play from this line").on_press(move |s: &mut State| {
                close(s);
                press_line_of(s, of, index);
            })
        });
    let text = line.text.clone();
    let [x, y] = line.at;
    let base = menu::menu(look, "line-menu", &line.text, &line.key, 240.)
        .modal(true, |s: &mut State| s.post().send(close))
        .modal_wheel_outside(true)
        .anchored_rect([x, y, 0., 0.], Side::Bottom, Align::Start, 4.)
        .children(play)
        .child(
            item("line-copy", /* tr */ "Copy line").on_press(move |s: &mut State| {
                close(s);
                if stands(s, of) {
                    to_clipboard(&text);
                }
            }),
        )
        .child(
            item("line-copy-all", "Copy lyrics").on_press(move |s: &mut State| {
                close(s);
                if stands(s, of) {
                    copy(s);
                }
            }),
        );
    Some(motion::pop(
        crate::frosted::Surface::Menu.apply(s, base),
        s.wheel.reduced.get(),
    ))
}

/// What the page shows, as three small pictures side by side.
fn looks(s: &State) -> El {
    use crate::ui::parts::{navigation, tabs};
    let look = &s.look;
    let ready = s.lyrics.karaoke_ready();
    let words = super::showing(s);
    let why = s.tr("Needs synced lyrics");
    let bar =
        |x: f32, y: f32, w: f32, h: f32, c| el().absolute(x, y).size(w, h).radius(h * 0.5).fill(c);
    let sleeve =
        |x: f32, y: f32, side: f32, c| el().absolute(x, y).size(side, side).radius(2.5).fill(c);
    let choice =
        |key: &'static str, name: &'static str, on: bool, can: bool, act: fn(&mut State)| {
            let live = can;
            let can = if can { Can::Yes } else { Can::No(&why) };
            let c = if live {
                navigation::ink(look, on)
            } else {
                look.ink3
            };
            let picture = el().size(44., 26.);
            let picture = match key {
                "lyrics-look-both" => picture
                    .child(sleeve(1., 5., 16., c))
                    .child(bar(23., 7., 16., 2.2, c))
                    .child(bar(23., 12., 20., 2.2, c))
                    .child(bar(23., 17., 12., 2.2, c)),
                "lyrics-look-alone" => picture
                    .child(bar(10., 5., 24., 2.8, c))
                    .child(bar(6., 12., 32., 2.8, c))
                    .child(bar(13., 19., 18., 2.8, c)),
                _ => picture.child(sleeve(11., 2., 22., c)),
            };
            let name = s.tr(name);
            let base = parts::target(look, Say::new(key, &name).can(can), false)
                .role("menuitemradio")
                .checked(on)
                .focus_selected(on)
                .grow(1.)
                .h(64.);
            let base = tabs::surface(
                look,
                base,
                &name,
                on,
                tabs::Kind::Compact,
                s.wheel.reduced.get(),
                live,
            );
            let base = base.child(
                col()
                    .center()
                    .gap(7.)
                    .child(picture)
                    .child(parts::say(&name, Type::Label, c).help_when_truncated(&name)),
            );
            if live { base.on_press(act) } else { base }
        };
    let alone = words && s.lyrics.karaoke;
    row()
        .focus_group()
        .focus_group_axis(rune::FocusGroupAxis::Horizontal)
        .focus_follows()
        .key("lyrics-looks")
        .w_full()
        .gap(6.)
        .pb(2.)
        .child(choice(
            "lyrics-look-both",
            /* tr */ "Cover and words",
            words && !alone,
            true,
            |s| set_look(s, true, false),
        ))
        .child(choice(
            "lyrics-look-alone",
            /* tr */ "Words alone",
            alone,
            ready,
            |s| set_look(s, true, true),
        ))
        .child(choice(
            "lyrics-look-cover",
            /* tr */ "Cover",
            !words,
            true,
            |s| set_look(s, false, false),
        ))
}

pub(super) fn set_look(s: &mut State, words: bool, alone: bool) {
    s.lyrics.karaoke = alone;
    let page = if words {
        Page::Lyrics
    } else {
        Page::NowPlaying
    };
    if s.page != page {
        s.navigate(page);
    }
}

fn sizes(s: &State) -> El {
    let look = &s.look;
    let choice = |(size, (short, name)): (LyricsSize, (&str, &'static str))| {
        let on = s.settings.lyrics_size == size;
        let label = s.tr(name);
        let key = format!("lyrics-size-{name}");
        let ink = if on { look.on_solid } else { look.ink2 };
        let base = parts::target(look, Say::new(&key, &label), true)
            .role("menuitemradio")
            .checked(on)
            .size(32., 28.)
            .radius(14.)
            .hover(look.hover)
            .help(&*label);
        let base = if on { base.fill(look.solid) } else { base };
        base.child(parts::say(short, Type::Button, ink))
            .on_press(move |s: &mut State| change(s, Change::LyricsSize(size)))
    };
    let names = [("S", "Small"), ("M", "Medium"), ("L", "Large")];
    row()
        .w_full()
        .h(38.)
        .pl(10.)
        .pr(6.)
        .gap(2.)
        .center_y()
        .child(parts::say(&s.tr("Text size"), Type::Text, look.ink).grow(1.))
        .children(LyricsSize::ALL.into_iter().zip(names).map(choice))
}

fn copy(s: &mut State) {
    let l = &s.lyrics;
    let Some(sheet) = &l.sheet else { return };
    let lines = l.lines();
    let text = if lines.is_empty() {
        sheet.plain.join("\n")
    } else {
        let lines: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
        lines.join("\n")
    };
    to_clipboard(&text);
}

pub(crate) fn to_clipboard(text: &str) {
    if let Err(e) = featherplay_platform::clipboard::copy_text(text) {
        featherplay_controller::log!("lyrics copy: {e}");
    }
}

fn panel(s: &State, above: bool) -> El {
    let look = &s.look;
    let l = &s.lyrics;
    let settings = &s.settings;
    let item = |key: &str, name: &'static str, end: &str, act: fn(&mut State, &mut Tx)| {
        let name = s.tr(name);
        let row = Row {
            end,
            ..Row::default()
        };
        menu::item(look, Say::new(key, &name), row).on_press(act)
    };
    let turns = |key: &str, name: &str, on: bool| {
        let row = Row {
            turn: Some(Turn::of(s, key, on)),
            ..Row::default()
        };
        menu::item(look, Say::new(key, name), row)
    };
    let mut rows = Vec::new();
    let full = s.song.width() < 800. && !super::immersive(s);
    let lyrics = settings.lyrics && s.live().is_none() && !crate::browse::listening::episode(s);
    if settings.lyrics && !lyrics && full {
        rows.push(item(FULL, "Full screen", "F11", |s, _| {
            close(s);
            immersive::toggle(s);
        }));
    }
    if lyrics {
        rows.push(looks(s));
        // The button for it has no room beside the others in a narrow window.
        if full {
            rows.push(item(FULL, /* tr */ "Full screen", "F11", |s, _| {
                immersive::toggle(s);
            }));
        }
        rows.extend([menu::line(look), sizes(s)]);
        for (key, name, on, edit) in [
            (
                "lyrics-words",
                /* tr */ "Word by word",
                settings.lyrics_word_timed,
                Change::LyricsWordTimed as fn(bool) -> Change,
            ),
            (
                "lyrics-effects",
                /* tr */ "Glow and depth",
                settings.lyrics_effects,
                Change::LyricsEffects,
            ),
            (
                "lyrics-library",
                /* tr */ "Use LRCLIB",
                settings.lyrics_lrclib,
                Change::LyricsLrclib,
            ),
        ] {
            // The demo has its lyrics from one place.
            if cfg!(feature = "probe") && key != "lyrics-effects" {
                continue;
            }
            let name = s.tr(name);
            let item = turns(key, &name, on).on_press(move |s: &mut State| change(s, edit(!on)));
            rows.push(match view::by_line(s).filter(|_| key == "lyrics-words") {
                Some(why) => {
                    let why = s.tr(why);
                    item.help(&*why).description(&*why)
                }
                None => item,
            });
        }
        rows.push(menu::line(look));
        let sheet = l.sheet.as_deref();
        if sheet.is_some_and(|sheet| !sheet.tappable().is_empty()) {
            let other = sheet.is_some_and(|sheet| sheet.lines.is_empty()) && !l.tapped;
            let end = if other {
                s.tr("Another version")
            } else {
                view::timing_label(s)
            };
            rows.push(item(
                "lyrics-timing-open",
                /* tr */ "Timing",
                &end,
                |s, tx| {
                    close(s);
                    s.lyrics.fit = true;
                    tx.focus("lyrics-sooner", tx.focus_visible());
                },
            ));
        }
        if super::status(s) == super::Match::Failed {
            rows.push(item("lyrics-menu-retry", "Try again", "", |s, tx| {
                close(s);
                super::reload(s);
                tx.focus(TRIGGER, tx.focus_visible());
            }));
        }
        if settings.lyrics_lrclib && sheet.is_some() {
            let label = if super::none(s) {
                /* tr */
                "Choose lyrics"
            } else {
                "Choose other lyrics…"
            };
            rows.push(item("lyrics-choose", label, "", |s, tx| {
                close(s);
                options::open(s, tx);
            }));
        }
        if sheet.is_some_and(|sheet| !sheet.plain.is_empty() || !l.lines().is_empty()) {
            rows.push(item(
                "lyrics-copy",
                /* tr */ "Copy lyrics",
                "",
                |s, _| {
                    close(s);
                    copy(s);
                },
            ));
        }
        if strip::supported() {
            let on = settings.desktop_lyrics.on;
            let name = s.tr("Desktop lyrics");
            let shows = turns("lyrics-desktop", &name, on);
            rows.push(shows.on_press(|s: &mut State| {
                strip::edit_desktop(s, |d| d.on = !d.on);
            }));
            if on {
                let name = s.tr("Lock desktop lyrics");
                let locks = turns("lyrics-lock", &name, settings.desktop_lyrics.locked);
                rows.push(locks.on_press(|s: &mut State| {
                    strip::edit_desktop(s, |d| d.locked = !d.locked);
                }));
            }
        }
    }
    let room = s.rooms.view.is_none();
    if !rows.is_empty() && (room || s.current().is_some()) {
        rows.push(menu::line(look));
    }
    if room {
        rows.push(item(
            "now-room",
            /* tr */ "Listen together",
            "",
            |s, _| {
                close(s);
                crate::rooms::details(s);
            },
        ));
    }
    if let Some(track) = s.current() {
        let from = s.player.as_deref().map(|p| &p.queue.playing_from.label);
        if let Some(from) = from.filter(|label| !label.is_empty()) {
            let name = tr!("Go to {}", from);
            let source = menu::item(look, Say::new("now-source", &name), Row::default());
            rows.push(source.on_press(|s: &mut State| {
                close(s);
                queue::open_source(s);
            }));
        }
        let name = s.tr(menus::track_menu_label(track));
        let song = menu::item(look, Say::new("now-menu", &name), Row::default());
        rows.push(song.on_press(menus::opener::from(TRIGGER, |s: &mut State| {
            close(s);
            song_menu(s);
        })));
    }
    let label = s.tr(if lyrics { "Lyrics menu" } else { "More" });
    let (from, side) = if above {
        ("now-tools", Side::Top)
    } else {
        (TRIGGER, Side::Bottom)
    };
    let mut base = menu::menu(look, MENU, &label, TRIGGER, WIDTH);
    if lyrics {
        // The menu skips nested focus groups. Bridge the two ends of the
        // vertical list to the selected picture, leaving Left and Right to Rune.
        let next = if full { FULL } else { "lyrics-size-Small" };
        let last = rows
            .iter()
            .rev()
            .find_map(|r| r.key_ref())
            .map(str::to_owned);
        let selected = if !super::showing(s) {
            "lyrics-look-cover"
        } else if l.karaoke {
            "lyrics-look-alone"
        } else {
            "lyrics-look-both"
        };
        base = base.on_key_preview(move |_: &mut State, event, tx| {
            if !event.mods.is_empty() {
                return false;
            }
            let pictures = tx.focus_within("lyrics-looks");
            let to = match event.key {
                Key::Down if pictures => Some(next),
                Key::Up | Key::End if pictures => last.as_deref(),
                Key::Down if tx.focused() == Some(MENU) => Some(selected),
                Key::Home => Some(selected),
                Key::Up if tx.focused() == Some(next) => Some(selected),
                Key::Down if last.is_some() && tx.focused() == last.as_deref() => Some(selected),
                _ => None,
            };
            let Some(to) = to else { return false };
            tx.focus(to, true);
            true
        });
    }
    let window = rune::memo::window_size().unwrap_or_default();
    let base = match l.hangs.filter(|hangs| hangs.window == window) {
        Some(Hangs { from: at, side, .. }) => base
            .anchored_rect_fit(at, side, Align::Start, 8.)
            .anchored_scope(TRIGGER),
        None => base.anchored_fit(from, side, Align::Start, 8.),
    };
    // Mounted with the menu, and again in a window of another size.
    let hangs = el()
        .key(format!("lyrics-menu-in-{}-{}", window.0, window.1))
        .absolute(0., 0.)
        .size(0., 0.)
        .on_mount(move |_: &mut State, tx| {
            tx.live_only();
            tx.read_layout(from, move |s: &mut State, at, tx| {
                tx.live_only();
                s.lyrics.hangs = at.map(|from| Hangs { window, from, side });
            });
        });
    // Keep half the menu's inset inside the scroll area so the ring
    // around a picture stays clear of the clip at the top and sides.
    let base = base
        .padding(4.)
        .modal(true, |s: &mut State| s.post().send(close))
        .modal_wheel_outside(true)
        .child(hangs)
        .child(menu::guarded(
            col()
                .key("lyrics-settings-rows")
                .padding(4.)
                .w_full()
                .shrink()
                .min_h(0.)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children(rows),
        ));
    motion::pop(
        crate::frosted::Surface::Menu.apply(s, base),
        s.wheel.reduced.get(),
    )
}

/// Open the song's menu as a hand does, over "...".
#[cfg(all(test, feature = "probe"))]
pub(crate) fn open_song_menu(rt: &mut rune::Runtime<State>) {
    rt.click(TRIGGER);
    rt.frame(1. / 60.);
    rt.click("now-menu");
}

/// What the player can do with this song.
pub(crate) fn song_menu(s: &mut State) {
    if let Some(track) = s.current().cloned() {
        let source = s.source();
        s.open_track_menu(track, source);
    }
}

/// The strip at the page's foot that times the words, in this much room.
pub(crate) fn timing(s: &State, room: f32) -> Option<El> {
    let l = &s.lyrics;
    if !l.fit && l.taps.is_none() {
        return None;
    }
    let look = &s.look;
    let of = l.of;
    let button = |key: &str, name: &'static str, act: fn(&mut State)| {
        let name = s.tr(name);
        pill(look, Say::new(key, &name), false, None).on_press(move |s: &mut State| {
            if stands(s, of) {
                act(s);
            }
        })
    };
    let label = if l.taps.is_some() {
        s.tr("Click each line as you hear it start")
    } else {
        view::timing_label(s)
    };
    let taps = l.taps.is_some();
    // Break between the groups first. At full zoom even one group may
    // need two lines, so give each the width inside the strip's padding.
    let inner = (room - 20.).max(0.);
    let group = || {
        row()
            .max_w(inner)
            .gap(6.)
            .flex_wrap()
            .justify_center()
            .center_y()
    };
    let state = group()
        .child(
            rune::text(label)
                .font(Type::RowTitle.style())
                .color(look.ink)
                .key("lyrics-tap-help")
                .max_w(inner)
                .wrap()
                .px(8.),
        )
        .children((!taps).then(|| {
            button(
                "lyrics-sooner",
                /* tr */ "Sooner",
                |s| view::nudge(s, -1),
            )
            .description(s.tr("Lines half a second sooner"))
        }))
        .children((!taps).then(|| {
            button("lyrics-later", "Later", |s| view::nudge(s, 1))
                .description(s.tr("Lines half a second later"))
        }));
    let ends = group()
        .children((!taps).then(|| {
            let name = s.tr("Sync by tapping");
            let say = Say::new("lyrics-tap", &name);
            pill(look, say, false, None).on_press(move |s: &mut State, tx: &mut Tx| {
                if stands(s, of) {
                    view::tap_along(s, tx);
                }
            })
        }))
        .child(button("lyrics-reset", "Reset", view::reset_timing))
        .child(button("lyrics-tap-done", "Done", |s| {
            s.lyrics.fit = false;
            finish_taps(s);
        }));
    let mut base = float::surface(look, radius::SURFACE)
        .key("lyrics-timing")
        .drawn_rect_into(&l.strip_size.0)
        .role("group")
        .label(s.tr("Timing"))
        .max_w(room)
        .padding(10.)
        .child(group().child(state).child(ends));
    base = crate::frosted::Surface::Menu.apply(s, base);
    Some(motion::pop(base, s.wheel.reduced.get()))
}

/// The search for other lyrics, over the page.
pub(crate) fn chooser(s: &State, (w, h): (f32, f32)) -> Vec<El> {
    if !s.lyrics.picker.visible(s) || s.lyrics.picker.inline(s) {
        return Vec::new();
    }
    let look = &s.look;
    let width = (w - 40.).min(560.);
    let dialog = float::modal(look, radius::SURFACE)
        .key("lyrics-dialog")
        .role("dialog")
        .label(s.tr("Choose other lyrics"))
        .w(width)
        .h((h - 80.).min(620.))
        .shrink()
        .min_h(0.)
        .padding(12.)
        .child(options::choices(s, width < 336.));
    let dialog = crate::frosted::Surface::Dialog.apply(s, dialog);
    let layer = col()
        .key("lyrics-dialog-layer")
        .absolute(0., 0.)
        .size(w, h)
        .fill(look.scrim)
        .hit()
        .on_press(options::dismiss);
    let dialog = dialog.modal(true, |s: &mut State| s.lyrics.picker.close());
    let layer = crate::chrome::below(layer, dialog.hit(), 0.);
    motion::over(layer, s.wheel.reduced.get())
}
