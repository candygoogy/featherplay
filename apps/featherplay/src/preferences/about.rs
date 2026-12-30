//! What this program is, what it is made with, and what helps when it breaks.

use featherplay_core::tr;
use rune::{El, Family, ScrollSpec, TextStyle, col, row};

use super::form::{Form, Row};
use super::services::{copy_diagnostics, open, open_logs};
use super::{Open, State};
use crate::ui::look::Look;
use crate::ui::parts;
use crate::ui::tokens::{Type, radius};

const MIT: &str = include_str!("../../../../LICENSE");
const HEADPHONES: &str = include_str!("../../../../crates/controller/data/headphones/NOTICE.md");
const MANROPE: &str = include_str!("../../ui/fonts/manrope/OFL.txt");
#[cfg(not(windows))]
const INTER: &str = include_str!("../../ui/fonts/inter/OFL.txt");

pub(super) fn updates(f: &Form<'_>) -> Row {
    #[cfg(not(feature = "probe"))]
    return super::update::row(f);
    #[cfg(feature = "probe")]
    f.press("pref-check-now", "Check now", |_| {})
        .text(tr!("Up to date. Checked just now.").into())
}

pub(super) fn version(f: &Form<'_>) -> El {
    let look = f.look;
    let link = |key: &str, label: &'static str, url: &'static str| {
        f.word(key, &f.tr(label), move |s: &mut State| open(s, url))
    };
    let words = col()
        .grow(1.)
        .flex_basis(0.)
        .min_w(0.)
        .child(parts::words(
            &format!("featherplay {}", env!("CARGO_PKG_VERSION")),
            Type::SettingTitle,
            look.ink,
        ))
        .child(f.note(&f.tr("A fast, lightweight desktop player for YouTube Music.")));
    let links = row().gap(16.).shrink().children([
        link(
            "pref-site",
            "Website",
            featherplay_controller::updates::SITE,
        ),
        link("pref-source", "Source code", env!("CARGO_PKG_REPOSITORY")),
    ]);
    let mark = crate::ui::brand(36.);
    let who = row().w_full().gap(12.).center_y().child(mark);
    if f.col < 500. {
        who.items_start().child(words.gap(4.).child(links))
    } else {
        who.child(words).child(links)
    }
}

pub(super) fn logs(f: &Form<'_>) -> Row {
    Row::new([
        f.pill(
            "pref-diagnostics",
            &f.tr("Copy diagnostics"),
            copy_diagnostics,
        ),
        f.pill("pref-logs", &f.tr("Open log folder"), open_logs),
    ])
}

/// A command to run elsewhere, and Copy where that isn't beside it already.
pub(super) fn command(look: &Look, command: &str, copy: Option<El>) -> El {
    let mut line = row()
        .w_full()
        .gap(12.)
        .center_y()
        .py(8.)
        .pl(12.)
        .pr(8.)
        .radius(radius::FIELD)
        .fill(look.tone);
    if let Some(edge) = look.edge {
        line = line.border(1., edge);
    }
    line.child(command_text(look, command)).children(copy)
}

pub(super) fn command_text(look: &Look, command: &str) -> El {
    parts::words(command, Type::SecondLine, look.ink)
        .font(mono())
        .selectable(true)
        .selection_style(look.selection())
        .wrap_anywhere()
        .grow(1.)
        .flex_basis(0.)
}

fn mono() -> TextStyle {
    TextStyle::new(12., 400.).lh(18.).family(Family::Mono)
}

struct Credit {
    name: &'static str,
    licence: String,
    text: Option<String>,
}

/// The main components. `THIRD_PARTY.md` has every one. The names of licences
/// stay as their authors wrote them.
const OPRA: &str = "Open Parametric Resource for Audio (OPRA)";

fn credits() -> Vec<Credit> {
    let credit = |name, licence: &str, text: Option<&str>| Credit {
        name,
        licence: licence.to_owned(),
        text: text.map(|text| text.trim().replace("\r\n", "\n")),
    };
    // Rune comes under the same licence, from other authors.
    let rune = MIT
        .lines()
        .map(|line| {
            if line.starts_with("Copyright") {
                "Copyright (c) 2026 Anomaly"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut all = vec![
        credit("featherplay", "MIT License", Some(MIT)),
        credit("Rune", "MIT License", Some(&rune)),
        credit(
            "Manrope",
            tr!("SIL Open Font License 1.1. The heading face, embedded."),
            Some(MANROPE),
        ),
    ];
    #[cfg(not(windows))]
    all.push(credit(
        "Inter",
        tr!("SIL Open Font License 1.1. The body face, embedded."),
        Some(INTER),
    ));
    all.push(credit("ytmapi-rs", "MIT License", None));
    all.push(credit(
        tr!("rodio and cpal"),
        "MIT or Apache 2.0; Apache 2.0",
        None,
    ));
    all.push(credit("Symphonia", "Mozilla Public License 2.0", None));
    all.push(credit("QuickJS-NG", "MIT License", None));
    all.push(credit(
        OPRA,
        tr!("Headphone data by the OPRA Contributors, including oratory1990, AutoEQ and Rtings/AutoEQ. Adapted for offline use under CC BY-SA 4.0."),
        Some(&HEADPHONES.replace("## Upstream AutoEQ Notice", "AutoEQ").replace(['#', '`'], "")),
    ));
    all.push(credit(
        tr!("tokio and reqwest"),
        "MIT License; MIT or Apache 2.0",
        None,
    ));
    let platform: &[(&str, &str)] = if cfg!(windows) {
        &[
            (
                "tray-icon, global-hotkey, keyring, windows-rs",
                "MIT or Apache 2.0",
            ),
            (
                "webview2-com, souvlaki, discord-rich-presence",
                "MIT License",
            ),
        ]
    } else {
        &[
            (
                "global-hotkey, keyring, x11rb, arboard",
                "MIT or Apache 2.0",
            ),
            ("zbus, discord-rich-presence", "MIT License"),
            ("ksni", "The Unlicense"),
            (
                "rustls, AWS-LC",
                "Apache 2.0, ISC or MIT; ISC, Apache 2.0, MIT and BSD 3-Clause",
            ),
        ]
    };
    all.extend(
        platform
            .iter()
            .map(|(names, licence)| credit(names, licence, None)),
    );
    all.push(credit(
        "yt-dlp",
        tr!("The Unlicense. Downloaded on first run, not bundled."),
        None,
    ));
    all.push(credit(
        "Deno",
        tr!("MIT License. Downloaded on first run, not bundled."),
        None,
    ));
    all.push(credit(
        tr!("Every other component"),
        tr!("Listed with its licence in THIRD_PARTY.md in the source repository."),
        None,
    ));
    all
}

pub(super) fn licences(f: &Form<'_>) -> El {
    let look = f.look;
    let one = |(i, credit): (usize, Credit)| {
        let words = col()
            .grow(1.)
            .flex_basis(0.)
            .min_w(0.)
            .child(parts::words(credit.name, Type::RowTitle, look.ink))
            .child(f.note(&credit.licence));
        let expanded = f.s.preferences.open == Some(Open::Licence(i));
        let show = credit.text.is_some().then(|| {
            let key = format!("pref-licence-{i}");
            let (word, label) = if expanded {
                (
                    f.tr("Hide licence"),
                    tr!("Hide the licence of {}", credit.name),
                )
            } else {
                (
                    f.tr("Show licence"),
                    tr!("Show the licence of {}", credit.name),
                )
            };
            f.word(&key, &word, move |s: &mut State| {
                super::editor::turn(s, Open::Licence(i));
            })
            .label(label)
            .expanded(expanded)
        });
        let source = (credit.name == OPRA).then(|| {
            row().w_full().flex_wrap().gap(12.).children([
                f.word("pref-opra-source", tr!("Source data"), |s| open(s, "https://github.com/opra-project/OPRA/tree/65bd1a0bb05c81f56f26cece3bb63324c730a5f5")),
                f.word("pref-opra-licence", "CC BY-SA 4.0", |s| open(s, "https://creativecommons.org/licenses/by-sa/4.0/")),
                f.word("pref-autoeq", "AutoEQ", |s| open(s, "https://github.com/jaakkopasanen/AutoEq")),
            ])
        });
        let text = credit.text.filter(|_| expanded).map(|text| {
            let mut paper = col()
                .key("pref-licence-text")
                .role("document")
                .label(credit.name)
                .focusable(true)
                .focus_ring(2., 2., look.ink)
                .w_full()
                .max_h(180.)
                .mt(8.)
                .padding(12.)
                .radius(radius::FIELD)
                .fill(look.tone)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    parts::words(&text, Type::SecondLine, look.ink2)
                        .font(mono())
                        .wrap_anywhere(),
                );
            if let Some(edge) = look.edge {
                paper = paper.border(1., edge);
            }
            paper
        });
        col()
            .role("listitem")
            .w_full()
            .py(8.)
            .child(
                row()
                    .w_full()
                    .gap(16.)
                    .center_y()
                    .child(words)
                    .children(show),
            )
            .children(source)
            .children(text)
    };
    col()
        .role("list")
        .label(f.tr("Licences"))
        .w_full()
        .children(credits().into_iter().enumerate().map(one))
        .child(
            f.note(&f.tr("featherplay is not affiliated with Google or YouTube."))
                .pt(8.),
        )
}
