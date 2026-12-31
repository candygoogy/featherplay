//! A playlist copied into a new one of the person's own. While the form asks for the name,
//! the order and who can see it, the list is read to its end: what can't be copied is said
//! before. A short read needs a second look. One copy is made at a time.
use std::ops::ControlFlow;

use featherplay_controller::playlist_import::{Item, Wish};
use featherplay_controller::playlist_tools::{PlaylistSort, SortDirection, visible_order};
use featherplay_controller::playlist_write::{self as write, Halt, New, Unmade};
use featherplay_ytm::{ApiError, PlaylistPart};
use rune::Tx;

use super::*;
use crate::stats::count;
use crate::ui::parts::Glyph;

mod service;
#[cfg(feature = "probe")]
pub(crate) use service::Book;
pub(crate) use service::Service;
#[cfg(all(test, feature = "probe"))]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Order {
    #[default]
    Same,
    Reversed,
    Title,
    Artist,
}

/// Each with its name and what it means.
pub(super) const ORDERS: [(Order, &str, &str); 4] = [
    (
        Order::Same,
        /* tr */ "Same",
        /* tr */ "The same order as the original.",
    ),
    (
        Order::Reversed,
        /* tr */ "Reversed",
        /* tr */ "The last song first.",
    ),
    (
        Order::Title,
        /* tr */ "Title",
        /* tr */ "By title, A to Z.",
    ),
    (
        Order::Artist,
        /* tr */ "Artist",
        /* tr */ "By artist, A to Z.",
    ),
];

impl Order {
    fn of(self, songs: &[Track]) -> Vec<TrackId> {
        let (sort, dir) = match self {
            Self::Same => return songs.iter().map(|t| t.id.clone()).collect(),
            Self::Reversed => (PlaylistSort::Custom, SortDirection::Descending),
            Self::Title => (PlaylistSort::Title, SortDirection::Ascending),
            Self::Artist => (PlaylistSort::Artist, SortDirection::Ascending),
        };
        visible_order(songs, &[], "", sort, dir)
            .into_iter()
            .map(|i| songs[i].id.clone())
            .collect()
    }
}

/// What the form asks about.
pub(super) struct Copy {
    list: PlaylistSummary,
    pub order: Order,
    songs: Songs,
    /// Rows seen and promised on the last short read.
    previous: Option<(usize, u32)>,
    /// The reading ends once this is gone.
    reads: Arc<()>,
}

enum Songs {
    /// So many have come.
    Come(usize),
    Whole(Box<Playlist>),
    Failed(ApiError),
}

/// Whether the form can go, and what a press on its main button does then.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ready {
    Waits,
    Yes,
    Again,
}

impl Copy {
    pub(super) fn help(&self, s: &State) -> Option<El> {
        let Songs::Failed(error) = &self.songs else {
            return None;
        };
        crate::home::Trouble::of(error).action(s, "copy-sign-in", false)
    }

    fn mismatch(&self) -> Option<(usize, u32)> {
        let Songs::Whole(p) = &self.songs else {
            return None;
        };
        let all = p.summary.count?;
        let read = p.tracks.len() + p.gone;
        (!p.cut() && read != all as usize).then_some((read, all))
    }

    pub(super) fn ready(&self) -> Ready {
        match &self.songs {
            Songs::Whole(p)
                if p.missing_shelf || self.mismatch().is_some_and(|m| Some(m) != self.previous) =>
            {
                Ready::Again
            }
            Songs::Whole(p) if !p.tracks.is_empty() => Ready::Yes,
            Songs::Failed(_) => Ready::Again,
            _ => Ready::Waits,
        }
    }

    /// The cover, and which list with how many songs.
    pub(super) fn head(&self) -> (Option<String>, String) {
        let read = match &self.songs {
            Songs::Whole(p) => Some(p),
            _ => None,
        };
        let first = || crate::art::track_url(read?.tracks.first()?).map(|url| url.into_owned());
        let art = self.list.thumbnail.clone().or_else(first);
        let number = match read {
            Some(p) if !p.cut() && self.mismatch().is_none() => Some(p.tracks.len() + p.gone),
            Some(p) => p.summary.count.map(|n| n as usize),
            None => self.list.count.map(|n| n as usize),
        };
        let title = &self.list.title;
        let line = number.map_or_else(
            || title.clone(),
            |n| trn!("{}, {} song" | "{}, {} songs" % n, title, count(n as u64)),
        );
        (art, line)
    }

    /// What is to be known before the copy. It always has its line.
    pub(super) fn note(&self) -> (Glyph, String) {
        let failed = || {
            (
                Glyph::Info,
                tr!("Couldn't read all of the playlist.").into(),
            )
        };
        match &self.songs {
            Songs::Come(0) => (Glyph::Note, tr!("Reading the songs…").into()),
            Songs::Come(n) => (Glyph::Note, tr!("Reading the songs… {}", count(*n as u64))),
            Songs::Failed(_) => failed(),
            Songs::Whole(_) if self.ready() == Ready::Again => failed(),
            Songs::Whole(p) if p.tracks.is_empty() => {
                (Glyph::Info, tr!("There are no songs to copy.").into())
            }
            Songs::Whole(p) if let Some((_, all)) = self.mismatch() => {
                let read = count(p.tracks.len() as u64);
                let all = count(u64::from(all));
                let line = trn!(
                    "You can copy {} song. The playlist lists {}."
                        | "You can copy {} songs. The playlist lists {}." % p.tracks.len(),
                    read,
                    all
                );
                (Glyph::Info, line)
            }
            Songs::Whole(p) if p.cut() => {
                let read = count((p.tracks.len() + p.gone) as u64);
                let line = match p.summary.count {
                    Some(all) => tr!(
                        "Only the first {} of {} songs can be copied.",
                        read,
                        count(u64::from(all))
                    ),
                    None => tr!("Only the first {} songs can be copied.", read),
                };
                (Glyph::Info, line)
            }
            Songs::Whole(p) if p.gone > 0 => {
                let line = trn!(
                    "{n} song no longer plays. It is left out."
                        | "{n} songs no longer play. They are left out." % p.gone
                );
                (Glyph::Note, line)
            }
            Songs::Whole(_) => (Glyph::Check, tr!("All songs can be copied.").into()),
        }
    }
}

/// Whether a playlist can be copied. The episodes of a podcast are not songs.
pub(crate) fn offered(id: &PlaylistId) -> bool {
    !podcast_playlist(&id.0)
}

/// Asks how, over the page. The form comes out of the pressed entry of a menu, whose shade
/// may still be there, and goes back into the menu's own button.
pub(crate) fn ask(
    s: &mut State,
    tx: &mut Tx,
    source: Arc<Source>,
    list: PlaylistSummary,
    (back, shaded): (Option<String>, bool),
) {
    if s.playlists.copying.is_some() {
        s.tell(s.tr("Wait until the last copy is done"));
        return;
    }
    if !writable(s, &source) {
        return;
    }
    let id = bare_playlist_id(&list.id.0);
    let mine =
        list.owned || made(s, id) || s.home.sidebar_playlist(id).is_some_and(|(_, owned)| owned);
    let name = write::fitting_name(&list.title);
    let name = if mine {
        // The end of a long name makes room for the word.
        let kept: String = name.chars().take(write::NAME - 20).collect();
        write::fitting_name(&tr!("{} copy", kept.trim_end()))
    } else {
        name
    };
    s.playlists.sheet.grow_from_menu(back, shaded, tx);
    let copy = Copy {
        list,
        order: Order::Same,
        songs: Songs::Come(0),
        previous: None,
        reads: Arc::default(),
    };
    show(s, source, Mode::Copy(Box::new(copy)), &name);
    read(s);
}

/// The one that is asked about.
pub(super) fn asked(s: &State) -> Option<&Copy> {
    match &s.playlists.dialog.as_ref()?.mode {
        Mode::Copy(copy) => Some(copy),
        _ => None,
    }
}

fn asked_mut(s: &mut State) -> Option<&mut Copy> {
    match &mut s.playlists.dialog.as_mut()?.mode {
        Mode::Copy(copy) => Some(copy),
        _ => None,
    }
}

pub(super) fn put_in_order(s: &mut State, order: Order) {
    if let Some(copy) = asked_mut(s) {
        copy.order = order;
    }
}

/// Reads the list for the open form.
pub(super) fn read(s: &mut State) {
    let Some(source) = s.playlists.dialog.as_ref().map(|d| d.source.clone()) else {
        return;
    };
    let Some(copy) = asked_mut(s) else { return };
    copy.previous = copy.mismatch();
    copy.songs = Songs::Come(0);
    copy.reads = Arc::default();
    let (id, reads) = (copy.list.id.clone(), Arc::downgrade(&copy.reads));
    let post = s.post();
    // An answer to a form that is closed, or to an earlier try, is for nobody.
    let to = move |s: &mut State, reads: &Weak<()>, songs| {
        let copy = asked_mut(s).filter(|copy| Arc::as_ptr(&copy.reads) == reads.as_ptr());
        if let Some(copy) = copy {
            copy.songs = songs;
        }
    };
    let part = reads.clone();
    let work = move |src: Arc<Source>| async move {
        let (mut whole, rest) = src.playlist_first(&id).await?;
        let Some(rest) = rest else { return Ok(whole) };
        let come = |n| {
            let part = part.clone();
            post.send(move |s: &mut State| to(s, &part, Songs::Come(n)));
        };
        come(whole.tracks.len());
        let each = |next| {
            if let PlaylistPart::More {
                tracks,
                entries,
                added,
                gone,
                ..
            } = next
            {
                whole.tracks.extend(tracks);
                whole.entries.extend(entries);
                whole.added.extend(added);
                whole.gone += gone;
            }
            come(whole.tracks.len());
            if part.strong_count() > 0 {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        };
        whole.pages = src.playlist_rest(rest, each).await?;
        Ok(whole)
    };
    menus::request(s, source, work, move |s, result| {
        let songs = match result {
            Ok(mut p) => {
                // What is being taken out of it here is not copied.
                let catalog = &s.transport.catalog;
                let before = p.tracks.len();
                catalog.drop_removed(&p.summary.id, &mut p.tracks, &mut p.entries, &mut p.added);
                let out = (before - p.tracks.len()) as u32;
                p.summary.count = p.summary.count.map(|n| n.saturating_sub(out));
                Songs::Whole(Box::new(p))
            }
            Err(e) => {
                log::warn!("a playlist wasn't read for a copy: {e}");
                Songs::Failed(e)
            }
        };
        to(s, &reads, songs);
    });
}

/// One copy, also for another try.
#[derive(Clone)]
struct Job {
    source: Arc<Source>,
    art: Option<String>,
    new: New,
    picks: bool,
}

/// The form is answered.
pub(super) fn begin(
    s: &mut State,
    source: Arc<Source>,
    copy: Copy,
    name: String,
    privacy: PlaylistPrivacy,
) {
    let art = copy.head().0;
    let Songs::Whole(list) = copy.songs else {
        return;
    };
    let new = New {
        name,
        privacy,
        songs: copy.order.of(&list.tracks),
    };
    let job = Job {
        source,
        art,
        new,
        picks: false,
    };
    start(s, Arc::new(job), None);
}

pub(super) fn picked(s: &mut State, source: Arc<Source>, art: Option<String>, new: New) {
    let job = Job {
        source,
        art,
        new,
        picks: true,
    };
    start(s, Arc::new(job), None);
}

fn message(s: &State, job: &Job, event: String) -> Message {
    Message::of(job.new.name.as_str(), event).covers(s, [job.art.as_deref()])
}

/// A new copy or import can be deleted through the usual confirmation.
/// Look up its current name and ownership only when the button is pressed.
pub(crate) fn success(s: &State, id: &PlaylistId, message: Message, created: bool) -> Message {
    let message = message.done();
    if !created {
        return message;
    }
    let source = s.source();
    let key = bare_playlist_id(&id.0).to_owned();
    let delete = move |s: &mut State| {
        if menus::current(s, &source) && !crate::account::pending(s) {
            sidebar_edit(s, &key, true);
        }
    };
    message.act(s.tr("Delete…"), delete).plain()
}

/// Count playlist rows even when the service couldn't name some of them.
pub(crate) fn counted(has: usize, wanted: usize) -> String {
    let n = count(has as u64);
    if has < wanted {
        tr!("In your library, {} of {} songs", n, count(wanted as u64))
    } else {
        trn!(
            "In your library, {} song" | "In your library, {} songs" % has,
            n
        )
    }
}

/// `done` songs are in. None is the look at what came, for which the last twentieth of the
/// line is kept: with a song that isn't available it takes a while.
fn say(s: &mut State, job: &Job, done: Option<usize>) {
    let of = job.new.songs.len();
    let event = match done {
        Some(n) if job.picks => tr!("Adding songs, {} of {}", count(n as u64), count(of as u64)),
        Some(n) => tr!("Copying… {} of {}", count(n as u64), count(of as u64)),
        None => tr!("Checking the playlist…").into(),
    };
    let message = message(s, job, event).part(19 * done.unwrap_or(of), 20 * of);
    s.tell(message);
}

/// Used by copies and imports. The next press accepts this visibility.
pub(crate) fn visibility(s: &State, privacy: PlaylistPrivacy) -> String {
    match privacy {
        PlaylistPrivacy::Public => {
            s.tr("This playlist is now public. Anyone can see the songs you add.")
        }
        PlaylistPrivacy::Unlisted => {
            s.tr("This playlist is now unlisted. Anyone with the link can see the songs you add.")
        }
        PlaylistPrivacy::Private => {
            s.tr("This playlist is now private. Only you can see the songs you add.")
        }
    }
}

pub(crate) fn unanswered(s: &State) -> String {
    s.tr("No reply for the last songs. They may already be in the playlist.")
}

fn start(s: &mut State, job: Arc<Job>, resume: Option<Wish>) {
    if resume
        .as_ref()
        .and_then(Wish::playlist)
        .is_some_and(|id| s.browse.saves.gone(&id.0))
    {
        return;
    }
    if s.playlists.copying.is_some() {
        s.tell(s.tr("Wait until the last copy is done"));
        return;
    }
    s.playlists.revision = s.playlists.revision.wrapping_add(1);
    let number = s.playlists.revision;
    if !writable(s, &job.source) {
        return;
    }
    s.playlists.copying = Some(number);
    let makes = resume.is_none();
    let mut wish = resume.unwrap_or_else(|| Wish::copy(&job.new));
    say(s, &job, Some(wish.sent()));
    let (post, of) = (s.post(), job.clone());
    let service = Service::new(s, &job.source);
    let work = move |_| async move {
        let each = |done| {
            let of = of.clone();
            post.send(move |s: &mut State| {
                if s.playlists.copying == Some(number) {
                    say(s, &of, done);
                }
            });
        };
        let end = match write::write(&service, &mut wish, |n| each(Some(n))).await {
            Ok(()) => {
                each(None);
                write::check(&service, &mut wish).await
            }
            Err(halt) => Err(halt),
        };
        Ok((wish, end))
    };
    menus::request(s, job.source.clone(), work, move |s, end| {
        if s.playlists.copying == Some(number)
            && let Ok((wish, end)) = end
        {
            s.playlists.copying = None;
            s.worked();
            ended(s, job, wish, makes, end);
        }
    });
}

fn ended(s: &mut State, mut job: Arc<Job>, wish: Wish, makes: bool, end: Result<usize, Halt>) {
    let Some(id) = wish.playlist().cloned() else {
        let again = move |job: Arc<Job>| move |s: &mut State| start(s, job.clone(), None);
        if let Err(Halt::Unmade(Unmade::Failed(e))) = end {
            let message = menus::failed(s, &job.new.name, tr!("Couldn't create the playlist."), &e);
            menus::failure_again(s, message, &e, again(job));
        } else {
            let line = if job.picks {
                s.tr("The music service didn't answer. Look in your library.")
            } else {
                s.tr("The music service didn't answer. Look in your library before you copy it again.")
            };
            let message = message(s, &job, line).failed();
            s.tell(
                message
                    .act(s.tr("Make a new one"), again(job))
                    .open(s.tr("Library"), browse::library),
            );
        }
        return;
    };
    if s.browse.saves.gone(&id.0) {
        return;
    }
    if !wish.unseen() && matches!(end, Err(Halt::Read(ApiError::NotFound))) {
        forget_creation(s, &id);
        let line = s.tr("This playlist isn't in your library any more");
        let message = message(s, &job, line).failed();
        s.tell(message.act(s.tr("Make a new one"), move |s: &mut State| {
            start(s, job.clone(), None)
        }));
        return;
    }
    let ids = wish
        .songs
        .iter()
        .filter(|i| i.added())
        .filter_map(Item::track)
        .map(|t| t.id.clone());
    let Some(item) = confirmed(
        s,
        &id,
        &job.new.name,
        makes,
        end.as_ref().ok().copied(),
        ids,
    ) else {
        return;
    };
    if item.title != job.new.name {
        Arc::make_mut(&mut job).new.name.clone_from(&item.title);
    }
    let done = |line| success(s, &id, message(s, &job, line), makes && !job.picks);
    let notice = match end {
        Ok(has) => {
            let mut event = counted(has, job.new.songs.len());
            if wish.counts().uncertain > 0 {
                event = tr!("{}. Check which songs are missing.", event);
            }
            done(event)
        }
        // All writes finished. Opening this playlist can verify it without
        // offering to add songs again.
        Err(Halt::Read(e)) if wish.unseen() => {
            if menus::signed_out(&e) || e == ApiError::ConsentRequired {
                menus::failed(s, &job.new.name, tr!("Couldn't check the playlist."), &e)
                    .covers(s, [job.art.as_deref()])
            } else {
                done(s.tr("The song count isn't available yet."))
            }
        }
        Err(halt) => {
            let consent = matches!(
                &halt,
                Halt::Failed(ApiError::ConsentRequired) | Halt::Read(ApiError::ConsentRequired)
            );
            let line = match &halt {
                _ if consent => s.tr(crate::home::CONSENT),
                Halt::Unanswered => unanswered(s),
                Halt::Visibility(p) => visibility(s, *p),
                Halt::Read(_) => s.tr("Couldn't check the playlist."),
                _ => s.tr("Couldn't add the songs."),
            };
            let message = message(s, &job, line).failed();
            let told = if matches!(&halt, Halt::Failed(e) | Halt::Read(e) if menus::signed_out(e)) {
                menus::sign_in(s, message)
            } else {
                message.act(s.tr("Add the rest"), move |s: &mut State| {
                    start(s, job.clone(), Some(wish.clone()));
                })
            };
            s.tell(if consent {
                told.open(s.tr("Open in browser"), crate::account::consent)
            } else {
                told
            });
            return;
        }
    };
    announce(s, item, notice, false);
}

/// For pictures: the form as it is after this much of the list came.
#[cfg(feature = "probe")]
pub(super) fn preview(s: &mut State, source: Arc<Source>, list: PlaylistSummary, what: &str) {
    let Source::Fixtures(fixtures) = &*source else {
        return;
    };
    let Ok(mut whole) = fixtures.playlist(&list.id) else {
        return;
    };
    let mut copy = Copy {
        order: Order::Same,
        songs: Songs::Come(0),
        previous: None,
        reads: Arc::default(),
        list,
    };
    match what {
        "gone" => {
            whole.gone = 3;
            whole.summary.count = Some(whole.tracks.len() as u32 + 3);
        }
        "long" => {
            let songs = whole.tracks.clone();
            whole.tracks = songs.into_iter().cycle().take(5000).collect();
            (whole.pages, whole.summary.count) = (50, Some(7240));
        }
        "none" => {
            whole.tracks.clear();
            whole.summary.count = Some(0);
        }
        _ => {}
    }
    copy.songs = match what {
        "reads" => Songs::Come(1200),
        "failed" => Songs::Failed(ApiError::Network(String::new())),
        _ => Songs::Whole(Box::new(whole)),
    };
    let name = copy.list.title.clone();
    show(s, source, Mode::Copy(Box::new(copy)), &name);
}
