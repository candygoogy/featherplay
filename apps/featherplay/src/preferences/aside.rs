//! What stands beside the form of a section when there is room: the answer to
//! the question somebody may have at the row they are at, or what the settings
//! make, a page of lyrics or the card that friends see on Discord. The keys
//! that work in the window are beside their own section.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use featherplay_core::{i18n, tr};
use featherplay_store::LyricsSize;
use rune::{El, Family, Pixels, Span, TextStyle, Tx, col, el, row, text};

use super::form::Form;
use super::services::card;
use super::table::{self, Tab, section};
use crate::ui::light::{Band, cast};
use crate::ui::motion;
use crate::ui::parts::{self, cover, say};
use crate::ui::tokens::{Type, radius};
use crate::{State, art, controls};

/// Between the form and what stands beside it.
pub(super) const BETWEEN: f32 = 48.;
/// The pointer rests this long on a row before the answer is about it.
const REST: Duration = Duration::from_millis(180);
const CORNER: f32 = 14.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    /// The form has all of the width.
    Alone,
    Answer,
    Sample,
    Keys,
}

impl Side {
    /// What a section has beside it where there is room.
    pub(super) fn of(s: &State, tab: Tab) -> Self {
        match tab {
            Tab::Lyrics if s.settings.lyrics => Self::Sample,
            Tab::Discord if card::available(s) => Self::Sample,
            Tab::Keyboard => Self::Keys,
            _ if section(tab).asks.is_some() => Self::Answer,
            _ => Self::Alone,
        }
    }

    pub(super) fn wide(self) -> f32 {
        match self {
            Self::Alone => 0.,
            Self::Answer => 304.,
            Self::Sample | Self::Keys => 360.,
        }
    }
}

/// Somebody is at this row, by a key or a press.
pub(super) fn ask(s: &mut State, name: &'static str) {
    let p = &mut s.preferences;
    p.resting = None;
    p.asked = Some(name);
}

/// The pointer came to a row, or left it.
pub(super) fn rest(s: &mut State, name: &'static str, over: bool, tx: &mut Tx) {
    let p = &mut s.preferences;
    if !over {
        p.resting.take_if(|(at, _)| *at == name);
    } else if p.asked != Some(name) {
        p.resting = Some((name, tx.clock() + REST.as_secs_f64()));
        tx.wake_after(REST);
    }
    tx.live_only();
}

/// Whether the answer is another one now.
pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let Some((name, at)) = s.preferences.resting else {
        return false;
    };
    let left = at - tx.clock();
    if left > 0.001 {
        tx.wake_after(Duration::from_secs_f64(left));
        return false;
    }
    ask(s, name);
    tx.animated();
    true
}

/// The question that the page answers now, and the answer.
pub(super) fn asked(s: &State, tab: Tab) -> Option<(&'static str, table::Asked)> {
    let row = s.preferences.asked.and_then(table::find);
    row.filter(|(at, _)| *at == tab)
        .and_then(|(_, e)| Some((e.name, e.asked(s)?)))
        .or_else(|| Some((section(tab).name, section(tab).asked(s)?)))
}

fn answer(f: &Form<'_>, tab: Tab) -> Option<El> {
    let (s, look) = (f.s, f.look);
    let (name, [question, answer]) = asked(s, tab)?;
    let mut one = col().key(format!("answer-{name}")).w_full().gap(8.);
    if let Some(edge) = look.edge {
        let line = el().pin(Some(0.), Some(0.), None, Some(0.));
        one = one.pl(20.).child(line.w(3.).fill(edge));
    }
    let one = one
        .child(
            text(s.tr(question))
                .font(Type::Section.style())
                .color(look.ink)
                .w_full()
                .wrap(),
        )
        .child(
            text(s.tr(answer))
                .font(Type::Text.style().lh(22.))
                .color(look.ink2)
                .w_full()
                .max_w(272.)
                .wrap(),
        );
    Some(motion::answers(one, f.still))
}

/// In this much height, with its top where the form begins.
pub(super) fn beside(f: &Form<'_>, tab: Tab, tall: f32) -> El {
    let wide = f.side.wide();
    let base = col()
        .w(wide)
        .key(format!("preferences-aside-{}", tab as usize));
    match tab {
        Tab::Lyrics => {
            let strip = strip_shown(f.s);
            let tall = if strip { tall - STRIP - CORNER } else { tall };
            let high = (wide * 1.2).min(tall).max(200.).round();
            base.child(song_page(f, (wide, high)))
                .children(strip.then(|| desktop(f.s, wide).mt(CORNER)))
        }
        Tab::Discord => base.child(card::view(f)),
        // What it says is part of what each control says of itself.
        _ => base.pt(NAMED).children(answer(f, tab)).a11y_hidden(),
    }
    .inert()
}

/// The name over the first panel, which the answer begins beside.
const NAMED: f32 = 33.;

/// Every key that works in the window.
pub(super) fn keys(f: &Form<'_>) -> El {
    let look = f.look;
    let (playing, moving): (Vec<_>, Vec<_>) =
        crate::menus::shortcuts(f.s).partition(|(.., playing)| *playing);
    let groups = [
        (/* tr */ "Playing", playing),
        (/* tr */ "Finding and moving", moving),
    ];
    let groups = groups.into_iter().map(|(name, keys)| {
        let rows = keys.into_iter().map(|(keys, does, _)| {
            let caps = parts::keys::caps(look, &keys, Type::Time, look.ink);
            row()
                .w_full()
                .min_h(30.)
                .gap(12.)
                .center_y()
                .child(
                    parts::words(&does, Type::SecondLine, look.ink)
                        .grow(1.)
                        .flex_basis(0.)
                        .min_w(0.),
                )
                .child(caps)
        });
        let name = say(&f.s.tr(name), Type::Button, look.ink2).role("heading");
        col().w_full().pt(14.).child(name.pb(2.)).children(rows)
    });
    col()
        .key("preferences-keys")
        .w(Side::Keys.wide())
        .px(14.)
        .pt(6.)
        .pb(14.)
        .radius(radius::SURFACE)
        .fill(look.raised)
        .border(1., look.edge.unwrap_or(look.hair))
        .children(groups)
}

/// The light of the song that plays, kept until it is another one.
#[derive(Default)]
pub(super) struct Light(RefCell<Option<Lit>>);

struct Lit {
    sleeve: Option<Arc<str>>,
    band: Band,
    pixels: Pixels,
}

/// The ground of the song's page.
fn ground(f: &Form<'_>, (wide, tall): (f32, f32)) -> El {
    let (s, look) = (f.s, f.look);
    let base = el()
        .size(wide, tall)
        .radius(CORNER)
        .clip_rounded(CORNER)
        .a11y_hidden()
        .fill(look.ground);
    if look.light.band.is_none() {
        return base.border(1., look.edge.unwrap_or(look.hair));
    }
    let light = lit(s, |lit| cover::lay(&lit.pixels, (wide, tall), (0., 0.)));
    base.children(light.map(|light| light.absolute(0., 0.)))
}

/// The light of the song that plays, and which cover it is of, for a ground that says
/// itself how large it is.
pub(crate) fn song_light(s: &State) -> Option<(String, El)> {
    lit(s, |lit| {
        let song = lit.sleeve.as_deref().unwrap_or_default().to_owned();
        (song, el().pixels(&lit.pixels).a11y_hidden())
    })
}

fn lit<T>(s: &State, read: impl FnOnce(&Lit) -> T) -> Option<T> {
    let band = s.look.light.band?;
    let sleeve = art::sleeve(s);
    let mut lit = s.preferences.light.0.borrow_mut();
    if !lit
        .as_ref()
        .is_some_and(|lit| lit.sleeve == sleeve && lit.band == band)
    {
        let cells = art::playing_cells(s);
        *lit = Some(Lit {
            pixels: cover::room(&cast(cells.as_ref(), band)),
            sleeve,
            band,
        });
    }
    lit.as_ref().map(read)
}

/// Lines that are about themselves, and the same in German.
const LINES: [(&str, &str); 9] = [
    (
        /* tr */ "This line has been sung",
        "Diese Zeile ist schon gesungen",
    ),
    (/* tr */ "So has this one", "Diese hier auch"),
    (
        /* tr */ "This is the line being sung",
        "Diese Zeile wird gerade gesungen",
    ),
    (
        /* tr */ "This one comes next",
        "Diese kommt als Nächstes",
    ),
    (
        /* tr */ "A longer line, to show how it wraps when the page is narrow",
        "Eine längere Zeile, die zeigt, wie sie auf einer schmalen Seite umbricht",
    ),
    (/* tr */ "Then a short one", "Dann eine kurze"),
    (
        /* tr */ "Another line, further away",
        "Noch eine Zeile, weiter weg",
    ),
    (
        /* tr */ "And one more after that",
        "Und danach noch eine",
    ),
    (
        /* tr */ "The page goes on like this",
        "So geht die Seite weiter",
    ),
];
const SUNG: usize = 2;

fn heading(size: f32) -> TextStyle {
    TextStyle::new(size, 700.)
        .family(Family::Named("Manrope"))
        .lh((size * 1.3).round())
        .tracking(-0.015 * size)
}

/// The lines `from..to`, as large as they are on the page.
fn lines(f: &Form<'_>, from: usize, to: usize) -> El {
    let (s, light) = (f.s, &f.look.light);
    let p = &s.settings;
    let size = match p.lyrics_size {
        LyricsSize::Small => 20.,
        LyricsSize::Medium => 24.,
        LyricsSize::Large => 30.,
    };
    let deep = crate::lyrics::effects(s);
    let into = crate::lyrics::language(&p.lyrics_translation_target);
    let german = into == "de" && i18n::selected() != "de";
    let named = i18n::languages().iter().find(|l| l.code == into);
    let other = tr!("This line in {}", named.map_or("English", |l| l.name));
    let [reading, meaning] = crate::lyrics::page::additions(size);
    let translation = |value: &str| {
        p.lyrics_translation.then(|| {
            text(value)
                .font(meaning.lh(meaning.size * 1.4))
                .color(light.ink2)
                .wrap()
                .mt(size * 0.09)
        })
    };
    let line = |i: usize| {
        let (said, translated) = LINES[i];
        let said = s.tr(said);
        let far = i.abs_diff(SUNG);
        let now = far == 0;
        let ink = if now { light.ink } else { light.ink2 };
        let mut words = text(&said).font(heading(size)).color(ink).wrap();
        if now && p.lyrics_word_timed {
            // About half of it, up to the end of a word.
            let half = said.len() * 3 / 5;
            let to = said
                .match_indices(' ')
                .map(|(at, _)| at)
                .min_by_key(|at| at.abs_diff(half))
                .unwrap_or(said.len());
            words = words
                .color(light.ink2)
                .spans([Span::new(0, to).color(light.ink)]);
        }
        if now && deep {
            words = words.text_shadow(0., 0., 22., light.ink.alpha(0.38));
        }
        let under = translation(if german { translated } else { &other });
        let whole = col().w_full().child(words).children(under);
        if deep && far > 0 {
            whole.blur([0.7, 1.4, 2.][far.min(3) - 1])
        } else {
            whole
        }
    };
    let latin = p.lyrics_romanization.then(|| {
        col()
            .w_full()
            .child(
                text("これは次の行です")
                    .font(heading(size))
                    .color(light.ink2),
            )
            .child(
                text("kore wa tsugi no gyō desu")
                    .font(reading.lh(reading.size * 1.4))
                    .color(light.ink2)
                    .mt(size * 0.045),
            )
            .children(translation(&other))
    });
    let mut all: Vec<_> = (from..to).map(line).collect();
    if let Some(latin) = latin {
        // It has to be in sight, whatever the size.
        if to < LINES.len() {
            all.pop();
        }
        all.insert(all.len().min(SUNG + 2), latin);
    }
    col().w_full().gap(12.).children(all)
}

fn song_page(f: &Form<'_>, (wide, tall): (f32, f32)) -> El {
    let (s, light) = (f.s, &f.look.light);
    let track = s.current();
    let (name, artist) = track.map_or_else(
        || (s.tr("Song title"), s.tr("Artist")),
        |track| (track.display_title().into_owned(), controls::artists(track)),
    );
    let sleeve = cover::cover(f.look, 44., art::playing_pixels(s));
    let head = row()
        .absolute(24., 22.)
        .w(wide - 48.)
        .gap(12.)
        .center_y()
        .child(sleeve)
        .child(
            col()
                .shrink()
                .min_w(0.)
                .child(say(&name, Type::PanelHead, light.ink))
                .child(say(&artist, Type::SecondLine, light.ink2)),
        );
    let page = ground(f, (wide, tall)).child(head);
    let lines = lines(f, 0, LINES.len()).absolute(24., 0.).w(wide - 48.);
    page.child(
        el().absolute(0., 92.)
            .size(wide, tall - 92.)
            .mask_fade_y(0., 0.22)
            .child(lines),
    )
}

/// Three of the lines, among the rows of a narrow page.
pub(super) fn sample(f: &Form<'_>) -> El {
    let p = &f.s.settings;
    let size: f32 = match p.lyrics_size {
        LyricsSize::Small => 26.,
        LyricsSize::Medium => 31.,
        LyricsSize::Large => 39.,
    };
    // The smaller lines under them.
    let small = 3. * f32::from(p.lyrics_translation) + f32::from(p.lyrics_romanization);
    let tall = (size * (3. + 0.66 * small) + 24. + 32.).round();
    ground(f, (f.col, tall)).child(el().absolute(18., 16.).w(f.col - 36.).child(lines(f, 1, 4)))
}

const STRIP: f32 = 64.;

fn strip_shown(s: &State) -> bool {
    s.settings.desktop_lyrics.on
        && featherplay_platform::supports(featherplay_platform::Feature::DesktopLyrics)
}

/// The strip over a desktop.
fn desktop(s: &State, wide: f32) -> El {
    use featherplay_store::StripSize;

    let size = match s.settings.desktop_lyrics.size {
        StripSize::Small => 13.,
        StripSize::Medium => 15.,
        StripSize::Large => 18.,
    };
    let words = text(s.tr(LINES[SUNG].0))
        .font(heading(size))
        .color(rune::Color::WHITE);
    let strip = row()
        .h(size + 20.)
        .px(18.)
        .center_y()
        .radius((size + 20.) * 0.5)
        .fill(rune::Color::srgb(0x11_1111).alpha(0.8))
        .child(words);
    row()
        .size(wide, STRIP)
        .center()
        .radius(CORNER)
        .fill(rune::Color::srgb(0x2f_5f96))
        .a11y_hidden()
        .child(strip)
}
