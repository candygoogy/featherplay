//! Up next shares the controller's tracks. Previously played is a bounded
//! record of audible starts, independent of selections and restored queues.
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{
    Action, PlayerState, QueueAction, QueueInfo, TogetherPhase, TogetherView, UiEvent,
};
use featherplay_core::model::Track;
use featherplay_core::queue::EntryId;
use featherplay_core::tr;

use crate::State;
use crate::messages::{Message, outdated, undoes};

mod drops;
pub(crate) use drops::{Over, on_button, put, refused};
mod panel;
mod picks;
pub(crate) use picks::{Act, focus_key, let_go};
pub(crate) mod comments;
mod related;
mod room;
mod song;
mod tabs;
mod travel;
mod tuning;
#[cfg(all(test, feature = "probe"))]
pub(crate) use panel::ROW;
pub(crate) use panel::{Room, card, in_list, own, track_count, view};
#[cfg(feature = "probe")]
pub(crate) use related::preview_wait as preview_related;
pub(crate) use related::{home_rows, request_for_home};
pub(crate) fn sync(s: &mut State) {
    related::sync(s);
    comments::sync(s);
}
pub(crate) use song::Song;
pub(crate) use travel::{ends, is_list, parts, scrolled};
#[cfg(all(test, feature = "probe"))]
mod entries;
#[cfg(test)]
mod tests;

const LIMIT: usize = 50;

#[derive(Default)]
pub(crate) struct Queue {
    pub(crate) revision: u64,
    /// How much the list of this revision has.
    counted: RefCell<Option<(u64, Option<String>)>>,
    previous: Previous,
    login: Option<u64>,
    /// The number of the last edit that was asked for.
    pub(crate) asked: u64,
    /// What is said of the edits that were asked for, once they were done.
    telling: Vec<Telling>,
    // A later synchronous edit can be answered before the station changes.
    tuning_notice: Option<Telling>,
    tuning_retry: Option<(u64, usize)>,
    tune_offset: f32,
    /// The last one whose Undo nobody can ask for any more.
    forgot: Option<u64>,
    offer: Option<Offer>,
    dragging: Option<picks::Drag>,
    /// Where a drag from a page is over the list.
    over: Option<drops::Over>,
    /// It is over the button.
    on_button: bool,
    picks: picks::Picks,
    /// Another song came to lie under the pointer, which has not moved since.
    still: bool,
    making: room::Making,
    tab: Tab,
    related: related::Related,
    comments: Box<comments::Discussion>,
    travel: travel::Travel,
    /// The page beside the panel can stay mounted across several views.
    pub(crate) page: crate::ui::motion::Followers<f32>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    UpNext,
    Related,
    Comments,
    Details,
}

// The second tab follows the track. Keep the selection even when the
// current episode has nothing to show, or the song has its lyrics on stage.
fn details(s: &State) -> Option<(&'static str, &'static str)> {
    if crate::browse::listening::episode(s) {
        let waiting = s.queue.tab == Tab::Details && crate::browse::listening::pending(s);
        crate::browse::listening::tab(s)
            .or(waiting.then_some("Notes"))
            .map(|name| ("queue-tab-notes", name))
    } else {
        (s.settings.lyrics && !crate::lyrics::showing(s)).then_some(("queue-tab-lyrics", "Lyrics"))
    }
}

fn tab(s: &State) -> Tab {
    if s.queue.tab == Tab::Details && details(s).is_none() {
        Tab::UpNext
    } else {
        s.queue.tab
    }
}

pub(crate) fn side_lyrics(s: &State) -> bool {
    !s.hidden
        && s.queue_visible()
        && tab(s) == Tab::Details
        && !crate::browse::listening::episode(s)
}

pub(crate) fn side_notes(s: &State) -> bool {
    !s.hidden && s.queue_visible() && tab(s) == Tab::Details && crate::browse::listening::episode(s)
}

/// Whether something is dragged over the list, from there or from a page.
pub(crate) fn dragging(s: &State) -> bool {
    s.queue.dragging.is_some() || s.queue.over.is_some()
}

/// Whether Up next is there, whichever of its tabs it shows.
fn there(s: &State) -> bool {
    s.queue_visible() && !crate::lyrics::immersive(s) && !crate::account::pending(s)
}

/// Whether the coming songs are to be seen.
fn listed(s: &State) -> bool {
    there(s) && !s.hidden && tab(s) == Tab::UpNext
}

pub(crate) fn poll(s: &mut State, tx: &mut rune::Tx) {
    s.press.release(tx);
    s.queue.page.at(&s.scene.page_slide());
    let open = there(s);
    let listed = listed(s);
    picks::poll(s, tx, open, listed);
    if !listed && s.queue.over.take().is_some() {
        room::open(s, None);
    }
    drops::follow(s);
    room::poll(s, tx, listed);
    travel::poll(s, tx, open);
    comments::sync(s);
}

/// What Undo needs is kept for as long as the message that offers it, however that goes.
/// Who joins a room no longer has a queue to undo anything in.
pub(crate) fn poll_undo(s: &mut State) -> bool {
    let left = s.following() && outdated(s, None);
    if let Some(offer) = &s.queue.offer
        && let Some(message) = offer.message
        && (s.following() || s.messages.undo_number() != Some(message))
    {
        dismiss_offer(s);
    }
    let undo = s.player.as_ref().and_then(|p| p.queue.undo);
    if let Some(edit) = undo.filter(|_| undoes(s) != undo && s.queue.forgot != undo)
        && s.send(Action::Queue(QueueAction::ForgetUndo(edit)))
    {
        s.queue.forgot = undo;
    }
    left
}

/// Whether the rows are for the pointer again, or no longer are.
pub(crate) fn poll_pointer(s: &mut State) -> bool {
    let still = s.wheel.still() && s.queue_visible();
    std::mem::replace(&mut s.queue.still, still) != still
}

fn select(s: &mut State, tab: Tab) {
    if tab == Tab::Related && crate::controls::order::is_episode(s.current()) {
        s.browse.episode_related = true;
    }
    s.queue.tab = tab;
    s.queue.dragging = None;
    sync(s);
    crate::lyrics::sync(s);
}

/// Whether the last update only filled in somebody's picture beside a comment.
pub(crate) fn comment_picture_in_place(s: &mut State) -> bool {
    comments::landed_in_place(s)
}

#[cfg(feature = "probe")]
pub(crate) fn preview_lyrics(s: &mut State) {
    s.settings.nowplaying_side_open = true;
    select(s, Tab::Details);
}

pub(crate) fn open_source(s: &mut State) {
    let Some(player) = &s.player else { return };
    if let Some(place) = player.queue.playing_from.page.clone() {
        if crate::menus::current(s, &s.source()) {
            crate::browse::open_place(s, place);
        }
    } else {
        // Radio and Autoplay have no page of their own.
        select(s, Tab::UpNext);
        if !s.queue_visible() {
            s.toggle_queue();
        }
    }
}

#[derive(Default)]
struct Previous {
    last: Option<Track>,
    tracks: VecDeque<Track>,
    expanded: bool,
    revision: u64,
}

impl Previous {
    fn started(&mut self, track: Track) {
        let Some(old) = self.last.replace(track) else {
            return;
        };
        // On repeat, one song would push all the others out.
        if self.last.as_ref().is_some_and(|new| new.id == old.id) {
            return;
        }
        if self.tracks.len() == LIMIT {
            self.tracks.pop_front();
        }
        self.tracks.push_back(old);
        self.revision = self.revision.wrapping_add(1);
    }

    fn refresh(&mut self, current: &Track) {
        // Room artwork and credits can arrive late. A player snapshot can
        // also carry an optimistic rating, which must not survive rejection.
        if let Some(last) = &mut self.last
            && last.id == current.id
        {
            let confirmed = last.like;
            last.clone_from(current);
            last.like = confirmed;
        }
    }

    fn toggle(&mut self, revision: u64) {
        if self.revision == revision && !self.tracks.is_empty() {
            self.expanded = !self.expanded;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn clear(&mut self, revision: u64) {
        if self.revision == revision {
            self.tracks.clear();
            self.expanded = false;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn fold(&mut self) {
        if self.expanded {
            self.toggle(self.revision);
        }
    }

    fn shown(&self, index: usize, revision: u64) -> Option<&Track> {
        if self.expanded && self.revision == revision {
            self.tracks.get(index)
        } else {
            None
        }
    }
}

impl Queue {
    /// The coming songs are others, or in another order.
    fn listed(&mut self, before: &PlayerState, next: &PlayerState) {
        self.dragging = None;
        self.picks
            .follow(before.upcoming.ids(), next.upcoming.ids());
        self.making.changed(before, next);
    }

    pub(crate) fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn forget(&mut self) {
        self.changed();
        self.tuning_notice = None;
        self.tuning_retry = None;
        self.tune_offset = 0.;
        self.dragging = None;
        self.making.release();
        self.previous = Previous {
            revision: self.previous.revision.wrapping_add(1),
            ..Default::default()
        };
    }

    fn account(&mut self, login: Option<u64>) {
        // A reconnect can pick up credentials changed by another process.
        if login.is_none() || self.login != login {
            self.forget();
        }
        self.login = login;
    }

    fn room(&mut self, old: Option<&TogetherView>, new: Option<&TogetherView>) {
        if owner(old) != owner(new) {
            self.forget();
        }
    }

    fn observe(&mut self, event: &UiEvent) {
        match event {
            UiEvent::TrackStarted(track) => self.previous.started((**track).clone()),
            UiEvent::RatingResult(id, Some(status))
            | UiEvent::AlbumRating {
                id,
                result: Ok(status),
                ..
            } => {
                let p = &mut self.previous;
                for track in p.last.iter_mut().chain(&mut p.tracks) {
                    if track.id == *id {
                        track.like = *status;
                    }
                }
            }
            UiEvent::AskIdentity | UiEvent::Identity(_) => self.forget(),
            _ => {}
        }
    }
}

// Pausing locally or reconnecting leaves the host in charge. A host
// keeps their own history, and a guest regains a local queue on loss.
fn owner(room: Option<&TogetherView>) -> Option<&str> {
    room.filter(|v| !v.host && v.phase != TogetherPhase::Lost)
        .map(|v| v.code.as_deref().unwrap_or_default())
}

/// Changes when what failed for Home may be asked for again.
pub(crate) fn related_turn(s: &State) -> u64 {
    s.queue.related.turn()
}

pub(crate) fn event(s: &mut State, event: &UiEvent) {
    if matches!(
        event,
        UiEvent::Account { .. }
            | UiEvent::AskIdentity
            | UiEvent::Identity(_)
            | UiEvent::Unreachable
    ) {
        dismiss_offer(s);
        s.queue.related.reset();
        if !matches!(event, UiEvent::Account { signed_in: true }) {
            s.queue.tuning_retry = None;
        }
        comments::account(s, event);
    }
    match event {
        UiEvent::Together(next) => {
            let room = |v: &TogetherView| (v.code.clone(), v.you.clone(), v.host);
            if s.queue.offer.is_some()
                && s.rooms.view.as_deref().map(room) != next.as_deref().map(room)
            {
                dismiss_offer(s);
            }
            s.queue.room(s.rooms.view.as_deref(), next.as_deref());
        }
        UiEvent::Account { signed_in } => {
            let login = match s.source().as_ref() {
                Source::Live(api) if *signed_in => Some(api.session_number()),
                _ => None,
            };
            if *signed_in && s.queue.login == login {
                tuning::reconnected(s);
            }
            s.queue.account(login);
        }
        UiEvent::Player(next) => {
            let old = s.player.as_deref();
            if old.is_none_or(|p| p.queue.station != next.queue.station) {
                s.queue.tune_offset = 0.;
                s.queue.tuning_notice = None;
                s.queue.tuning_retry = None;
            }
            if old.is_none_or(|p| {
                p.upcoming != next.upcoming
                    || p.current.as_ref().map(|t| &t.id) != next.current.as_ref().map(|t| &t.id)
                    || !p.queue.shows(&next.queue)
            }) {
                s.queue.changed();
                s.wheel.forget_turn();
            }
            if let Some(old) = old
                && old.upcoming.ids() != next.upcoming.ids()
            {
                s.queue.listed(old, next);
                s.wheel.keep_still();
            }
            // The song is another one, or its sound comes through again.
            if old.is_some_and(|p| {
                p.current.as_ref().map(|t| &t.id) != next.current.as_ref().map(|t| &t.id)
                    || p.loading && next.playing && !next.loading
            }) {
                s.queue.related.forgive();
            }
            s.queue.making.answered(next.queue.answered);
            if next.audible
                && let Some(track) = &next.current
                && old.and_then(|p| p.current.as_ref()) != Some(track)
            {
                s.queue.previous.refresh(track);
            }
            say_done(s, &next.queue);
        }
        _ => s.queue.observe(event),
    }
}

/// What a button or a menu does with Up next.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edit {
    Play(EntryId),
    One(EntryId, Act),
    /// The songs the user added in one stretch with this one.
    ClearAdded(EntryId),
    Clear,
}

impl Edit {
    pub(crate) fn apply(self, s: &mut State, source: &Arc<Source>) {
        let edit = match self {
            Self::One(id, act) => {
                picks::act(s, Some(id), act, source);
                return;
            }
            Self::ClearAdded(id) => {
                let Some(player) = s.player.as_ref().filter(|_| !s.following()) else {
                    return;
                };
                let row = player.upcoming.row(id);
                let with = |of: &&std::ops::Range<usize>| row.is_some_and(|i| of.contains(&i));
                if let Some(of) = player.queue.added.iter().find(with).cloned() {
                    let songs = player.upcoming.ids()[of].to_vec();
                    picks::remove(s, songs, source);
                }
                return;
            }
            Self::Play(id) => QueueAction::SkipTo(id),
            Self::Clear => QueueAction::Clear,
        };
        let some = s.player.as_ref().is_some_and(|p| !p.upcoming.is_empty());
        if !s.following() && s.edit_queue(edit, source.clone()) && self == Self::Clear && some {
            let message = Message::line(tr!("Queue cleared")).gone();
            took(s, source, message);
        }
    }
}

/// What is said of an edit once it is through.
struct Telling {
    number: u64,
    /// With the way back, when that was really done.
    done: Option<Message>,
    /// It adds songs, so it is also said when it was refused.
    adds: bool,
    /// For what is not undone: songs that play at once, as nothing else does, and
    /// one song that plays next.
    plain: Option<Message>,
}

/// What the last edit takes away or moves.
fn took(s: &mut State, source: &Arc<Source>, message: Message) {
    let done = telling(s, source, message);
    s.queue.telling.push(done);
}

/// One song the last edit moves to the top. It goes back the way it came.
fn comes_next(s: &mut State, song: &Track) {
    let message =
        crate::messages::of_songs(s, std::slice::from_ref(song), None, tr!("Playing next"));
    s.queue.telling.push(Telling {
        number: s.queue.asked,
        done: None,
        adds: false,
        plain: Some(message),
    });
}

/// Songs that are new there. `plays` says that the first of them does.
pub(crate) fn add(
    s: &mut State,
    edit: QueueAction,
    source: Arc<Source>,
    done: Message,
    plays: Option<Message>,
) -> bool {
    let sent = s.edit_queue(edit, source.clone());
    if sent {
        let done = telling(s, &source, done);
        s.queue.telling.push(Telling {
            adds: true,
            plain: plays,
            ..done
        });
    }
    sent
}

fn telling(s: &State, source: &Arc<Source>, message: Message) -> Telling {
    let undo = s.tr("Undo").to_string();
    let source = source.clone();
    let number = s.queue.asked;
    let message = message.of_edit(number).act(undo, move |s: &mut State| {
        if !s.following() {
            s.edit_queue(QueueAction::Undo(number), source.clone());
        }
    });
    Telling {
        number,
        done: Some(message),
        adds: false,
        plain: None,
    }
}

/// What the player says of the edits: which are through, and which one can be undone. That
/// is told at once, also while the song and the list that came with it have to wait.
pub(crate) fn say_done(s: &mut State, now: &QueueInfo) {
    let (answered, undo) = (now.answered, now.undo);
    if let Some(shown) = &mut s.player {
        (shown.queue.answered, shown.queue.undo) = (answered, undo);
    }
    outdated(s, undo);
    offer_picks(s, now);
    if let Some(of) = s.queue.tuning_notice.take_if(|of| Some(of.number) == undo)
        && let Some(message) = of.done
    {
        s.tell(message);
    }
    let through = |of: &mut Telling| of.number <= answered;
    for of in s.queue.telling.extract_if(.., through).collect::<Vec<_>>() {
        if Some(of.number) == undo
            && let Some(done) = of.done
        {
            s.tell(done);
        } else if Some(of.number) == now.refused {
            if of.adds {
                refused(s);
            }
        } else if let Some(plain) = of.plain {
            s.tell(plain);
        }
    }
}

struct Offer {
    station: u64,
    message: Option<u64>,
}

fn dismiss_offer(s: &mut State) {
    if let Some(offer) = &mut s.queue.offer
        && let Some(message) = offer.message.take()
    {
        let station = offer.station;
        s.withdraw(message);
        s.send(Action::Queue(QueueAction::ForgetPicks(station)));
    }
}

fn added(picks: &[Track]) -> String {
    use featherplay_core::trn;
    let episode = |t: &&Track| crate::controls::order::is_episode(Some(*t));
    let n = picks.len();
    match picks.iter().filter(episode).count() {
        0 => trn!("{n} song you added" | "{n} songs you added" % n),
        e if e == n => trn!("{n} episode you added" | "{n} episodes you added" % n),
        _ => trn!("{n} item you added" | "{n} items you added" % n),
    }
}

fn offer_picks(s: &mut State, now: &QueueInfo) {
    use featherplay_core::{text::plain, trn};
    let station = now.station;
    if now.displaced.is_some() && s.queue.offer.as_ref().is_some_and(|o| o.station == station) {
        return;
    }
    if let Some(offer) = s.queue.offer.take()
        && let Some(message) = offer.message
    {
        s.withdraw(message);
    }
    let Some(songs) = &now.displaced else { return };
    let mut offer = Offer {
        station,
        message: None,
    };
    if s.following() {
        s.send(Action::Queue(QueueAction::ForgetPicks(station)));
    } else {
        let n = songs.len();
        let name = match songs.as_slice() {
            [one] => plain(&one.display_title()).into_owned(),
            all => added(all),
        };
        let event = if s.rooms.view.as_ref().is_some_and(|v| v.host) {
            trn!("Removed from the room queue" | "Removed from the room queue" % n)
        } else {
            trn!("Removed from Up next" | "Removed from Up next" % n)
        };
        let source = s.source();
        let message = Message::of(name, event).songs(s, songs.iter());
        s.tell(message.undo(s.tr("Play next"), move |s| {
            if !s.following()
                && s.queue
                    .offer
                    .as_ref()
                    .is_some_and(|o| o.station == station && o.message.is_some())
            {
                s.edit_queue(QueueAction::RestorePicks(station), source.clone());
            }
        }));
        offer.message = Some(s.messages.last());
    }
    s.queue.offer = Some(offer);
}
