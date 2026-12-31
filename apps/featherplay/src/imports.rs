//! Playlists out of a file of another service. The file is read here, its songs are looked
//! for one after another, a person answers the doubtful ones, and then the playlist is made.
//! An import outlives its page and the app: `playlist_import::Job`, one file for each.
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use featherplay_controller::controller::{Action, Aside, UiEvent};
use featherplay_controller::playlist_import::{
    Delivery, Item, Job, Missing, Save, Status, Step, Wish, search,
};
use featherplay_controller::task;
use featherplay_core::{tr, trn};
use featherplay_ytm::ApiError;
use rune::{Cx, El, Tx};
use tokio::task::AbortHandle;

use crate::messages::Message;
use crate::stats::count;
use crate::{Page, State};

mod files;
mod guide;
mod library;
mod listen;
mod page;
#[cfg(feature = "probe")]
mod preview;
mod questions;
mod row;
mod start;
#[cfg(all(test, feature = "probe"))]
mod tests;
mod words;
mod write;

#[cfg(feature = "probe")]
pub(crate) use files::take;
pub(crate) use files::{drop_layer, drops};
pub(crate) use guide::from_link;
pub(crate) use library::{high, line, plus, plus_menu, plus_open};
pub(crate) use listen::{Heard, bar, ends as listened};
pub(crate) use page::mosaic;
#[cfg(feature = "probe")]
pub(crate) use preview::preview;
pub(crate) use write::{Making, begin as made, deleted, rename_owner, renamed, writes};

/// Of a search that goes on. What a person did is kept at once.
const SAVES: Duration = Duration::from_secs(20);
/// How long an answer shows as chosen, and can still be changed, before its card closes.
const BEAT: f64 = 0.14;

/// What the Import page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shows {
    #[default]
    Start,
    /// Which of the playlists in the file.
    Which,
    /// Which side of a line is the title.
    Sides,
    /// Which column is the artist.
    Artist,
    Job(u64),
}

/// How the shown playlist of an import stands.
#[derive(Clone, Debug, PartialEq)]
enum Stand {
    Runs,
    /// The service asked for a pause, until this time of day.
    Rests(String),
    /// There is no connection. It goes on by itself.
    Away,
    /// The service had no answer for several songs in a row.
    Offline,
    Stopped,
    Done,
    /// So many of so many songs are in.
    Writes(usize, usize),
    /// All of them are, and it is counted.
    Checks(usize),
    Half(usize, usize),
    /// All of them are sent, and nobody has read yet which ones came.
    Unseen,
    /// Nobody knows whether it was made.
    Lost,
    Written,
    /// It belongs to another account than the one that is signed in.
    Other,
}

#[derive(Default)]
pub(crate) struct Imports {
    /// The newest first.
    jobs: Vec<Job>,
    /// Which playlist of each import was looked at last.
    at: std::collections::HashMap<u64, usize>,
    shows: Shows,
    run: Option<Run>,
    /// The search of this one ended without the service.
    offline: Option<u64>,
    writes: Option<write::Writes>,
    /// Whose sign-in this is, once an import needed to know it.
    whose: Option<String>,
    /// The number of that question while it's open.
    asks: Option<u64>,
    start: start::Start,
    page: page::Look,
    over: files::Over,
    menu: Option<Menu>,
    listens: listen::Listens,
    /// Of the runs, the readings and the writings, so that a late answer is for nobody.
    number: u64,
    /// Since when what the search found isn't on the disk, and its places.
    unsaved: Option<(Instant, Vec<usize>)>,
    /// Those that are written whole the next time: something of them wasn't kept, or what is
    /// beside them grew too long.
    whole: Arc<Mutex<HashMap<u64, Whole>>>,
    /// The ordered writer holds each edit until it records success or failure.
    /// Only the latest one per import can still be waiting after all the others.
    edits: HashMap<u64, std::sync::Weak<()>>,
    /// The playlists that were read in vain since the last chance.
    looked: HashSet<(u64, usize)>,
    loaded: bool,
    /// How often all of them were cleared: what was asked for before brings none back.
    pub(crate) clears: u64,
    /// Where the pictures and tests keep them. Nowhere without it.
    #[cfg(feature = "probe")]
    pub(crate) folder: Option<std::path::PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    /// Beside the plus in the library.
    Plus,
    /// Beside "More" on the page.
    More,
}

/// The one search that is under way.
struct Run {
    job: u64,
    list: usize,
    number: u64,
    rests: Option<String>,
    away: bool,
    task: AbortHandle,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Imports {
    fn job(&self, id: u64) -> Option<&Job> {
        self.jobs.iter().find(|job| job.id == id)
    }

    fn job_mut(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|job| job.id == id)
    }

    /// The import on the page, and which of its playlists.
    fn shown(&self) -> Option<(&Job, usize)> {
        let Shows::Job(id) = self.shows else {
            return None;
        };
        let job = self.job(id)?;
        let at = self.at.get(&id).copied().unwrap_or(0);
        Some((job, at.min(job.lists.len() - 1)))
    }

    fn wish(&self) -> Option<&Wish> {
        self.shown().map(|(job, at)| &job.lists[at])
    }

    fn wish_mut(&mut self) -> Option<&mut Wish> {
        let (id, at) = self.shown().map(|(job, at)| (job.id, at))?;
        Some(&mut self.job_mut(id)?.lists[at])
    }

    fn next_number(&mut self) -> u64 {
        self.number += 1;
        self.number
    }
}

/// It was begun or written in another account.
fn foreign(s: &State, job: &Job) -> bool {
    let whose = (&job.owner, &s.imports.whose);
    matches!(whose, (Some(owner), Some(now)) if owner != now)
}

/// Asks once whose sign-in this is, when a page shows imports or a playlist wasn't read yet.
/// Whatever waited for that goes on.
fn learn(s: &mut State) {
    let shows = matches!(s.library(), Page::Import | Page::Library) && !s.imports.jobs.is_empty();
    if s.imports.whose.is_some() {
        if shows {
            goes_on(s);
        }
        return;
    }
    let mut lists = s.imports.jobs.iter().flat_map(|job| &job.lists);
    let asks = shows || lists.any(Wish::unseen);
    if !asks || !s.signed_in || s.imports.asks.is_some() {
        return;
    }
    let number = s.imports.next_number();
    s.imports.asks = Some(number);
    let service = crate::playlists::copy::Service::new(s, &s.source());
    let post = s.post();
    task::boxed_on(&s.transport.runtime, async move {
        let whose = service.whose().await;
        post.send(move |s: &mut State| {
            if s.imports.asks.take_if(|ask| *ask == number).is_none() {
                return;
            }
            match whose {
                Ok(whose) => known(s, whose),
                Err(e) => log::warn!("nobody knows whose the imports are: {e}"),
            }
        });
    });
}

/// A new chance for what couldn't be read, and for what makes itself.
fn goes_on(s: &mut State) {
    s.imports.looked.clear();
    if s.library() == Page::Import {
        write::follow(s);
    }
    write::look(s);
}

/// An import that nobody owned yet is this account's from now on.
fn known(s: &mut State, whose: String) {
    let new = s.imports.jobs.iter_mut().filter(|job| job.owner.is_none());
    let new = new.map(|job| {
        job.owner = Some(whose.clone());
        job.id
    });
    let new: Vec<_> = new.collect();
    s.imports.whose = Some(whose);
    for id in new {
        save(s, id, Unkept::All);
    }
    let run = s
        .imports
        .run
        .as_ref()
        .and_then(|run| s.imports.job(run.job));
    if run.is_some_and(|job| foreign(s, job)) {
        stop(s);
    }
    changed(s);
    goes_on(s);
}

fn stand(s: &State, job: &Job, at: usize) -> Stand {
    let i = &s.imports;
    let wish = &job.lists[at];
    if let Some(w) = i.writes.as_ref().filter(|w| w.is(job.id, at)) {
        return if w.checks {
            Stand::Checks(w.of)
        } else {
            Stand::Writes(w.done, w.of)
        };
    }
    if foreign(s, job) {
        return Stand::Other;
    }
    let counts = wish.counts();
    if let Some(writing) = &wish.writing {
        let of = counts
            .ready
            .min(featherplay_controller::playlist_write::MOST);
        if writing.id.is_none() {
            return Stand::Lost;
        }
        if wish.unseen() {
            return Stand::Unseen;
        }
        if wish.lacks() != Some(0) {
            return Stand::Half(wish.sent(), of);
        }
        if counts.waits == 0 {
            return Stand::Written;
        }
    }
    if counts.waits == 0 {
        return Stand::Done;
    }
    match i.run.as_ref().filter(|run| run.job == job.id) {
        Some(Run {
            rests: Some(until), ..
        }) => Stand::Rests(until.clone()),
        Some(run) if run.away => Stand::Away,
        Some(_) => Stand::Runs,
        None if i.offline == Some(job.id) => Stand::Offline,
        None => Stand::Stopped,
    }
}

pub(crate) fn view(
    s: &State,
    cx: &mut Cx<State>,
    column: &mut crate::stage::Column,
    gutter: f32,
) -> El {
    match s.imports.shows {
        Shows::Start => start::view(s, column),
        Shows::Which | Shows::Sides | Shows::Artist => questions::view(s, column),
        Shows::Job(_) => page::view(s, cx, column, gutter),
    }
}

/// Whether the page begins with its name, and not with the cover of a playlist.
pub(crate) fn titled(s: &State) -> bool {
    s.imports.shown().is_none()
}

/// Opens the page where a file is asked for.
pub(crate) fn open(s: &mut State) {
    s.imports.menu = None;
    s.imports.start = start::Start::default();
    go(s, Shows::Start);
}

fn go(s: &mut State, to: Shows) {
    listen::ends(s);
    s.imports.shows = to;
    s.imports.page = page::Look::default();
    page::settle(s);
    s.navigate(Page::Import);
    learn(s);
}

/// The import that the library names, on its page. It goes on searching if it was only left.
fn open_job(s: &mut State, id: u64, goes_on: bool) {
    if s.imports.job(id).is_none() {
        return;
    }
    go(s, Shows::Job(id));
    if goes_on {
        run(s, id);
    }
}

/// Reads what the last time left. Nothing starts by itself.
pub(crate) fn load(s: &mut State) {
    if std::mem::replace(&mut s.imports.loaded, true) {
        return;
    }
    let Some(folder) = folder(s) else { return };
    let (post, clears) = (s.post(), s.imports.clears);
    task::write_in_order(move || {
        let (jobs, bad) = Job::load_all(&folder);
        if jobs.is_empty() && bad == Missing::default() {
            return;
        }
        post.send(move |s: &mut State| {
            if s.imports.clears != clears {
                return;
            }
            s.imports.jobs.extend(jobs);
            learn(s);
            if bad.aside > 0 {
                s.notice(trn!(
                    "{n} import couldn't be read. Its file was put aside."
                        | "{n} imports couldn't be read. Their files were put aside." % bad.aside
                ));
            }
            if bad.later > 0 {
                s.notice(trn!(
                    "{n} import couldn't be read. Restart featherplay to try again."
                        | "{n} imports couldn't be read. Restart featherplay to try again."
                            % bad.later
                ));
            }
        });
    });
}

#[cfg(not(feature = "probe"))]
fn folder(_: &State) -> Option<std::path::PathBuf> {
    // The tests keep their hands off what is really there.
    (!cfg!(test)).then(|| featherplay_store::Paths::resolve().config)
}

#[cfg(feature = "probe")]
fn folder(s: &State) -> Option<std::path::PathBuf> {
    s.imports.folder.clone()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Whole {
    Long,
    Failed,
    Warned,
}

/// What of an import isn't on the disk yet.
enum Unkept {
    All,
    List(usize),
    /// The songs at these places of a playlist.
    Songs(usize, Vec<usize>),
}

/// Keeps it as it is now, after everything that was kept before.
fn save(s: &mut State, id: u64, what: Unkept) {
    save_then(s, id, what, |_| ());
}

fn save_edit(s: &mut State, id: u64, what: Unkept) {
    let post = s.post();
    let again = s.imports.whole.clone();
    let edit = Arc::new(());
    s.imports.edits.insert(id, Arc::downgrade(&edit));
    save_then(s, id, what, move |ok| {
        if !ok && lock(&again).insert(id, Whole::Warned) != Some(Whole::Warned) {
            post.send(move |s: &mut State| {
                if s.imports.job(id).is_some() && lock(&again).get(&id) == Some(&Whole::Warned) {
                    s.notice(
                        s.tr("Couldn't save your changes to this import. featherplay tries again."),
                    );
                }
            });
        }
        drop(edit);
    });
}

/// `then` is called on the disk's thread with whether it is kept, or doesn't have to be.
fn save_then(s: &mut State, id: u64, what: Unkept, then: impl FnOnce(bool) + Send + 'static) {
    let folder = folder(s);
    let again = s.imports.whole.clone();
    let (Some(folder), Some(job)) = (folder, s.imports.job_mut(id)) else {
        return then(true);
    };
    let what = match what {
        _ if lock(&again).contains_key(&id) => job.whole(),
        Unkept::All => job.whole(),
        Unkept::List(list) => job.list(list),
        Unkept::Songs(list, places) => job.songs(list, &places),
    };
    task::write_in_order(move || {
        // A part may already be queued for a base that failed to land.
        if matches!(what, Save::Parts { .. })
            && matches!(lock(&again).get(&id), Some(Whole::Failed | Whole::Warned))
        {
            return then(false);
        }
        let kept = what.write(&folder);
        if let Err(e) = &kept {
            log::warn!("an import wasn't kept: {:?}", e.kind());
        }
        match kept {
            Ok(false) if matches!(what, Save::Whole(_)) => {
                lock(&again).remove(&id);
            }
            Ok(true) => {
                lock(&again).entry(id).or_insert(Whole::Long);
            }
            Err(_) => {
                let mut marks = lock(&again);
                if marks.get(&id) != Some(&Whole::Warned) {
                    marks.insert(id, Whole::Failed);
                }
            }
            _ => {}
        }
        then(kept.is_ok());
    });
}

fn lock(ids: &Mutex<HashMap<u64, Whole>>) -> std::sync::MutexGuard<'_, HashMap<u64, Whole>> {
    ids.lock().unwrap_or_else(PoisonError::into_inner)
}

/// At quit there may be no more frames for the writer to report an error.
pub(crate) fn finish(s: &mut State) {
    // Check the queue first. An edit that finishes in between has already
    // marked any failure. A whole save goes behind every outstanding edit.
    let pending = s
        .imports
        .edits
        .drain()
        .filter_map(|(id, edit)| (edit.strong_count() > 0).then_some(id))
        .collect();
    flush(s, pending);
}

fn leave(s: &mut State) {
    flush(s, HashSet::new());
}

fn flush(s: &mut State, mut marked: HashSet<u64>) {
    marked.extend(lock(&s.imports.whole).keys().copied());
    for &id in &marked {
        save(s, id, Unkept::All);
    }
    if let Some((id, list)) = s.imports.run.as_ref().map(|run| (run.job, run.list))
        && let Some((_, places)) = s.imports.unsaved.take()
        && !marked.contains(&id)
    {
        save(s, id, Unkept::Songs(list, places));
    }
}

/// Most of it comes without a press, and has to move all the same.
fn changed(s: &mut State) {
    s.imports.page.version += 1;
    page::settle(s);
}

/// An import begins with the search of its first playlist.
fn begin(s: &mut State) {
    let start = std::mem::take(&mut s.imports.start);
    let Some(import) = start.import else { return };
    let chosen = |at: usize| start.chosen.get(at) == Some(&true);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = now.map_or(0, |time| time.as_millis() as u64);
    let last = s.imports.jobs.iter().map(|job| job.id + 1).max();
    let id = now.max(last.unwrap_or(0));
    let mut job = Job::new(id, &start.file, import, chosen);
    job.owner.clone_from(&s.imports.whose);
    s.imports.jobs.insert(0, job);
    save_edit(s, id, Unkept::All);
    go(s, Shows::Job(id));
    run(s, id);
}

/// Searches on, playlist after playlist. Another import that searched stops.
fn run(s: &mut State, id: u64) {
    stop(s);
    s.imports.offline = None;
    let Some(job) = s.imports.job(id).filter(|job| !foreign(s, job)) else {
        return;
    };
    let waiting = job.lists.iter().enumerate();
    let next = waiting
        .map(|(at, list)| (at, list.waiting()))
        .find(|(_, songs)| !songs.is_empty());
    let Some((list, songs)) = next else { return };
    let number = s.imports.next_number();
    let catalogue = s.transport.catalog.visitor();
    let (post, each) = (s.post(), s.post());
    let work = async move {
        let each = move |step| each.send(move |s: &mut State| came(s, number, step));
        let end = search(&catalogue, songs, each).await;
        post.send(move |s: &mut State| ended(s, number, end));
    };
    let task = task::boxed_on(&s.transport.runtime, work).abort_handle();
    s.imports.run = Some(Run {
        job: id,
        list,
        number,
        rests: None,
        away: false,
        task,
    });
    changed(s);
}

fn stop(s: &mut State) {
    leave(s);
    if s.imports.run.take().is_some() {
        changed(s);
    }
}

fn came(s: &mut State, number: u64, step: Step) {
    let Some(run) = s.imports.run.as_mut().filter(|run| run.number == number) else {
        return;
    };
    let (id, list) = (run.job, run.list);
    match step {
        Step::Found(at, _) | Step::Failed(at) => {
            let Some(job) = s.imports.job_mut(id) else {
                return;
            };
            match &step {
                Step::Found(_, found) => job.lists[list].found(at, found),
                _ => job.lists[list].failed(at),
            }
            if s.imports
                .shown()
                .is_some_and(|(job, on)| (job.id, on) == (id, list))
            {
                s.imports.page.came = Some(at);
            }
            let new = || (Instant::now(), Vec::new());
            let (since, places) = s.imports.unsaved.get_or_insert_with(new);
            places.push(at);
            if since.elapsed() >= SAVES {
                leave(s);
            }
        }
        Step::Rests(time) => {
            let now = featherplay_controller::diagnostics::clock::Stamp::now();
            let now = u64::from(now.hour) * 60 + u64::from(now.minute);
            let until = (now + time.as_secs().div_ceil(60)) % (24 * 60);
            let clock = featherplay_platform::system::clock_format();
            run.rests = Some(clock.time(until));
            leave(s);
        }
        Step::Offline => {
            run.away = true;
            leave(s);
        }
        Step::GoesOn => {
            run.rests = None;
            if std::mem::take(&mut run.away) {
                goes_on(s);
            }
        }
    }
    changed(s);
}

fn ended(s: &mut State, number: u64, end: Result<(), ApiError>) {
    let was = s.imports.run.as_ref().filter(|run| run.number == number);
    let Some((id, list)) = was.map(|run| (run.job, run.list)) else {
        return;
    };
    leave(s);
    s.imports.run = None;
    if let Err(e) = end {
        log::warn!("the search for an import ended: {e}");
        s.imports.offline = Some(id);
        changed(s);
        return;
    }
    let shown = s.library() == Page::Import && s.imports.shows == Shows::Job(id);
    let Some(wish) = s.imports.job(id).map(|job| &job.lists[list]) else {
        return;
    };
    let follows = wish.follows;
    if !wish.exact() && follows.is_none() && !(shown && s.imports.at.get(&id) == Some(&list)) {
        let counts = wish.counts();
        let found = words::part(counts.ready, counts.all);
        let covers: Vec<_> = wish.songs.iter().filter_map(Item::track).cloned().collect();
        let message = Message::of(wish.name.as_str(), tr!("{} songs found", found));
        let message = message.done().songs(s, &covers);
        if !shown {
            let open = move |s: &mut State| {
                s.imports.at.insert(id, list);
                open_job(s, id, false);
            };
            s.tell(message.act(s.tr("Open"), open));
        }
    }
    write::next(s);
    run(s, id);
    changed(s);
}

/// The import goes, and can come back from the card.
fn remove(s: &mut State, id: u64) {
    s.imports.menu = None;
    if s.imports.writes.as_ref().is_some_and(|w| w.job == id) && write::busy(s) {
        s.tell(s.tr("Wait until the playlist is made"));
        return;
    }
    if s.imports.run.as_ref().is_some_and(|run| run.job == id) {
        stop(s);
    }
    let Some(at) = s.imports.jobs.iter().position(|job| job.id == id) else {
        return;
    };
    forget(s, at, true);
    if s.library() == Page::Import {
        s.navigate(Page::Library);
        s.imports.shows = Shows::Start;
    }
}

/// The row is out of reach while the writer finishes. Only a successful removal offers Undo.
fn forget(s: &mut State, at: usize, manual: bool) {
    let job = s.imports.jobs.remove(at);
    let clears = s.imports.clears;
    let Some(folder) = folder(s) else {
        return removed(s, job, at, manual, true);
    };
    let post = s.post();
    task::write_in_order(move || {
        let result = Job::remove(job.id, &folder);
        post.send(move |s| {
            if s.imports.clears == clears && s.imports.job(job.id).is_none() {
                removed(s, job, at, manual, result.is_ok());
            }
        });
    });
}

fn removed(s: &mut State, job: Job, at: usize, manual: bool, ok: bool) {
    let id = job.id;
    if !ok {
        s.imports.jobs.insert(at.min(s.imports.jobs.len()), job);
        s.notice(tr!(
            "Couldn't remove the import. Close any program using its files and try again."
        ));
        return;
    }
    lock(&s.imports.whole).remove(&id);
    s.imports.edits.remove(&id);
    if !manual {
        return;
    }
    let covers: Vec<_> = job.lists[0]
        .songs
        .iter()
        .filter_map(Item::track)
        .cloned()
        .collect();
    let name = job.lists[0].name.clone();
    let message = Message::of(name, tr!("Removed from imports"))
        .songs(s, &covers)
        .gone();
    let (job, clears) = (Arc::new(job), s.imports.clears);
    s.tell(message.undo(s.tr("Undo"), move |s: &mut State| {
        if s.imports.clears == clears && s.imports.job(id).is_none() {
            let at = at.min(s.imports.jobs.len());
            s.imports.jobs.insert(at, (*job).clone());
            save_edit(s, id, Unkept::All);
            open_job(s, id, false);
        }
    }));
}

/// All of them go, with their files, also the ones that were put aside: a sign-out that
/// clears. What was searched or written ends first.
pub(crate) fn clear(s: &mut State) {
    listen::ends(s);
    write::cut_off(s);
    let was = std::mem::take(&mut *s.imports);
    *s.imports = Imports {
        number: was.number,
        clears: was.clears + 1,
        loaded: true,
        #[cfg(feature = "probe")]
        folder: was.folder,
        ..Imports::default()
    };
    changed(s);
    let Some(folder) = folder(s) else { return };
    let post = s.post();
    task::write_in_order(move || {
        if let Err(e) = Job::remove_all(&folder) {
            log::warn!("the imports couldn't be cleared: {:?}", e.kind());
            post.send(|s: &mut State| {
                s.notice(tr!(
                    "Some imports couldn't be cleared. Another program may be using them."
                ));
            });
        }
    });
}

/// Once all of it is in the library there is nothing to keep.
fn tidy(s: &mut State) {
    let page = (s.library() == Page::Import).then_some(s.imports.shows);
    let done = |job: &Job| job.finished() && page != Some(Shows::Job(job.id));
    for at in (0..s.imports.jobs.len()).rev() {
        let job = &s.imports.jobs[at];
        if !done(job) {
            continue;
        }
        let id = job.id;
        // The names of its songs can still be looked up.
        if s.imports.run.take_if(|run| run.job == id).is_some() {
            s.imports.unsaved = None;
        }
        forget(s, at, false);
    }
}

pub(crate) fn event(s: &mut State, event: &UiEvent) {
    match event {
        UiEvent::Account { .. } | UiEvent::Identity(_) | UiEvent::Unreachable => {
            write::cut_off(s);
            (s.imports.whose, s.imports.asks) = (None, None);
            s.imports.looked.clear();
            changed(s);
            learn(s);
        }
        UiEvent::Aside(aside) => listen::heard(s, aside.as_deref().cloned()),
        _ => {}
    }
}

/// Another page is in front.
pub(crate) fn page_changed(s: &mut State) {
    s.imports.menu = None;
    if s.library() != Page::Import {
        listen::ends(s);
        s.imports.page.undo = Default::default();
        s.imports.page.close_all();
        tidy(s);
    }
    learn(s);
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    guide::poll(s, tx);
    page::poll(s, tx) | listen::poll(s, tx)
}

pub(crate) fn close_menu(s: &mut State) -> bool {
    s.imports.menu.take().is_some()
}

/// For Escape and the figures on an opened song.
pub(crate) fn key(s: &mut State, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    s.library() == Page::Import && !s.page.is_stage() && page::key(s, event, tx)
}
