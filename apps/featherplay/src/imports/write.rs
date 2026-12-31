//! Makes the playlist of an import, asks how before that, and says what came of it. How far
//! it got is saved before each request. Only a person can resume an interrupted write.
use featherplay_controller::playlist_write::{
    self as write, Account, Halt, Listed, MOST, New, Unmade, fitting_name,
};
use featherplay_core::model::{PlaylistId, TrackId};
use featherplay_ytm::PlaylistPrivacy;
use rune::{col, row};
use tokio::sync::oneshot;

use super::*;
use crate::menus;
use crate::playlists::copy::Service;
use crate::ui::parts::choice::{Turn, drawn};
use crate::ui::parts::{Glyph, Say, say, target, words as text};
use crate::ui::tokens::{Type, radius};

/// What is done with a playlist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Does {
    /// Whatever isn't in it yet goes in. If there is none, it's made first.
    Adds,
    /// It's only read which songs came.
    Looks {
        /// By a person, who is told what came of it.
        asked: bool,
    },
}

/// The one that is being written.
pub(super) struct Writes {
    /// Dropped when this operation is cut off, even if the same account signs back in.
    _live: Arc<()>,
    pub job: u64,
    list: usize,
    number: u64,
    pub done: usize,
    pub of: usize,
    /// All songs are sent, and it is counted what came.
    pub checks: bool,
    /// How the other playlists of the file make themselves, once it's known whose they are.
    follows: Option<(Vec<usize>, PlaylistPrivacy, bool)>,
    does: Does,
    /// It made itself, and in what way.
    itself: Option<(PlaylistPrivacy, bool)>,
    /// The playlist is new, and nothing was sent for it yet.
    unsent: bool,
}

impl Writes {
    #[cfg(feature = "probe")]
    pub(super) fn shown(job: u64, done: usize, of: usize, checks: bool) -> Self {
        Self {
            _live: Arc::new(()),
            job,
            list: 0,
            number: 0,
            done,
            of,
            checks,
            follows: None,
            does: Does::Adds,
            itself: None,
            unsent: false,
        }
    }

    pub(super) fn is(&self, job: u64, list: usize) -> bool {
        (self.job, self.list) == (job, list)
    }
}

/// What the form asks for one playlist of an import.
#[derive(Clone, Default)]
pub(crate) struct Making {
    job: u64,
    list: usize,
    ready: usize,
    check: usize,
    missing: usize,
    waits: usize,
    /// The other playlists of the file that aren't made yet.
    others: Vec<usize>,
    best: bool,
    same: bool,
}

#[derive(Clone, Copy)]
enum Ask {
    Best,
    Same,
}

const BEST: f32 = 74.;
const SAME: f32 = 56.;
const NOTE: f32 = 46.;

/// Another one has to wait.
pub(crate) fn writes(s: &State) -> bool {
    let writes = s.imports.writes.as_ref();
    writes.is_some_and(|w| w.does != Does::Looks { asked: false })
}

/// The same for what a person does: a look that nobody asked for gives way to it.
pub(super) fn busy(s: &mut State) -> bool {
    if !writes(s)
        && let Some(look) = s.imports.writes.take()
    {
        s.imports.looked.remove(&(look.job, look.list));
        changed(s);
    }
    writes(s)
}

impl Making {
    pub(crate) fn place(&self) -> (u64, usize) {
        (self.job, self.list)
    }

    /// The songs it begins with.
    pub(crate) fn starts(&self) -> usize {
        self.wanted().min(MOST)
    }

    fn wanted(&self) -> usize {
        self.ready + if self.best { self.check } else { 0 }
    }

    pub(crate) fn high(&self) -> f32 {
        let part = |there: bool, high| if there { high } else { 0. };
        part(self.check > 0, BEST)
            + part(!self.others.is_empty(), SAME)
            + part(self.missing + self.waits > 0, NOTE)
            + part(self.wanted() > MOST, NOTE)
    }

    pub(crate) fn covers(&self, s: &State) -> Vec<String> {
        let wish = s
            .imports
            .job(self.job)
            .and_then(|job| job.lists.get(self.list));
        wish.map_or_else(Vec::new, page::covers)
    }

    pub(crate) fn view(&self, s: &State, wide: f32) -> El {
        let look = &s.look;
        let ask = |ask: Ask, name: String, about: String, high: f32, on: bool| {
            let key = match ask {
                Ask::Best => "import-best",
                Ask::Same => "import-same",
            };
            let line = target(look, Say::new(key, &name), true)
                .role("switch")
                .checked(on)
                .description(&about)
                .w_full()
                .h(high)
                .gap(16.)
                .items_start()
                .radius(radius::FIELD)
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .child(say(&name, Type::Button, look.ink).help_when_truncated(&name))
                        .child(
                            text(&about, Type::SecondLine, look.ink2)
                                .max_lines(2)
                                .help_when_truncated(&about)
                                .pt(2.),
                        ),
                )
                .child(drawn(look, Turn::of(s, key, on), true));
            Turn::feels(line, key).on_press(move |s: &mut State| {
                if let Some(making) = crate::playlists::making(s) {
                    match ask {
                        Ask::Best => making.best = !making.best,
                        Ask::Same => making.same = !making.same,
                    }
                }
            })
        };
        let best = (self.check > 0).then(|| {
            let name = trn!(
                "Add the {} unchecked one too" | "Add the {} unchecked ones too" % self.check,
                count(self.check as u64)
            );
            let about = s.tr("Takes the first answer for each. Otherwise they stay in the import.");
            ask(Ask::Best, name, about, BEST, self.best)
        });
        let same = (!self.others.is_empty()).then(|| {
            let name = trn!(
                "Do the same for the other one"
                    | "Do the same for the other {n}" % self.others.len()
            );
            let about = s.tr("Each one is created when its songs are found.");
            ask(Ask::Same, name, about, SAME, self.same)
        });
        let note = |line: String| {
            row()
                .h(NOTE)
                .gap(10.)
                .items_start()
                .child(Glyph::Info.el(18., look.ink2))
                .child(
                    text(&line, Type::SecondLine, look.ink)
                        .role("status")
                        .grow(1.)
                        .flex_basis(0.)
                        .min_w(0.)
                        .max_lines(2)
                        .help_when_truncated(&line),
                )
        };
        let more = self.wanted().saturating_sub(MOST);
        let most = (more > 0).then(|| {
            note(trn!(
                "A playlist holds {} songs. The first ones go in, and {} stays in the import."
                    | "A playlist holds {} songs. The first ones go in, and {} stay in the import."
                        % more,
                count(MOST as u64),
                count(more as u64)
            ))
        });
        let away = self.missing + self.waits;
        let away = (away > 0).then(|| {
            let line = if self.waits > 0 {
                trn!(
                    "{} isn't searched or found yet. It stays in the import."
                        | "{} aren't searched or found yet. They stay in the import." % away,
                    count(away as u64)
                )
            } else {
                trn!(
                    "{} wasn't found. It stays in the import."
                        | "{} weren't found. They stay in the import." % away,
                    count(away as u64)
                )
            };
            note(line)
        });
        let base = col().w(wide).children(best).children(same);
        base.children(most).children(away)
    }
}

fn unassigned(wish: &Wish) -> bool {
    !wish.deleted && wish.writing.is_none() && wish.follows.is_none()
}

fn linked(s: &State, target: &PlaylistId, owner: Option<&str>) -> Option<(usize, usize)> {
    use featherplay_ytm::convert::bare_playlist_id;
    let matches = |id: &PlaylistId| bare_playlist_id(&id.0) == bare_playlist_id(&target.0);
    s.imports.jobs.iter().enumerate().find_map(|(at, job)| {
        if matches!((job.owner.as_deref(), owner), (Some(a), Some(b)) if a != b) {
            return None;
        }
        let list = job
            .lists
            .iter()
            .position(|wish| wish.playlist().is_some_and(matches))?;
        Some((at, list))
    })
}

/// A sidebar rename can come before the first visit to Library.
pub(crate) fn rename_owner(
    s: &State,
    target: &PlaylistId,
) -> impl Future<Output = Option<String>> + use<> {
    let owner = s.imports.whose.clone();
    let service = (owner.is_none() && linked(s, target, None).is_some())
        .then(|| Service::new(s, &s.source()));
    async move {
        match service {
            Some(service) => service.whose().await.ok(),
            None => owner,
        }
    }
}

pub(crate) fn renamed(s: &mut State, target: &PlaylistId, name: &str, owner: &str) {
    let Some((job, list)) = linked(s, target, Some(owner)) else {
        return;
    };
    let job = &mut s.imports.jobs[job];
    name.clone_into(&mut job.lists[list].name);
    let id = job.id;
    save_edit(s, id, Unkept::List(list));
    changed(s);
}

/// A successful deletion ends this link, including any read still in flight.
pub(crate) fn deleted(s: &mut State, target: &PlaylistId) {
    let Some((job, list)) = linked(s, target, s.imports.whose.as_deref()) else {
        return;
    };
    let id = s.imports.jobs[job].id;
    s.imports.writes.take_if(|w| w.is(id, list));
    s.imports.looked.remove(&(id, list));
    unlink(&mut s.imports.jobs[job].lists[list]);
    save_edit(s, id, Unkept::List(list));
    changed(s);
}

// A missing playlist can only be replaced by an explicit request for this list.
fn unlink(wish: &mut Wish) {
    wish.unmade();
    wish.deleted = true;
}

/// Asks for a name, over the page.
pub(super) fn ask(s: &mut State, tx: &mut Tx) {
    if busy(s) {
        s.tell(s.tr("Wait until the last playlist is made"));
        return;
    }
    let Some((job, list)) = s.imports.shown() else {
        return;
    };
    let wish = &job.lists[list];
    let counts = wish.counts();
    let others: Vec<_> = job
        .lists
        .iter()
        .enumerate()
        .filter_map(|(at, other)| (at != list && unassigned(other)).then_some(at))
        .collect();
    let making = Making {
        job: job.id,
        list,
        ready: counts.ready,
        check: counts.check,
        missing: counts.missing + counts.failed,
        waits: counts.waits,
        // Without them there would be nothing in it.
        best: counts.ready == 0,
        same: !others.is_empty(),
        others,
    };
    let name = fitting_name(&wish.name);
    s.imports.page.undo = Default::default();
    crate::playlists::make_import(s, making, &name, tx);
}

/// The form is answered.
pub(crate) fn begin(s: &mut State, of: &Making, name: String, privacy: PlaylistPrivacy) {
    if busy(s) {
        return;
    }
    let Some(job) = s.imports.job_mut(of.job) else {
        return;
    };
    let wish = &mut job.lists[of.list];
    if wish.writing.is_some() {
        return;
    }
    if of.best {
        wish.take_first();
    }
    if wish.counts().ready == 0 {
        return;
    }
    wish.begin(name, privacy);
    changed(s);
    start(s, of.job, of.list, Does::Adds);
    if let Some(writes) = s.imports.writes.as_mut().filter(|_| of.same) {
        writes.follows = Some((of.others.clone(), privacy, of.best));
    }
}

/// After a search or a writing: what waited for it.
pub(super) fn next(s: &mut State) {
    follow(s);
    look(s);
}

/// Reads the next playlist of which nobody knows yet what came. Each one once, until there is
/// a new chance.
pub(super) fn look(s: &mut State) {
    if s.imports.writes.is_some() || !s.signed_in || s.imports.whose.is_none() {
        return;
    }
    let i = &s.imports;
    let mine = i.jobs.iter().filter(|job| job.owner == i.whose);
    let mut lists = mine.flat_map(|job| {
        let lists = job.lists.iter().enumerate();
        lists.map(|(at, wish)| ((job.id, at), wish))
    });
    let next = lists.find(|(place, wish)| wish.unseen() && !i.looked.contains(place));
    if let Some(((id, list), _)) = next {
        s.imports.looked.insert((id, list));
        start(s, id, list, Does::Looks { asked: false });
    }
}

/// The next playlist that was to make itself, once its songs are found. Only in the account
/// that was asked for it, and not while a person is asked about it.
pub(super) fn follow(s: &mut State) {
    if s.imports.writes.is_some() || !s.signed_in {
        return;
    }
    let Some(whose) = s.imports.whose.clone() else {
        return learn(s);
    };
    let asked = crate::playlists::asks_import(s);
    let mine = |job: &&mut Job| job.owner.as_ref() == Some(&whose);
    for job in s.imports.jobs.iter_mut().filter(mine) {
        for (list, wish) in job.lists.iter_mut().enumerate() {
            let open = asked == Some((job.id, list));
            if open || wish.writing.is_some() || wish.counts().waits > 0 {
                continue;
            }
            let Some((privacy, best)) = wish.follows.take() else {
                continue;
            };
            if best {
                wish.take_first();
            }
            if wish.counts().ready > 0 {
                wish.begin(fitting_name(&wish.name), privacy);
                let id = job.id;
                changed(s);
                start(s, id, list, Does::Adds);
                if let Some(writes) = &mut s.imports.writes {
                    writes.itself = Some((privacy, best));
                }
                return;
            }
        }
    }
}

pub(super) fn go_on(s: &mut State) {
    on_shown(s, Does::Adds);
}

pub(super) fn check_now(s: &mut State) {
    on_shown(s, Does::Looks { asked: true });
}

fn on_shown(s: &mut State, does: Does) {
    if busy(s) {
        s.tell(s.tr("Wait until the last playlist is made"));
    } else if let Some((job, list)) = s.imports.shown()
        && job.lists[list].playlist().is_some()
    {
        start(s, job.id, list, does);
    }
}

pub(super) fn remake(s: &mut State, tx: &mut Tx) {
    if !busy(s) && page::change_shown(s, Wish::unmade).is_some() {
        changed(s);
        ask(s, tx);
    }
}

pub(super) fn open_made(s: &mut State) {
    let id = s.imports.wish().and_then(Wish::playlist);
    if let Some(id) = id.cloned() {
        crate::browse::open_place(s, featherplay_controller::place::Place::Playlist(id));
    }
}

/// Another account. What came so far is kept with the one it was made for.
pub(super) fn cut_off(s: &mut State) {
    let Some(writes) = s.imports.writes.take() else {
        return;
    };
    s.worked();
    if let Some(job) = s.imports.job_mut(writes.job).filter(|_| writes.unsent) {
        let wish = &mut job.lists[writes.list];
        wish.unmade();
        wish.follows = writes.itself;
        save(s, writes.job, Unkept::List(writes.list));
    }
}

/// The account, with every step on the disk before it is taken.
struct Kept {
    live: std::sync::Weak<()>,
    service: Service,
    post: crate::state::Post,
    number: u64,
}

impl Kept {
    /// Whose sign-in this is. Unless that account may go on with the import, and that is on
    /// the disk, nothing is written.
    async fn claim(&self) -> Result<Wish, Stop> {
        let whose = self.service.whose().await.map_err(Stop::Failed)?;
        if !self.may() {
            return Err(Stop::Another);
        }
        let (tell, told) = oneshot::channel();
        let number = self.number;
        self.post.send(move |s: &mut State| {
            let Some(writes) = s.imports.writes.as_mut().filter(|w| w.number == number) else {
                return;
            };
            let (id, list, follows) = (writes.job, writes.list, writes.follows.take());
            // Only now: a late answer is about the account of before.
            s.imports.whose = Some(whose.clone());
            let Some(job) = s.imports.job_mut(id) else {
                return;
            };
            if job.owner.as_ref().is_some_and(|owner| *owner != whose) {
                _ = tell.send(Err(Stop::Another));
                return;
            }
            let new = job.owner.replace(whose).is_none() || follows.is_some();
            if let Some((others, privacy, best)) = follows {
                for at in others {
                    let other = &mut job.lists[at];
                    if unassigned(other) {
                        other.follows = Some((privacy, best));
                    }
                }
            }
            let wish = job.lists[list].clone();
            if new {
                save_then(s, id, Unkept::All, move |ok| {
                    _ = tell.send(if ok {
                        Ok(wish)
                    } else {
                        Err(Stop::Write(Halt::Unkept))
                    });
                });
            } else {
                _ = tell.send(Ok(wish));
            }
        });
        // Nobody answers once another account is there.
        told.await.unwrap_or(Err(Stop::Another))
    }
}

impl Account for Kept {
    fn may(&self) -> bool {
        self.live.upgrade().is_some() && self.service.may()
    }
    async fn create(&self, new: &New) -> Result<PlaylistId, ApiError> {
        self.service.create(new).await
    }
    async fn append(&self, list: &PlaylistId, songs: &[TrackId]) -> Result<usize, ApiError> {
        self.service.append(list, songs).await
    }
    async fn songs(&self, list: &PlaylistId) -> Result<Listed, ApiError> {
        self.service.songs(list).await
    }
    async fn keep(&self, progress: &Wish) -> bool {
        let (tell, kept) = oneshot::channel();
        let (number, progress) = (self.number, progress.clone());
        self.post.send(move |s: &mut State| {
            let Some(writes) = s.imports.writes.as_mut().filter(|w| w.number == number) else {
                return;
            };
            let (id, list) = (writes.job, writes.list);
            writes.unsent = false;
            let Some(job) = s.imports.job_mut(id) else {
                return;
            };
            if update(&mut job.lists[list], progress) {
                save_then(s, id, Unkept::List(list), move |ok| _ = tell.send(ok));
            }
        });
        kept.await.unwrap_or(false)
    }
    async fn pause(&self, time: Duration) {
        self.service.pause(time).await;
    }
}

/// A search can still return titles while the page is busy. Keep its answers,
/// and refuse a checkpoint if the selection for this part has changed.
fn update(wish: &mut Wish, progress: Wish) -> bool {
    if wish.songs.iter().zip(&progress.songs).any(|(item, next)| {
        next.delivery == Delivery::Pending
            && item.track().map(|t| &t.id) != next.track().map(|t| &t.id)
    }) {
        return false;
    }
    wish.writing = progress.writing;
    for (item, next) in wish.songs.iter_mut().zip(progress.songs) {
        item.delivery = next.delivery;
    }
    true
}

enum Stop {
    Failed(ApiError),
    Another,
    Write(Halt),
}

fn start(s: &mut State, id: u64, list: usize, does: Does) {
    let source = s.source();
    let Some(wish) = s.imports.job(id).and_then(|job| job.lists.get(list)) else {
        return;
    };
    let makes = wish.playlist().is_none() && does == Does::Adds;
    let done = wish.sent();
    let of = wish.counts().ready.min(MOST);
    let quiet = does == Does::Looks { asked: false };
    if quiet && !source.signed_in() {
        return;
    }
    if !quiet && !menus::account(s, &source, "Sign in to add songs to your playlists") {
        if makes && let Some(job) = s.imports.job_mut(id) {
            job.lists[list].unmade();
        }
        return;
    }
    let number = s.imports.next_number();
    let live = Arc::new(());
    let operation = Arc::downgrade(&live);
    s.imports.writes = Some(Writes {
        _live: live,
        job: id,
        list,
        number,
        done,
        of,
        checks: does != Does::Adds,
        follows: None,
        does,
        itself: None,
        unsent: makes,
    });
    // Its rows are closed now.
    if s.imports
        .shown()
        .is_some_and(|(job, at)| (job.id, at) == (id, list))
    {
        listen::ends(s);
        s.imports.page.undo = Default::default();
        s.imports.page.close_all();
    }
    changed(s);
    let account = Kept {
        live: operation,
        service: Service::new(s, &source),
        post: s.post(),
        number,
    };
    let post = s.post();
    let work = move |_| async move {
        let say = |done: usize, checks: bool| {
            post.send(move |s: &mut State| {
                let writes = s.imports.writes.as_mut().filter(|w| w.number == number);
                if let Some(writes) = writes {
                    (writes.done, writes.checks) = (done, checks);
                    changed(s);
                }
            });
        };
        let mut wish = match account.claim().await {
            Ok(wish) => wish,
            Err(stop) => return Ok((None, Err(stop), false)),
        };
        let mut known = makes;
        let result = async {
            if does == Does::Adds {
                write::write(&account, &mut wish, |n| {
                    // Progress starts after the create or the read on resume.
                    known = true;
                    say(n, false);
                })
                .await?;
                say(wish.sent(), true);
            }
            write::check(&account, &mut wish).await
        }
        .await;
        known |= matches!(result, Ok(_) | Err(Halt::Visibility(_)));
        Ok((Some(wish), result.map_err(Stop::Write), known))
    };
    menus::request(s, source, work, move |s, end| {
        if let Ok((progress, end, known)) = end {
            ended(s, number, makes, progress, end, known);
        }
    });
}

fn ended(
    s: &mut State,
    number: u64,
    makes: bool,
    progress: Option<Wish>,
    end: Result<usize, Stop>,
    known: bool,
) {
    let Some(writes) = s.imports.writes.take_if(|w| w.number == number) else {
        return;
    };
    let (id, list, does) = (writes.job, writes.list, writes.does);
    let quiet = does == Does::Looks { asked: false };
    let Some(job) = s.imports.job_mut(id) else {
        return;
    };
    let wish = &mut job.lists[list];
    // Earlier confirmations survive removal elsewhere. Only a new confirmation
    // proves membership for the picker on this read.
    let mut confirmed = Vec::new();
    if let Some(progress) = progress {
        for (old, now) in wish.songs.iter().zip(&progress.songs) {
            if !old.added()
                && now.added()
                && let Some(track) = now.track()
            {
                confirmed.push(track.id.clone());
            }
        }
        update(wish, progress);
    }
    let name = wish.name.clone();
    let songs: Vec<_> = wish.songs.iter().filter_map(Item::track).cloned().collect();
    let about = |s: &State, line: String| Message::of(name.as_str(), line).songs(s, &songs);
    let open = move |s: &mut State| show(s, id, list);
    let unknown = matches!(end, Err(Stop::Write(Halt::Unmade(Unmade::Unsure))));
    if wish.playlist().is_none() && !unknown {
        wish.unmade();
    }
    let unseen = wish.unseen();
    let target = wish.playlist().cloned();
    let whole = wish.lacks() == Some(0);
    // A background check or a count after writing cannot unlink an import.
    let gone = !quiet && !known && matches!(end, Err(Stop::Write(Halt::Read(ApiError::NotFound))));
    if gone && let Some(target) = &target {
        unlink(wish);
        crate::playlists::forget_creation(s, target);
    }
    // A create can succeed even when a later append or the count fails.
    let playlist = target.as_ref().and_then(|target| {
        if gone || !known {
            return None;
        }
        crate::playlists::confirmed(
            s,
            target,
            &name,
            makes,
            end.as_ref().ok().copied(),
            confirmed,
        )
    });
    match end {
        Err(_) if quiet => {}
        Err(Stop::Another) => s.tell(s.tr("This import belongs to another account")),
        Err(Stop::Failed(e) | Stop::Write(Halt::Unmade(Unmade::Failed(e)))) => {
            let what = if target.is_none() {
                tr!("Couldn't create the playlist.")
            } else {
                tr!("Couldn't add the songs.")
            };
            s.tell(menus::failed(s, &name, what, &e));
        }
        Err(Stop::Write(halt)) => {
            let line = match &halt {
                Halt::Read(ApiError::ConsentRequired) | Halt::Failed(ApiError::ConsentRequired) => {
                    s.tr(crate::home::CONSENT)
                }
                _ if gone => s.tr("This playlist isn't in your library any more"),
                Halt::Unmade(_) => s.tr("The music service didn't answer. Look in your library."),
                Halt::Unanswered => crate::playlists::copy::unanswered(s),
                Halt::Visibility(p) => crate::playlists::copy::visibility(s, *p),
                Halt::Unkept => s.tr("Couldn't save the import. Writing stopped."),
                Halt::Read(_) if known => s.tr("The song count isn't available yet."),
                Halt::Read(_) => s.tr("Couldn't check the playlist."),
                Halt::Failed(_) => s.tr("Couldn't add the songs."),
            };
            let message = about(s, line).failed();
            let message = match &halt {
                Halt::Read(ApiError::ConsentRequired) | Halt::Failed(ApiError::ConsentRequired) => {
                    menus::consent(s, message)
                }
                Halt::Failed(e) | Halt::Read(e) if menus::signed_out(e) => {
                    menus::sign_in(s, message)
                }
                _ => message.act(s.tr("Open import"), open),
            };
            s.tell(message);
        }
        Ok(has) => {
            let Some(playlist) = playlist else {
                return;
            };
            let line = crate::playlists::copy::counted(has, songs.len().min(MOST));
            let message = about(s, line);
            if !quiet || !whole {
                let message = if whole {
                    crate::playlists::copy::success(s, &playlist.id, message, makes)
                } else {
                    message.failed().act(s.tr("Open import"), open)
                };
                crate::playlists::announce(s, playlist, message, false);
            }
        }
    }
    if unseen {
        s.imports.looked.insert((id, list));
    }
    save(s, id, Unkept::List(list));
    changed(s);
    next(s);
}

fn show(s: &mut State, id: u64, list: usize) {
    s.imports.at.insert(id, list);
    open_job(s, id, false);
}
