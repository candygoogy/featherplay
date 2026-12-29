//! Where a file is asked for, beside the ways to get one.
use featherplay_controller::playlist_import::Import;
use rune::{col, el, row};

use super::guide::{Ends, Guide};
use super::*;
use crate::ui::motion;
use crate::ui::parts::{Glyph, Say, button, words as text};
use crate::ui::size::Class;
use crate::ui::tokens::{Type, radius};

#[derive(Default)]
pub(super) struct Start {
    pub import: Option<Import>,
    /// The name of its file.
    pub file: String,
    /// Which of its playlists are wanted.
    pub chosen: Vec<bool>,
    pub reads: Reads,
    pub guide: Guide,
}

#[derive(Default, PartialEq)]
pub(super) enum Reads {
    #[default]
    Nothing,
    /// The number of the reading, and what is in the file once that is known.
    Has(u64, Option<String>),
    /// What is the matter, and what helps.
    Wrong(String, String),
}

/// A sign in a circle.
pub(super) fn sign(s: &State, glyph: Glyph, side: f32) -> El {
    el().size(side, side)
        .radius(side * 0.5)
        .fill(s.look.tone)
        .center()
        .child(glyph.el(26., s.look.ink))
}

pub(super) fn title(s: &State, name: &str) -> El {
    text(name, Type::PageTitle, s.look.ink)
        .role("heading")
        .label(name)
}

pub(super) fn view(s: &State, column: &mut crate::stage::Column) -> El {
    let width = column.width;
    let start = &s.imports.start;
    let chosen = start.guide.from.is_some();
    let page = crate::ui::scroll("import-page").pb(24.);
    // Up next can leave a wide window less space than a narrow one.
    // Keep at least the width the steps have beside the smallest file card.
    let columns = match s.class() {
        Class::Narrow => None,
        Class::Medium => Some((260., 32.)),
        Class::Wide => Some((320., 48.)),
        Class::ExtraWide => Some((400., 72.)),
    };
    let columns = columns.map(|(side, gap)| {
        let steps = column.fit(620. + side + gap) - side - gap;
        (side, gap, steps)
    });
    let Some((side, gap, steps)) = columns.filter(|&(_, _, steps)| steps >= 352.) else {
        let page = page.w_full();
        let above = (!chosen).then(|| {
            el().w_full()
                .pt(crate::ui::tokens::space::PAGE_GAP)
                .child(place(s, Spot::Line(width), Ends::File))
        });
        let (guide, ends) = guide::view(s, width, above);
        let page = if !chosen {
            page.child(guide)
        } else if start.reads == Reads::Nothing {
            let place = el().w_full().pt(20.).child(place(s, Spot::Stacked, ends));
            page.child(guide).child(place)
        } else {
            let place = el()
                .w_full()
                .pt(12.)
                .pb(12.)
                .child(place(s, Spot::Stacked, ends));
            page.child(place).child(guide)
        };
        return col().w_full().grow(1.).min_h(0.).child(page);
    };
    let (guide, ends) = guide::view(s, steps, None);
    // The services reach a little over the text on both sides.
    let page = page
        .w(steps + 2. * REACH)
        .max_w(steps + 2. * REACH)
        .ml(-REACH)
        .px(REACH)
        .h_full()
        .child(guide);
    let place = el()
        .w(side)
        .shrink_by(0.)
        .pt(90.)
        .child(place(s, Spot::Beside, ends));
    row()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .items_start()
        .gap(gap - REACH)
        .child(page)
        .child(place)
}

/// How far a row that can be pressed reaches over the text.
const REACH: f32 = 12.;

enum Spot {
    Line(f32),
    Stacked,
    Beside,
}

/// The place for the file, and what became of it.
fn place(s: &State, spot: Spot, ends: Ends) -> El {
    let look = &s.look;
    let start = &s.imports.start;
    let narrow = !matches!(spot, Spot::Beside);
    let chosen = start.guide.from.is_some();
    // Where no file is needed, it says what happens instead.
    let calm = start.reads == Reads::Nothing && ends != Ends::File;
    let (glyph, name, about, act) = match &start.reads {
        Reads::Nothing => match ends {
            Ends::File => {
                let name = if chosen {
                    s.tr("Drop the file here")
                } else {
                    s.tr("Drop a file here")
                };
                let about = s.tr("CSV, TXT, JSON or M3U, up to 10 MB");
                (Glyph::Into, name, about, Some(s.tr("Choose file…")))
            }
            Ends::Comes => (
                Glyph::Library,
                s.tr("No file needed"),
                s.tr(
                    "Apple emails you when it's done. Your playlists are then in your Library here.",
                ),
                Some(s.tr("Open Library")),
            ),
            Ends::Link => (
                Glyph::Link,
                s.tr("No file needed"),
                s.tr("The link opens the playlist here, with every song it has."),
                None,
            ),
        },
        Reads::Has(_, said) => (
            Glyph::File,
            start.file.clone(),
            said.clone().unwrap_or_else(|| s.tr("Reading…")),
            None,
        ),
        Reads::Wrong(name, about) => (
            Glyph::Info,
            name.clone(),
            about.clone(),
            Some(s.tr("Choose another file…")),
        ),
    };
    let wrong = matches!(start.reads, Reads::Wrong(..));
    let sign = sign(s, glyph, if narrow { 44. } else { 56. });
    let title = text(&name, Type::SettingGroup, look.ink)
        .wrap_anywhere()
        .max_lines(3);
    let about = text(&about, Type::SecondLine, look.ink2);
    // Each is a button of its own, so that none turns its colour under the next one's name.
    let act_key = match (calm, chosen) {
        (true, _) => "import-library",
        (_, true) => "import-bring",
        _ => "import-choose",
    };
    let act = act.map(|name| {
        let pill = button::pill(look, Say::new(act_key, &name), !chosen, None)
            .on_mount(move |s: &mut State, tx| s.scene.remount_focus(act_key, tx))
            .h(36.)
            .radius(18.)
            .px(16.);
        if calm {
            pill.on_press(|s: &mut State, _: &mut Tx| s.navigate(Page::Library))
        } else {
            pill.on_press(|s: &mut State, tx: &mut Tx| files::pick(s, tx))
        }
    });
    let role = if wrong { "alert" } else { "status" };
    let key = format!("import-place-{name}-{calm}");
    let still = s.wheel.reduced.get();
    let base = if let Spot::Line(width) = spot {
        // Leave room for the instruction between the icon and a translated button.
        let (beside, below) = if wrong || width < 352. {
            (None, act)
        } else {
            (act, None)
        };
        let words = col()
            .key(key)
            .role(role)
            .w_full()
            .child(title)
            .child(about.pt(2.));
        let words = col()
            .grow(1.)
            .min_w(0.)
            .child(motion::answers(words, still))
            .children(below.map(|act| el().pt(12.).child(act)));
        row()
            .w_full()
            .gap(14.)
            .px(16.)
            .py(16.)
            .center_y()
            .child(sign)
            .child(words)
            .children(beside)
    } else {
        let words = col()
            .key(key)
            .role(role)
            .items_center()
            .child(sign)
            .child(title.pt(14.).align(rune::Align::Center))
            .child(about.pt(4.).max_w(240.).align(rune::Align::Center));
        col()
            .w_full()
            .min_h(if narrow { 156. } else { 296. })
            .center()
            .px(20.)
            .py(if narrow { 20. } else { 24. })
            .child(motion::answers(words, still))
            .children(act.map(|act| {
                motion::answers(
                    col().key(format!("{act_key}-place")).pt(18.).child(act),
                    still,
                )
            }))
    };
    let base = base.radius(radius::SURFACE);
    if calm {
        return base.fill(look.raised);
    }
    let edge = look.edge.unwrap_or(look.field_edge);
    let base = base.border(1.5, edge);
    if start.reads == Reads::Nothing {
        base.border_dash(6., 5.)
    } else {
        base
    }
}
