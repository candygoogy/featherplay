//! How a file comes in: chosen in the system's own window, or let go anywhere over this one.
use std::io::Read as _;
use std::path::{Path, PathBuf};

use featherplay_controller::playlist_import::{Import, MAX_BYTES, Unreadable, read};
use rune::{El, FileDialogOptions, col, el};

use super::start::Reads;
use super::*;
use crate::ui::motion;
use crate::ui::parts::{Glyph, words as text};
use crate::ui::tokens::Type;

const KINDS: [&str; 6] = ["csv", "tsv", "txt", "json", "m3u", "m3u8"];
/// How long the place says what the file has, before the page goes on.
const SAYS: Duration = Duration::from_millis(600);

/// What is carried over the window.
#[derive(Default)]
pub(super) struct Over {
    /// Its name, and whether it can be read.
    held: Option<(String, bool)>,
}

pub(super) fn pick(s: &State, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: s.tr("Choose a playlist file"),
        ..FileDialogOptions::default()
    };
    let options = options
        .filter(s.tr("Playlist files"), &KINDS)
        .add_to_recent(false);
    tx.open_file(options, |s: &mut State, chosen, _| match chosen {
        Ok(Some(path)) => take(s, path),
        Ok(None) => {}
        Err(e) => {
            log::warn!("no window to choose a file: {e}");
            s.notice(s.tr("Couldn't open the file window. Drop the file here instead."));
        }
    });
}

#[cfg(feature = "probe")]
pub(super) fn hold(s: &mut State, ok: bool) {
    let name = if ok { "night-drives.csv" } else { "songs.xlsx" };
    s.imports.over.held = Some((name.into(), ok));
}

/// On what fills the window.
pub(crate) fn drops(root: El) -> El {
    let hover = |ok: bool| {
        move |s: &mut State, on: bool, tx: &mut Tx| {
            tx.animated();
            let path = tx.drag_paths().and_then(<[PathBuf]>::first).cloned();
            let taken = on && s.ready() && !crate::account::pending(s);
            s.imports.over.held = path.filter(|_| taken).map(|path| (name(&path), ok));
        }
    };
    root.accepts_extensions(&KINDS)
        .on_drop_hover(hover(true))
        .on_drop_rejected_hover(hover(false))
        .on_drop_files(|s: &mut State, files: &[PathBuf], tx: &mut Tx| {
            tx.animated();
            s.imports.over.held = None;
            if let Some(file) = files.first()
                && s.ready()
                && !crate::account::pending(s)
            {
                take(s, file.clone());
            }
        })
        .on_drop_rejected(|s: &mut State, _: &[PathBuf], tx: &mut Tx| {
            tx.animated();
            s.imports.over.held = None;
        })
}

/// Over all of the window while something is carried over it.
pub(crate) fn drop_layer(s: &State, (width, height): (f32, f32)) -> Option<El> {
    let (name, ok) = s.imports.over.held.as_ref()?;
    let look = &s.look;
    let (title, line, glyph) = if *ok {
        (s.tr("Drop to import"), name.clone(), Glyph::Into)
    } else {
        (
            s.tr("This kind of file can't be imported"),
            s.tr("CSV, TXT, JSON and M3U files work."),
            Glyph::Info,
        )
    };
    let edge = if *ok { look.ink } else { look.ink3 };
    let place = col()
        .size(width - 24., height - 24.)
        .center()
        .px(24.)
        .radius(16.)
        .border(2., edge)
        .child(start::sign(s, glyph, 56.))
        .child(
            text(&title, Type::PageTitle, look.ink)
                .pt(14.)
                .align(rune::Align::Center),
        )
        .child(
            text(&line, Type::Text, look.ink2)
                .pt(4.)
                .max_w(480.)
                .wrap_anywhere()
                .max_lines(2)
                .align(rune::Align::Center),
        );
    let place = if *ok {
        place.border_dash(7., 6.)
    } else {
        place
    };
    let layer = el()
        .key("import-drop")
        .absolute(0., 0.)
        .size(width, height)
        .padding(12.)
        .fill(look.ground.alpha(0.92))
        .inert()
        .child(place);
    Some(motion::dialog(layer, s.wheel.reduced.get()))
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

enum Wrong {
    Form(Unreadable),
    /// The disk said no.
    Closed(std::io::ErrorKind),
}

fn load(path: &Path, name: &str) -> Result<Import, Wrong> {
    let closed = |e: std::io::Error| {
        log::warn!("a file to import wasn't read: {:?}", e.kind());
        Wrong::Closed(e.kind())
    };
    if path.is_dir() {
        return Err(Wrong::Closed(std::io::ErrorKind::IsADirectory));
    }
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).map_err(closed)?;
    // One more shows that there is more.
    let most = MAX_BYTES as u64 + 1;
    file.take(most).read_to_end(&mut bytes).map_err(closed)?;
    read(&bytes, name).map_err(Wrong::Form)
}

/// Reads it, and goes on with what is in it.
pub(crate) fn take(s: &mut State, path: PathBuf) {
    s.dismiss_overlays();
    if s.library() != Page::Import || s.page.is_stage() || s.imports.shows != Shows::Start {
        open(s);
    }
    let file = name(&path);
    let number = s.imports.next_number();
    s.imports.start.import = None;
    s.imports.start.file.clone_from(&file);
    s.imports.start.reads = Reads::Has(number, None);
    let post = s.post();
    task::boxed_on(&s.transport.runtime, async move {
        let named = file.clone();
        let come = task::blocking(move || load(&path, &named)).await;
        let come = come.unwrap_or(Err(Wrong::Closed(std::io::ErrorKind::Other)));
        let whole = come.is_ok();
        post.send(move |s: &mut State| came(s, number, &file, come));
        if whole {
            tokio::time::sleep(SAYS).await;
            post.send(move |s: &mut State| goes_on(s, number));
        }
    });
}

fn mine(s: &State, number: u64) -> bool {
    matches!(s.imports.start.reads, Reads::Has(of, _) if of == number)
}

fn came(s: &mut State, number: u64, file: &str, come: Result<Import, Wrong>) {
    if !mine(s, number) {
        return;
    }
    let start = &mut s.imports.start;
    match come {
        Ok(import) => {
            let songs: usize = import.lists.iter().map(|list| list.songs.len()).sum();
            let said = match import.lists.len() {
                1 => trn!("{} song" | "{} songs" % songs, count(songs as u64)),
                n => trn!("{} playlist" | "{} playlists" % n, count(n as u64)),
            };
            start.chosen = vec![true; import.lists.len()];
            start.reads = Reads::Has(number, Some(said));
            start.import = Some(import);
        }
        Err(wrong) => {
            let (title, line) = why(&wrong, file);
            start.reads = Reads::Wrong(title, line);
        }
    }
}

fn why(wrong: &Wrong, file: &str) -> (String, String) {
    let cannot = tr!("Couldn't read {}", file);
    match wrong {
        Wrong::Closed(kind) => (
            cannot,
            match kind {
                std::io::ErrorKind::IsADirectory => {
                    tr!("This is a folder. Bring the file that is in it.")
                }
                std::io::ErrorKind::NotFound => tr!("The file isn't there any more."),
                _ => tr!("Another app may have it open. Close it there, then try again."),
            }
            .into(),
        ),
        Wrong::Form(Unreadable::Packed) if file.to_lowercase().ends_with(".zip") => (
            cannot,
            tr!("Unpack the zip first, then bring the file that is in it.").into(),
        ),
        Wrong::Form(Unreadable::Packed) => (
            cannot,
            tr!("Spreadsheets can't be read. Save it as a CSV file, then bring that.").into(),
        ),
        Wrong::Form(Unreadable::NotAList) => {
            (cannot, tr!("CSV, TXT, JSON and M3U files work.").into())
        }
        Wrong::Form(Unreadable::NoSongs) => (
            tr!("No songs in {}", file),
            tr!("The file has no titles and artists. Export the playlist once more.").into(),
        ),
        Wrong::Form(Unreadable::TooLarge) => (
            tr!("{} is too big", file),
            tr!("It's larger than 10 MB. Export fewer playlists at once.").into(),
        ),
        Wrong::Form(Unreadable::TooManySongs) => {
            let most = featherplay_controller::playlist_import::MAX_SONGS as u64;
            (
                tr!("{} is too big", file),
                tr!(
                    "It has more than {} songs. Export fewer playlists at once.",
                    count(most)
                ),
            )
        }
    }
}

fn goes_on(s: &mut State, number: u64) {
    if !mine(s, number) {
        return;
    }
    if s.library() == Page::Import {
        return asks(s, number);
    }
    // Another page was opened meanwhile, and stays.
    let Reads::Has(_, Some(said)) = &s.imports.start.reads else {
        return;
    };
    let message = Message::of(s.imports.start.file.as_str(), said.clone()).done();
    s.tell(message.act(s.tr("Open"), move |s: &mut State| asks(s, number)));
}

/// Goes on with what the file can't say, one question after the other, or searches.
pub(super) fn asks_next(s: &mut State) {
    let Some(import) = &s.imports.start.import else {
        return;
    };
    if import.sides_guessed {
        go(s, Shows::Sides);
    } else if !import.artists.is_empty() {
        go(s, Shows::Artist);
    } else if import.lists.len() > 1 {
        go(s, Shows::Which);
    } else {
        begin(s);
    }
}

fn asks(s: &mut State, number: u64) {
    if mine(s, number) {
        asks_next(s);
    }
}
