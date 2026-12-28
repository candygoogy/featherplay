//! Colours, languages and what draws the window.

use featherplay_controller::controller::{AccountAction, Action, Change, QueueAction};
use featherplay_controller::task;
use featherplay_core::{i18n, tr};
use featherplay_store::{
    Accent, AccentColour, CardSize, ColourTheme, Renderer, Settings, TRANSLATION_FOLLOWS_APP,
    ThemeMode,
};
use rune::{Align, Color, El, Tx, col, el, row};

use super::editor::Field;
use super::form::{Answer, Form, Row};
use super::table::{Entry, own_colours};
use super::{Open, State, save};
use crate::ui::look::Look;
use crate::ui::parts::setting::{self, Hue};
use crate::ui::parts::slide::{Kind, Range, Shown, Slid, slide};
use crate::ui::parts::{self, Inks, Say, choice};
use crate::ui::tokens::Type;
use crate::ui::{Theme, ThemeFile, clip, open_folder, read_themes, theme_files, use_themes};

pub(super) fn languages(f: &Form<'_>, e: &Entry, lyrics: bool) -> Row {
    let p = &f.s.settings;
    let (selected, first) = if lyrics {
        (
            p.lyrics_translation_target.as_str(),
            (TRANSLATION_FOLLOWS_APP, "Same as the app"),
        )
    } else {
        (p.language.as_str(), ("system", "System"))
    };
    let own = i18n::languages()
        .iter()
        .filter(|l| !lyrics || l.code != "qps-ploc")
        .map(|l| Answer::new(l.code, l.name.to_owned()));
    let answers: Vec<_> = [first, ("en", "English")]
        .into_iter()
        .map(|(code, name)| Answer::new(code, f.tr(name)))
        .chain(own)
        .collect();
    let now = answers
        .iter()
        .map(|a| a.value)
        .find(|code| *code == selected)
        .unwrap_or(first.0);
    f.answers(e, Some(now), None, answers, move |s, code| {
        let code = code.into();
        save(
            s,
            if lyrics {
                Change::LyricsTranslationTarget(code)
            } else {
                Change::Language(code)
            },
        );
    })
}

fn contrast(dark: bool) -> ColourTheme {
    if dark {
        ColourTheme::HighContrastDark
    } else {
        ColourTheme::HighContrastLight
    }
}

fn dark(mode: ThemeMode, system_dark: bool) -> bool {
    match mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => system_dark,
    }
}

// Follow desktop changes without replacing the saved System preference.
pub(crate) fn match_contrast(settings: &mut Settings, dark: bool) {
    if settings.colour_theme.high_contrast() {
        settings.colour_theme = contrast(dark);
    }
}

pub(super) fn save_theme(s: &mut State, change: Change) -> bool {
    let p = &s.settings;
    let paired = match change {
        Change::Theme(mode) if p.colour_theme.high_contrast() => {
            let theme = contrast(dark(mode, s.system_dark));
            (theme != p.colour_theme || p.theme == ThemeMode::System)
                .then_some(Change::ColourTheme(theme))
        }
        Change::ColourTheme(theme)
            if theme.high_contrast() && theme != contrast(dark(p.theme, s.system_dark)) =>
        {
            Some(Change::Theme(if theme == ColourTheme::HighContrastDark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            }))
        }
        _ => None,
    };
    for edit in std::iter::once(change).chain(paired) {
        if !s.send(Action::Account(AccountAction::Set(edit.clone()))) {
            return false;
        }
        edit.apply(&mut s.settings);
    }
    s.update_theme();
    true
}

/// The names of the themes, in the order of `ColourTheme::ALL`. The last two are
/// the switch for high contrast.
const THEMES: [&str; 9] = [
    "Default",
    "Catppuccin Mocha",
    "Catppuccin Latte",
    "Dracula",
    "Nord",
    "Gruvbox Dark",
    "Gruvbox Light",
    "High contrast dark",
    "High contrast light",
];

fn theme_name(s: &State) -> String {
    let p = &s.settings;
    ColourTheme::ALL
        .iter()
        .position(|theme| *theme == p.colour_theme)
        .map(|i| s.tr(THEMES[i]))
        .or_else(|| own_theme(p).map(|theme| theme.name))
        .unwrap_or_default()
}

/// The file of the theme that is set, if that is one's own and still there.
pub(super) fn own_theme(p: &Settings) -> Option<ThemeFile> {
    let stem = p
        .custom_theme
        .as_ref()
        .filter(|_| p.colour_theme == ColourTheme::Custom)?;
    theme_files().into_iter().find(|theme| theme.stem == *stem)
}

#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Built(ColourTheme),
    Own(String),
}

pub(super) fn appearance(f: &Form<'_>, e: &Entry) -> Row {
    let p = &f.s.settings;
    let modes = [
        (ThemeMode::Dark, f.tr("Dark")),
        // Not the light of a weight or a strength.
        (ThemeMode::Light, tr!("appearance" => "Light").to_owned()),
        (ThemeMode::System, f.tr("System")),
    ];
    if own_colours(p) {
        let mode = modes
            .iter()
            .find(|(mode, _)| *mode == p.theme)
            .map_or("", |(_, name)| name.as_str());
        return f.quiet(&f.tr("Set by the theme")).text(tr!(
            "{0} brings its own light or dark. Your choice, {1}, comes back with the Default theme.",
            theme_name(f.s),
            mode
        ));
    }
    let modes = modes.map(|(mode, name)| Answer::new(mode, name)).into();
    f.answers(e, Some(p.theme), None, modes, |s, mode| {
        save(s, Change::Theme(mode));
    })
}

/// Between the tiles, and the widths from which three and four stand side by
/// side.
const TILES: f32 = 10.;
const THREE: f32 = 540.;
const FOUR: f32 = 560.;

/// Every theme in its own colours, which are worked out as they are for the
/// window.
fn tiles(f: &Form<'_>, e: &Entry, themes: Vec<(Pick, String)>, now: &Pick) -> El {
    let s = f.s;
    let across = match f.col {
        room if room < THREE => 2.,
        room if room < FOUR => 3.,
        _ => 4.,
    };
    let wide = ((f.col - TILES * (across - 1.)) / across).floor();
    let night = dark(s.settings.theme, s.system_dark);
    let mut p = s.settings.clone();
    let mut all = choice::one_of_several(&e.label(s))
        .shrink()
        .center_y()
        .description(s.tr(e.text))
        .w_full()
        .flex_wrap()
        .gap(TILES)
        .py(4.);
    for (i, (pick, name)) in themes.into_iter().enumerate() {
        match &pick {
            Pick::Built(theme) => p.colour_theme = *theme,
            Pick::Own(stem) => {
                p.colour_theme = ColourTheme::Custom;
                p.custom_theme = Some(stem.clone());
            }
        }
        let theme = Theme::new(&p, night);
        let of = Look::new(&theme);
        let chosen = pick == *now;
        // The selected swatch includes the current cover or the colour being tried.
        let first = if chosen && !s.theme.system {
            f.look.accent
        } else if p.accent == Accent::Cover && !(theme.themed && p.theme_accent) {
            of.solid
        } else {
            of.accent
        };
        let key = format!("pref-{}-{i}", e.name);
        let tile = setting::tile(f.look, Say::new(&key, &name), &of, first, chosen)
            .w(wide)
            .focus_selected(chosen)
            .on_press(move |s: &mut State| pick_theme(s, &pick));
        all = all.child(tile);
    }
    all
}

fn pick_theme(s: &mut State, pick: &Pick) {
    // The Default one shows as chosen where a theme's file is gone, and can
    // still be chosen then.
    if *pick == saved(&s.settings) {
        return;
    }
    match pick {
        Pick::Built(theme) => {
            save(s, Change::ColourTheme(*theme));
        }
        Pick::Own(stem) => {
            if save(s, Change::CustomTheme(Some(stem.clone())))
                && s.settings.colour_theme != ColourTheme::Custom
            {
                save(s, Change::ColourTheme(ColourTheme::Custom));
            }
        }
    }
}

fn saved(p: &Settings) -> Pick {
    match (p.colour_theme, &p.custom_theme) {
        (ColourTheme::Custom, Some(stem)) => Pick::Own(stem.clone()),
        (theme, _) => Pick::Built(theme),
    }
}

/// What there is to say about the files: the one in use cannot be, others
/// cannot be, or the one in use is hard to read. The second is the whole story,
/// where there is more to it.
fn told(p: &Settings, files: &[ThemeFile]) -> Option<(bool, String, String)> {
    let file = |theme: &ThemeFile| format!("{}.toml", clip(&theme.stem));
    let why = |theme: &ThemeFile| Some(format!("{}: {}.", file(theme), theme.wrong()?));
    let used = own_theme(p);
    if p.colour_theme == ColourTheme::Custom {
        let Some(used) = &used else {
            let stem = clip(p.custom_theme.as_deref().unwrap_or_default());
            let gone = tr!("{}.toml is gone, so the Default shows.", stem);
            return Some((true, gone, String::new()));
        };
        if let Some(why) = why(used) {
            let said = tr!(
                "{}.toml can't be used, so the Default shows.",
                clip(&used.stem)
            );
            return Some((true, said, why));
        }
    }
    let whys: Vec<_> = files.iter().filter_map(why).collect();
    if !whys.is_empty() {
        let refused = files.iter().filter(|theme| theme.wrong().is_some());
        let names: Vec<_> = refused.map(file).collect();
        let said = tr!("Not used: {}.", names.join(", "));
        return Some((true, said, whys.join("\n")));
    }
    let used = used.filter(|theme| !theme.faint.is_empty())?;
    let why = tr!(
        "Text and the accent need 4.5:1 against what they're on. Short of it: {}.",
        used.faint.join(", ")
    );
    let changed = tr!("Drawn a little differently here, so it stays readable.");
    Some((
        false,
        tr!("{}.toml is hard to read in places.", clip(&used.stem)),
        format!("{why} {changed}"),
    ))
}

/// A sentence under the themes, with the rest of it where that is asked for.
fn told_of(f: &Form<'_>, (wrong, said, why): (bool, String, String)) -> El {
    let said = if wrong { f.wrong(&said) } else { f.note(&said) };
    let line = row().w_full().gap(10.).items_start();
    let line = line.child(said.grow(1.).flex_basis(0.).min_w(0.));
    let told = col().key("pref-theme-note").w_full().pt(4.).gap(4.);
    if why.is_empty() {
        return told.child(line);
    }
    let open = f.s.preferences.open == Some(Open::Themes);
    let ask = f
        .word("pref-theme-why", &f.tr(/* tr */ "Why?"), |s| {
            super::editor::turn(s, Open::Themes)
        })
        .expanded(open);
    let why = open.then(|| f.note(&why).key("pref-theme-whys"));
    told.child(line.child(ask)).children(why)
}

pub(super) fn theme(f: &Form<'_>, e: &Entry) -> Row {
    let p = &f.s.settings;
    let files = theme_files();
    let own = files.iter().filter(|theme| theme.wrong().is_none());
    let themes: Vec<_> = ColourTheme::ALL
        .into_iter()
        .zip(THEMES)
        .filter(|(theme, _)| !theme.high_contrast())
        .map(|(theme, name)| (Pick::Built(theme), f.tr(name)))
        .chain(own.map(|theme| (Pick::Own(theme.stem.clone()), theme.name.clone())))
        .collect();
    let mut now = saved(p);
    if p.colour_theme == ColourTheme::Custom && !own_colours(p) {
        now = Pick::Built(ColourTheme::Default);
    }
    let answers = themes
        .iter()
        .fold(String::new(), |all, (_, name)| all + " " + name);
    let at = themes.iter().position(|(pick, _)| *pick == now);
    let mut row = Row::default();
    if !f.reads {
        row = Row::new(own_files(f))
            .safe(format!("pref-{}-{}", e.name, at.unwrap_or(0)))
            .under([tiles(f, e, themes, &now)])
            .under(told(p, &files).map(|told| told_of(f, told)));
    }
    row.answers = answers;
    if !own_colours(p) {
        return row;
    }
    let name = theme_name(f.s);
    row.text(if f.s.theme.dark {
        tr!(
            "{} is a dark theme. Appearance applies to the Default theme.",
            name
        )
    } else {
        tr!(
            "{} is a light theme. Appearance applies to the Default theme.",
            name
        )
    })
}

/// The files of one's own themes.
fn own_files(f: &Form<'_>) -> [El; 2] {
    let folder = f.pill(
        "pref-theme-folder",
        &f.tr("Open folder"),
        |s: &mut State| {
            let open = || {
                let dir = featherplay_store::Paths::resolve().themes();
                open_folder(&dir).is_ok() && featherplay_platform::open::path(&dir).is_ok()
            };
            super::services::opens(s, open, /* tr */ "Couldn't open the themes folder.");
        },
    );
    let refresh = f.pill(
        "pref-theme-refresh",
        &f.tr(/* tr */ "Reload"),
        super::reload_themes,
    );
    [refresh, folder]
}

/// The looks at the folder of themes, one at a time.
#[derive(Default)]
pub(super) struct Reads {
    busy: bool,
    /// Reload was pressed during one that may have passed a file already.
    again: bool,
}

impl Reads {
    fn starts(&mut self, all: bool) -> bool {
        self.again |= self.busy && all;
        !std::mem::replace(&mut self.busy, true)
    }

    /// Whether another one has to follow.
    fn ends(&mut self) -> bool {
        self.busy = false;
        std::mem::take(&mut self.again)
    }
}

/// Look at the folder again, off this thread, as it can lie on a slow share. It
/// happens as Settings opens and as the window comes back.
pub(crate) fn refresh_themes(s: &mut State) {
    look_at_themes(s, false);
}

/// Every file again, also one that says it has not changed.
pub(super) fn reload_themes(s: &mut State) {
    look_at_themes(s, true);
}

fn look_at_themes(s: &mut State, all: bool) {
    if cfg!(feature = "probe") || !s.preferences.themes.starts(all) {
        return;
    }
    let post = s.post();
    task::blocking_detached(&s.transport.runtime, move || {
        let themes = read_themes(&featherplay_store::Paths::resolve().themes(), all);
        post.send(|s: &mut State| {
            let again = s.preferences.themes.ends();
            // Hidden again, it is looked at as the window comes back.
            if let Some(themes) = themes.filter(|_| !s.hidden) {
                use_themes(themes);
                s.update_theme();
            }
            if again {
                reload_themes(s);
            }
        });
    });
}

/// The names of the accents, in the order of `Accent::ALL`, and the fixed ones'
/// colours.
const ACCENTS: [(&str, u32); 7] = [
    ("From the cover", 0),
    ("Red", 0xe5484d),
    ("Rose", 0xe54886),
    ("Amber", 0xd98a1f),
    ("Teal", 0x1fa294),
    ("Violet", 0x8b6be8),
    ("Custom…", 0),
];

/// Whether the accent is a colour of one's own, with its field in the row.
pub(super) fn own_accent(s: &State) -> bool {
    let p = &s.settings;
    let themed = p.theme_accent && own_colours(p);
    let set = p.colour_theme.high_contrast() || s.system_contrast.is_some();
    p.accent == Accent::Custom && !themed && !set
}

pub(super) fn accent(f: &Form<'_>, e: &Entry) -> Row {
    let p = &f.s.settings;
    if p.colour_theme.high_contrast() {
        return f.quiet(&f.tr("Set by the theme")).text(String::new());
    }
    let mut dots = choice::one_of_several(&e.label(f.s))
        .shrink()
        .center_y()
        .gap(2.)
        .mr(-5.);
    let mut chosen = String::new();
    let mut at = format!("pref-{}-theme", e.name);
    let mut answers = String::new();
    // A theme with colours of its own has an accent too.
    let themed = own_colours(p);
    let own = themed && p.theme_accent;
    if themed {
        let of = Settings {
            theme_accent: true,
            ..p.clone()
        };
        let hue = Hue::Plain(Theme::new(&of, f.s.theme.dark).accent);
        let name = f.tr(/* tr */ "From the theme");
        let key = format!("pref-{}-theme", e.name);
        let say = Say::new(&key, &name).can(f.can());
        let dot = setting::dot(f.look, say, hue, own).focus_selected(own);
        dots = dots.child(f.does(dot, |s| {
            save(s, Change::ThemeAccent(true));
        }));
        answers = name;
    }
    if own {
        chosen = answers.clone();
    }
    for (i, (accent, (name, colour))) in Accent::ALL.into_iter().zip(ACCENTS).enumerate() {
        let name = f.tr(name);
        let hue = match accent {
            Accent::Cover => Hue::Cover,
            Accent::Custom => Hue::Any,
            _ => Hue::Plain(Color::srgb(colour)),
        };
        answers = answers + " " + &name;
        let on = !own && accent == p.accent;
        let key = format!("pref-{}-{i}", e.name);
        let say = Say::new(&key, &name).can(f.can());
        let dot = setting::dot(f.look, say, hue, on).focus_selected(on);
        dots = dots.child(f.does(dot, move |s| {
            if save(s, Change::Accent(accent)) && own {
                save(s, Change::ThemeAccent(false));
            }
        }));
        if on {
            chosen = name;
            at = key;
        }
    }
    let mut row = Row::new([dots]);
    // What decides instead is said there.
    if f.needs.is_none() {
        row = row.text(match p.accent {
            Accent::Cover if !own => f.tr(e.text),
            _ => chosen,
        });
    }
    row.answers = answers;
    row.safe = Some(at);
    if own_accent(f.s) {
        row = row.under([colour(f)]);
    }
    row
}

/// A colour for every hue, about as bright and as strong as the fixed ones.
fn coloured(hue: f32) -> AccentColour {
    let a = hue.rem_euclid(360.) / 60.;
    let part = |x: f32| (255. * (x.clamp(0., 1.) * 0.62 + 0.235)).round() as u32;
    let [r, g, b] = [
        part((a - 3.).abs() - 1.),
        part(2. - (a - 2.).abs()),
        part(2. - (a - 4.).abs()),
    ];
    AccentColour(r << 16 | g << 8 | b)
}

fn hue(colour: AccentColour) -> f32 {
    let [r, g, b] = [16, 8, 0].map(|by| (colour.0 >> by & 0xff) as f32);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let span = most - least;
    if span == 0. {
        return 0.;
    }
    let sixth = if most == r {
        (g - b) / span
    } else if most == g {
        2. + (b - r) / span
    } else {
        4. + (r - g) / span
    };
    (sixth * 60.).rem_euclid(360.)
}

/// The colour in the hand shows in the whole window, and is not saved.
pub(super) fn try_on(s: &mut State, colour: Option<AccentColour>) {
    if s.preferences.slides.tried != colour {
        s.preferences.slides.tried = colour;
        s.update_theme();
    }
}

fn slid(s: &mut State, slid: Slid, tx: &mut Tx) {
    if !matches!(slid, Slid::To(_)) {
        try_on(s, None);
    }
    let now = hue(s.settings.custom_accent);
    let next = match slid {
        Slid::Release(at) => at * 360.,
        Slid::Step(by) => (now + 5. * by as f32).clamp(0., 359.),
        Slid::End(true) => 359.,
        Slid::End(false) => 0.,
        Slid::To(at) => {
            let colour = Some(coloured((at * 360.).min(359.)));
            if s.preferences.slides.tried == colour {
                tx.live_only();
            }
            return try_on(s, colour);
        }
        Slid::Grab | Slid::Cancel => return,
    };
    s.preferences.drafts.drop(Field::Colour);
    save(s, Change::CustomAccent(coloured(next.min(359.))));
}

/// The line of colours, the code of the one that is chosen, and what becomes
/// of it in the dark and in the light.
fn colour(f: &Form<'_>) -> El {
    let s = f.s;
    let slider = &s.preferences.slides.hue;
    let picked = s.preferences.slides.tried.unwrap_or_else(|| {
        slider.set(hue(s.settings.custom_accent) / 360., &[]);
        s.settings.custom_accent
    });
    let code = picked.to_string();
    let label = f.tr("Custom colour");
    let range = Range {
        now: hue(picked).round().into(),
        end: 360.,
        step: 5.,
        said: &code,
    };
    let shown = Shown {
        still: f.still,
        ..Shown::default()
    };
    let line = slide(
        f.look,
        Inks::plain(f.look),
        Kind::Hue,
        Say::new("pref-Hue", &label),
        f.col,
        range,
        slider,
        shown,
        |s: &mut State| &mut s.preferences.slides.hue,
        slid,
    );
    let text = s.preferences.drafts.text(Field::Colour);
    let dirty = !text.is_empty() && text != code;
    let of = Settings {
        custom_accent: picked,
        ..s.settings.clone()
    };
    let mut as_is = true;
    let mut seen = Vec::new();
    // A theme is one of the two.
    let only = own_colours(&of).then_some(s.theme.dark);
    for (dark, name) in [
        (true, f.tr("Dark")),
        (false, tr!("appearance" => "Light").to_owned()),
    ] {
        if only.is_some_and(|only| only != dark) {
            continue;
        }
        let drawn = Theme::new(&of, dark).accent;
        let hex = drawn.hex()[..7].to_uppercase();
        as_is &= hex == code;
        let dot = el().size(24., 24.).radius(12.).fill(drawn);
        let dot = dot.border(1., f.look.ink.alpha(0.14)).a11y_hidden();
        let hex = parts::say(&hex, Type::SecondLine, f.look.ink);
        let word = parts::say(&name, Type::SecondLine, f.look.ink2);
        let pair = row().gap(8.).center_y().child(dot);
        seen.push(pair.child(word).child(hex));
    }
    let told = if as_is {
        f.tr("Drawn as picked.")
    } else {
        f.tr("Drawn a little differently here, so it stays readable.")
    };

    let field = f
        .field(Field::Colour, &f.tr("Colour code"), code, "")
        .w(104.);
    let typed = row()
        .gap(8.)
        .center_y()
        .child(field)
        .children(dirty.then(|| f.save(Field::Colour)));
    let shown = row().w_full().gap(16.).center_y().flex_wrap();
    let shown = shown.child(typed).children(seen);
    let base = col().w_full().pt(2.).gap(12.).child(line).child(shown);
    // A rejected draft hasn't been drawn. Explain how to fix it in the
    // place that normally describes the chosen colour.
    base.child(f.wrong_in(Field::Colour).unwrap_or_else(|| f.note(&told)))
}

pub(super) fn zoom(f: &Form<'_>, e: &Entry) -> Row {
    let now = f.s.settings.zoom;
    let said = format!("{now}%");
    let step = |s: &mut State, by: i32| {
        let now = s.settings.zoom;
        let next = if by < 0 {
            Settings::ZOOMS.into_iter().rev().find(|&z| z < now)
        } else {
            Settings::ZOOMS.into_iter().find(|&z| z > now)
        };
        if let Some(next) = next {
            save(s, Change::Zoom(next));
        }
    };
    let value = crate::ui::figures::label(&said, Type::Button, f.look.ink)
        .key("pref-zoom-value")
        .role("status")
        .label(&said)
        .min_w(76.)
        .align(Align::Center)
        .focusable(true)
        .tab_index(-1)
        .keyboard_focus_only();
    let value = crate::ui::tokens::ring(f.look, value, false);
    let goes = [
        Settings::ZOOMS.first().is_some_and(|&z| z < now),
        Settings::ZOOMS.last().is_some_and(|&z| z > now),
    ];
    let steps = f.steps(
        &e.label(f.s),
        &said,
        value,
        [/* tr */ "Zoom out", /* tr */ "Zoom in"],
        goes,
        step,
    );
    let mut row = Row::new([]).safe(format!("pref-{}-less", e.label(f.s)));
    if now != Settings::ZOOM {
        let reset = f.word("pref-reset-Zoom", &f.tr("Reset"), |s: &mut State| {
            save(s, Change::Zoom(Settings::ZOOM));
        });
        row.controls.push(reset.focus_return("pref-zoom-value"));
    }
    // Keep both buttons mounted when Reset appears or goes away.
    row.controls.push(steps.key("pref-zoom-steps"));
    row
}

pub(super) fn side_panel(f: &Form<'_>, e: &Entry) -> Row {
    f.switch(e, f.s.settings.nowplaying_side_open, |s: &mut State| {
        let open = !s.settings.nowplaying_side_open;
        if s.send(Action::Queue(QueueAction::SidePanelOpen(open))) {
            s.settings.nowplaying_side_open = open;
        }
    })
}

pub(super) fn high_contrast(f: &Form<'_>, e: &Entry) -> Row {
    f.switch(
        e,
        f.s.settings.colour_theme.high_contrast(),
        |s: &mut State| {
            let p = &s.settings;
            let theme = if p.colour_theme.high_contrast() {
                ColourTheme::Default
            } else {
                contrast(dark(p.theme, s.system_dark))
            };
            save(s, Change::ColourTheme(theme));
        },
    )
}

pub(super) fn title_bar(f: &Form<'_>, e: &Entry) -> Row {
    f.pick(
        e,
        f.s.settings.system_title_bar,
        [(false, "Integrated"), (true, "System")],
        |_, v| Change::SystemTitleBar(v),
    )
}

/// The least width of the form with some covers in the row of Card size, and
/// under it the least that has room for a quarter of Library.
const COVERS: f32 = 760.;
const QUARTER: f32 = 540.;

/// The sizes, with as many covers beside them as Library has across.
pub(super) fn cards(f: &Form<'_>, e: &Entry) -> Row {
    let p = &f.s.settings;
    let sizes = CardSize::ALL.into_iter().zip(["Small", "Medium", "Large"]);
    let mut row = f.pick(e, p.card_size, sizes, |_, v| Change::CardSize(v));
    if p.library_list_view {
        return row.text(f.tr(
            /* tr */
            "Library is in list view. Cards still appear in Search and discographies.",
        ));
    }
    if f.reads {
        return row;
    }
    let (side, gap) = crate::browse::rows::card_size(p.card_size, f.page);
    let count = ((f.page + gap) / (side + gap)).floor().max(1.);
    let most = if f.col < QUARTER { 126. } else { 252. };
    let (wide, gap) = ((f.page * 0.25).min(most), gap * 0.25);
    let small = ((wide - gap * (count - 1.)) / count).clamp(4., 48.).floor();
    let covers = crate::art::some_covers(f.s, count as usize, small);
    let shelf =
        rune::row()
            .shrink_by(0.)
            .h(48.)
            .gap(gap)
            .center_y()
            .a11y_hidden()
            .key("pref-covers")
            .children(covers.into_iter().map(|cover| {
                parts::cover::cover(f.look, small, cover).radius((small * 0.05).max(1.))
            }));
    row.about = tr!("{} across in Library", count as usize);
    if f.col >= COVERS {
        row.controls.insert(0, shelf);
        return row;
    }
    let sizes = std::mem::take(&mut row.controls)
        .into_iter()
        .map(|sizes| sizes.append_control_description(&row.about));
    let under = rune::row()
        .w_full()
        .flex_wrap()
        .justify_between()
        .center_y()
        .gap(10.)
        .child(shelf)
        .children(sizes);
    row.under([under])
}

pub(super) fn background(f: &Form<'_>, e: &Entry) -> Row {
    use featherplay_store::Backdrop;

    let p = &f.s.settings;
    let row = f.pick(
        e,
        p.backdrop,
        [
            (Backdrop::Solid, "Solid"),
            (Backdrop::Mica, "Mica"),
            (Backdrop::MicaAlt, "Mica Alt"),
        ],
        |_, v| Change::Backdrop(v),
    );
    if p.colour_theme != ColourTheme::Default && f.s.system_contrast.is_none() {
        return row.text(f.tr(if f.s.theme.themed {
            /* tr */
            "This theme uses Solid. Your background choice applies to the Default theme."
        } else {
            /* tr */
            "Using Solid until you fix the theme file or choose Default."
        }));
    }
    #[cfg(all(windows, not(feature = "probe")))]
    if let Some(why) = f.s.appearance.background_note(p) {
        return row.under([f.note(&f.tr(why))]);
    }
    row
}

pub(super) fn draw_with(f: &Form<'_>, e: &Entry) -> Row {
    let s = f.s;
    let answers = [
        (Renderer::Gpu, "Graphics card"),
        (Renderer::Software, "Processor"),
    ];
    let answers = answers
        .into_iter()
        .map(|(value, label)| Answer::new(value, f.tr(label)))
        .collect();
    let row = f.answers(e, Some(s.settings.renderer), None, answers, |s, choice| {
        crate::renderer::request(s, choice);
    });
    if let Some(next) = s.renderer.pending() {
        return row.text(f.tr(match next {
            Renderer::Gpu => "Switching to the graphics card…",
            Renderer::Software => "Switching to the processor…",
        }));
    }
    if let Some(why) = s.renderer.failure() {
        return row.under([f.wrong(&f.tr(why))]);
    }
    let asked = s.settings.renderer == Renderer::Gpu;
    #[cfg(feature = "probe")]
    let hardware = Some(asked);
    #[cfg(not(feature = "probe"))]
    let hardware = s.appearance.renderer().map(rune::RenderTier::is_hardware);
    let Some(hardware) = hardware else { return row };
    let name = if hardware {
        let card = f.cx.gpu_adapter_info();
        card.map(|card| plain(&card.name)).unwrap_or_default()
    } else {
        f.s.preferences.system.processor.clone()
    };
    let said = if hardware != asked && cfg!(not(any(windows, target_os = "linux"))) {
        f.tr(/* tr */ "Restart featherplay to change this.")
    } else if asked && !hardware {
        f.tr("Drawing with the processor for now: the graphics card couldn't be used.")
    } else {
        match (hardware, name.is_empty()) {
            (true, true) => f.tr("Drawing with the graphics card"),
            (true, false) => tr!("Drawing with the graphics card · {}", name),
            (false, true) => f.tr("Drawing with the processor"),
            (false, false) => tr!("Drawing with the processor · {}", name),
        }
    };
    row.under([f.status(&said, hardware || !asked)])
}

/// The name of a part of the PC without the trademark signs that some have.
pub(super) fn plain(name: &str) -> String {
    let marks = ["(R)", "(r)", "(TM)", "(tm)", "®", "™"];
    let bare = marks
        .iter()
        .fold(name.to_owned(), |name, mark| name.replace(mark, " "));
    clip(&bare.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
#[test]
fn parts_are_named_without_their_signs() {
    assert_eq!(plain("Intel(R) Core(TM)  i7 CPU "), "Intel Core i7 CPU");
}

#[cfg(test)]
#[test]
fn a_hue_survives_the_colour_it_is_kept_as() {
    for degrees in 0..360 {
        let degrees = degrees as f32;
        assert!((hue(coloured(degrees)) - degrees).abs() < 1.);
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn high_contrast_follows_appearance_and_the_opposite_card_changes_it() {
    use ColourTheme::{CatppuccinMocha, HighContrastDark, HighContrastLight};
    use ThemeMode::{Dark, Light, System};

    let mut s = crate::probe::start("settings", true).unwrap();
    assert!(save(&mut s, Change::Theme(Light)));
    assert!(save(&mut s, Change::ColourTheme(CatppuccinMocha)));
    assert!(s.theme.dark);
    assert_eq!(s.settings.theme, Light);
    assert!(save(&mut s, Change::ColourTheme(HighContrastLight)));
    assert!(s.theme.high_contrast && !s.theme.dark);
    let mut actions = s.transport.capture_actions();
    assert!(save(&mut s, Change::Theme(Dark)));
    assert_eq!(s.settings.colour_theme, HighContrastDark);
    assert!(s.theme.high_contrast && s.theme.dark);
    assert!(save(&mut s, Change::ColourTheme(HighContrastLight)));
    assert_eq!(s.settings.theme, Light);
    assert!(!s.theme.dark);
    s.transport.restore_actions();
    for expected in [Dark, Light] {
        let mut saved = Settings::default();
        for _ in 0..2 {
            let Action::Account(AccountAction::Set(change)) = actions.try_recv().unwrap() else {
                panic!("expected a settings change")
            };
            change.apply(&mut saved);
        }
        assert_eq!(saved.theme, expected);
        assert_eq!(saved.colour_theme, contrast(expected == Dark));
    }

    s.system_dark = true;
    assert!(save(&mut s, Change::Theme(System)));
    assert_eq!(s.settings.colour_theme, HighContrastDark);
    s.system_dark = false;
    s.update_theme();
    assert_eq!(s.settings.colour_theme, HighContrastLight);
    assert!(!s.theme.dark);
    assert!(save(&mut s, Change::ColourTheme(HighContrastLight)));
    assert_eq!(s.settings.theme, System);
    assert!(save(&mut s, Change::ColourTheme(HighContrastDark)));
    assert_eq!(s.settings.theme, Dark);
}
