//! What the library shows of an import: its way in, and those that aren't finished.
use rune::{Tx, col, el, row};

use super::*;
use crate::ui::parts::pop::{Aimed as _, Entry as _};
use crate::ui::parts::{Glyph, Say, say, target};
use crate::ui::tokens::{Type, height, radius};

const LINE: f32 = 64.;
const APART: f32 = 8.;
/// Under the last one, before the tools.
const UNDER: f32 = 10.;

/// Those that a person still has something to do with.
fn open_ones(s: &State) -> impl Iterator<Item = &Job> {
    s.imports.jobs.iter().filter(|job| !job.finished())
}

/// How much of the library's top they take.
pub(crate) fn high(s: &State) -> f32 {
    match open_ones(s).count() as f32 {
        0. => 0.,
        n => n * (LINE + APART) - APART + UNDER,
    }
}

/// On top of the library.
pub(crate) fn line(s: &State) -> Option<El> {
    let lines: Vec<_> = open_ones(s).map(|job| one(s, job)).collect();
    if lines.is_empty() {
        return None;
    }
    let list = col()
        .key("library-imports")
        .w_full()
        .max_w(crate::ui::size::SONG_COLUMN)
        .h(high(s));
    Some(list.gap(APART).children(lines))
}

fn one(s: &State, job: &Job) -> El {
    let look = &s.look;
    let id = job.id;
    let at = s.imports.at.get(&id).copied().unwrap_or(0);
    let at = at.min(job.lists.len() - 1);
    let wish = &job.lists[at];
    let counts = wish.counts();
    let stand = stand(s, job, at);
    let seen = counts.all - counts.waits;
    let line = words::line(&stand, wish);
    let goes_on = matches!(stand, Stand::Stopped | Stand::Offline);
    let act = if goes_on {
        s.tr("Continue")
    } else {
        s.tr("Open")
    };
    let part = match stand {
        Stand::Done | Stand::Written | Stand::Unseen | Stand::Lost | Stand::Other => None,
        Stand::Writes(done, of) | Stand::Half(done, of) => Some((done, of)),
        Stand::Checks(of) => Some((of, of)),
        _ => Some((seen, counts.all)),
    };
    let name = tr!("Import of {}", wish.name);
    let key = format!("library-import-{id}");
    let base = target(look, Say::new(&key, &name), true)
        .description(&line)
        .w_full()
        .h(LINE)
        .px(12.)
        .gap(14.)
        .radius(radius::SURFACE)
        .clip_rounded(radius::SURFACE)
        .fill(look.raised)
        .hover_group()
        .child(page::cover(s, wish, 40., radius::cover(40.)))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .child(say(&wish.name, Type::RowTitle, look.ink))
                .child(say(&line, Type::SecondLine, look.ink2)),
        )
        .child(
            row()
                .h(height::TAB)
                .px(14.)
                .center()
                .radius(radius::control(height::TAB))
                .fill(look.tone)
                .group_fill(look.tone_hover)
                .child(say(&act, Type::Button, look.ink)),
        )
        .children(part.map(|(done, of)| {
            let part = done as f32 / of.max(1) as f32;
            el().absolute(0., LINE - 3.)
                .w_full()
                .h(3.)
                .fill(look.tone)
                .child(el().w_frac(part).h(3.).fill(look.ink))
                .a11y_hidden()
        }));
    let base = match look.edge {
        Some(edge) => base.border(1., edge),
        None => base,
    };
    base.on_aimed_press(
        move |s: &State| s.imports.job(id).map(|_| goes_on),
        move |s, _| open_job(s, id, goes_on),
    )
}

/// The library's plus asks which of the two.
pub(crate) fn plus(s: &mut State, _: &mut Tx) {
    s.imports.menu = match s.imports.menu {
        Some(Menu::Plus) => None,
        _ => Some(Menu::Plus),
    };
}

pub(crate) fn plus_open(s: &State) -> bool {
    s.imports.menu == Some(Menu::Plus)
}

pub(crate) fn plus_menu(s: &State) -> Option<El> {
    if !plus_open(s) {
        return None;
    }
    let (make, import) = (s.tr("New playlist…"), s.tr("Import playlists…"));
    let mut entries = vec![
        page::entry(s, "library-create-new", &make, Glyph::Plus).on_entry(|s, tx| {
            close_menu(s);
            crate::playlists::create_from_menu(s, "library-create", tx);
        }),
        page::entry(s, "library-create-import", &import, Glyph::Into).on_entry(|s, _| open(s)),
    ];
    if crate::folders::ready(s) {
        entries.insert(
            1,
            page::entry(s, "library-new-folder", &s.tr("New folder"), Glyph::Folder).on_entry(
                |s, tx| {
                    close_menu(s);
                    crate::folders::begin(s, tx, crate::folders::Place::Library, None, None);
                },
            ),
        );
    }
    let name = s.tr("Create or import");
    let of = ("library-create", rune::Align::End);
    Some(page::beside(s, of, "library-create-menu", &name, entries))
}
