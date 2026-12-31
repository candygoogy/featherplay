//! Song and card actions retain the record and login that produced the row.
mod aside;
mod card;
mod library;
pub(crate) mod opener;
mod popup;
mod song;
#[cfg(all(test, feature = "probe"))]
pub(crate) mod tests;

use crate::queue::comments::compose::Question;
pub(crate) use card::{Gathered, Many, artist_radio, gather, many, open_card, ready};
use popup::{Anchor, Shown};
pub(crate) use popup::{Panel, poll, view as popup};
pub(crate) fn comment_action(s: &State, key: &str, label: &str, icon: Icon) -> El {
    popup::action(s, key, label, icon)
}
use song::song;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{Action, QueueAction, SharedTracks, UiEvent};
use featherplay_controller::link::{Link, share_link};
use featherplay_controller::place::Place;
use featherplay_controller::task;
use featherplay_core::model::{ArtistRef, LibraryToggle, LikeStatus, Track, TrackId, VideoType};
use featherplay_core::queue::EntryId;
use featherplay_ytm::ApiError;
use rune::{El, FocusGroupAxis, Key, Tx, row};

use crate::messages::{self, Message};
use crate::queue::Edit;
use crate::ui::parts::Glyph;
use crate::ui::parts::pop::Entry as _;
use crate::ui::{Icon, body, hit, icon_button, muted, scroll, title};
use crate::{Page, State, album_actions, browse, playlists};

#[derive(Default)]
pub(crate) struct Menus {
    pub shortcuts: bool,
    pub album: Option<album_actions::Dialog>,
    pub rating_album: Option<album_actions::Job>,
    /// The menu that is open, and the last one, which may still be on its way
    /// out.
    open: Shown,
    pub(crate) owner: Option<crate::browse::OwnerCheck>,
    last: Shown,
    /// Whether Move up and Move down were present as the menu closed.
    last_position: Option<(usize, usize)>,
    pop: crate::ui::parts::pop::Pop,
    aside: aside::Aside,
    picker_return: Option<Box<PickerReturn>>,
    library: HashMap<TrackId, Known<Arc<LibraryToggle>>>,
    library_writes: HashMap<TrackId, library::Writing>,
    ratings: HashMap<TrackId, Known<LikeStatus>>,
    pending: HashMap<TrackId, PendingRating>,
    /// How the songs in Up next are rated, of those that are.
    queued: (SharedTracks, HashMap<TrackId, LikeStatus>),
    pub(crate) rated_track: Option<Box<Track>>,
}

struct Known<T> {
    /// Opening a queue row gives us a fallback, but no read date.
    at: Option<Instant>,
    /// Prefer recently used actions over those seen only in a page.
    used: Option<Instant>,
    value: T,
}

const LIMIT: usize = 512;

fn remember<T>(
    map: &mut HashMap<TrackId, Known<T>>,
    id: &TrackId,
    value: T,
    at: Option<Instant>,
    used: Option<Instant>,
) {
    if map.len() >= LIMIT
        && !map.contains_key(id)
        && let Some((old, oldest)) = map.iter().min_by_key(|(_, entry)| (entry.used, entry.at))
    {
        if used.is_none() && (oldest.used.is_some() || at < oldest.at) {
            return;
        }
        let old = old.clone();
        map.remove(&old);
    }
    map.insert(id.clone(), Known { at, used, value });
}

fn actions(track: &Track) -> Option<&Arc<LibraryToggle>> {
    track
        .library
        .as_ref()
        .filter(|pair| !pair.add.trim().is_empty() && !pair.remove.trim().is_empty())
}

// The controller serializes writes per login, identity and track. Menus
// resets on account changes, so only the count and last intent are needed.
struct PendingRating {
    writes: usize,
    latest: LikeStatus,
    /// What the last answer is said of in words.
    told: Option<Box<(album_actions::AlbumAction, Track)>>,
}

impl Menus {
    /// Only a live answer requested after a write can correct it. Cached
    /// pages, older reads and a row without that button carry no such news.
    pub(crate) fn received(
        &mut self,
        tracks: &[Track],
        asked: Option<Instant>,
        current: Option<&Track>,
    ) {
        let Some(asked) = asked else { return };
        // A large page needs at most one cacheful of new entries. Still
        // refresh known rows throughout the page, including the open menu.
        let mut added = 0;
        let mut missing = None;
        let mut refresh = false;
        for track in tracks {
            if let Some(pair) = actions(track)
                && !self.library_writes.contains_key(&track.id)
            {
                let shown = self
                    .open
                    .song
                    .as_mut()
                    .filter(|(row, _)| row.id == track.id);
                let last = self.library.get(&track.id);
                if last.map_or(added < LIMIT || shown.is_some(), |last| {
                    Some(asked) > last.at
                }) {
                    added += usize::from(last.is_none());
                    let used = last
                        .and_then(|entry| entry.used)
                        .or_else(|| shown.as_ref().map(|_| Instant::now()));
                    remember(
                        &mut self.library,
                        &track.id,
                        pair.clone(),
                        Some(asked),
                        used,
                    );
                    if let Some((row, _)) = shown {
                        row.library = Some(pair.clone());
                    }
                }
            }
            if (!track.like_known && track.like == LikeStatus::Indifferent)
                || self.pending.contains_key(&track.id)
            {
                continue;
            }
            if let Some(last) = self.ratings.get_mut(&track.id) {
                if Some(asked) <= last.at {
                    continue;
                }
                last.at = Some(asked);
                last.value = track.like;
            } else {
                // A restored queue leaves out account data. Fill its missing
                // hearts from a live page, including the next songs.
                if track.like == LikeStatus::Indifferent {
                    continue;
                }
                let missing = missing.get_or_insert_with(|| {
                    current
                        .into_iter()
                        .chain(self.queued.0.iter())
                        .take(LIMIT)
                        .filter(|t| !t.like_known && t.like == LikeStatus::Indifferent)
                        .map(|t| &t.id)
                        .collect::<HashSet<_>>()
                });
                if !missing.contains(&track.id) {
                    continue;
                }
                remember(&mut self.ratings, &track.id, track.like, Some(asked), None);
            }
            if let Some((shown, _)) = &mut self.open.song
                && shown.id == track.id
            {
                shown.like = track.like;
            }
            refresh |= current.is_some_and(|t| t.id == track.id);
        }
        if refresh {
            self.project_rating(current);
        }
    }

    fn shown(&self) -> &Shown {
        if self.open.present() {
            &self.open
        } else {
            &self.last
        }
    }

    /// How a song is shown: on its way, confirmed here, or as this copy says.
    /// Radio and search leave ratings out, which reads as neutral, so for a
    /// neutral copy the one that plays or is to come can say more.
    fn rating(&self, track: &Track, current: Option<&Track>) -> LikeStatus {
        let told = |t: &Track| {
            Some(t.like).filter(|&like| t.like_known || like != LikeStatus::Indifferent)
        };
        let pending = self.pending.get(&track.id).map(|p| p.latest);
        pending
            .or_else(|| self.ratings.get(&track.id).map(|r| r.value))
            .or_else(|| told(track))
            .or_else(|| current.filter(|t| t.id == track.id).and_then(told))
            .or_else(|| self.queued.1.get(&track.id).copied())
            .unwrap_or(LikeStatus::Indifferent)
    }

    fn queue(&mut self, upcoming: &SharedTracks) {
        if self.queued.0 != *upcoming {
            let rated = upcoming
                .iter()
                .filter(|t| t.like != LikeStatus::Indifferent);
            let mut all = HashMap::new();
            for track in rated {
                all.entry(track.id.clone()).or_insert(track.like);
            }
            self.queued = (upcoming.clone(), all);
        }
    }

    // Keep the controller snapshot intact for rollback and queue operations.
    // Only copy the current song while the displayed rating differs.
    fn project_rating(&mut self, current: Option<&Track>) {
        self.rated_track = current.and_then(|track| {
            let like = self.rating(track, current);
            (like != track.like).then(|| {
                let mut shown = Box::new(track.clone());
                shown.like = like;
                shown
            })
        });
    }

    /// Whether confirmed ratings would change any of them.
    pub(crate) fn rated_otherwise(&self, tracks: &[Track]) -> bool {
        let other = |t: &Track| self.ratings.get(&t.id).is_some_and(|r| r.value != t.like);
        tracks.iter().any(other)
    }

    // Restored pages can go straight into the queue. Only confirmed
    // ratings belong in those tracks, even during an optimistic toggle.
    pub(crate) fn apply_confirmed_ratings(&self, tracks: &mut [Track]) {
        if self.ratings.is_empty() {
            return;
        }
        for track in tracks {
            if let Some(rating) = self.ratings.get(&track.id) {
                track.like = rating.value;
            }
        }
    }
}

/// The song of a menu is this one of the coming songs, wherever that is by now.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Upcoming {
    id: EntryId,
    play_id: u64,
}

impl Upcoming {
    /// Its place among how many, as long as it is to come.
    fn position(self, s: &State) -> Option<(usize, usize)> {
        let rows = &s.player.as_ref()?.upcoming;
        let row = rows.row(self.id)?;
        (self.play_id == s.transport.catalog.play_id()).then_some((row, rows.len()))
    }
}

struct PickerReturn {
    track: Track,
    source: Arc<Source>,
    anchor: Option<Anchor>,
    upcoming: Option<Upcoming>,
}

pub(crate) fn picked_track(s: &State) -> Option<&Track> {
    s.menus.picker_return.as_ref().map(|p| &p.track)
}

pub(crate) fn back_to_song(s: &mut State, tx: &mut Tx) {
    let Some(previous) = s.menus.picker_return.take() else {
        return;
    };
    open(s, previous.track, previous.source);
    if song_open(s) {
        s.menus.open.anchor = previous.anchor;
        s.menus.open.upcoming = previous.upcoming;
        if tx.press_point().is_none() {
            s.menus.pop.open(true, false);
        }
        tx.focus("song-add", tx.focus_visible());
        tx.scroll_into_view_in("song-actions", "song-add");
    }
}

/// How a song is rated, as far as that is known. Its heart, the menus and what
/// takes ratings back all go by this.
pub(crate) fn rating(s: &State, t: &Track) -> LikeStatus {
    let current = s.player.as_ref().and_then(|p| p.current.as_ref());
    s.menus.rating(t, current)
}

/// Whether one of these songs still waits for its answer.
pub(crate) fn unanswered(s: &State, these: impl Fn(&TrackId) -> bool) -> bool {
    s.menus.pending.keys().any(these)
}

pub(crate) fn confirmed_rating(s: &State, id: &TrackId) -> Option<LikeStatus> {
    s.menus.ratings.get(id).map(|r| r.value)
}

/// The last answer that this song waits for is said in words.
pub(crate) fn tell_answer(s: &mut State, track: &Track, of: album_actions::AlbumAction) {
    if let Some(pending) = s.menus.pending.get_mut(&track.id) {
        pending.told = Some(Box::new((of, track.clone())));
    }
}

fn refresh_rating(s: &mut State, id: &TrackId) {
    if let Some(track) = s.player.as_ref().and_then(|p| p.current.as_ref())
        && track.id == *id
    {
        s.menus.project_rating(Some(track));
    }
}

pub(crate) fn rate(s: &mut State, id: &TrackId, latest: LikeStatus, source: Arc<Source>) -> bool {
    if !account(s, &source, "Sign in to rate songs")
        || !s.send(Action::RateFrom(id.clone(), latest, source))
    {
        return false;
    }
    let writes = s.menus.pending.get(id).map_or(0, |p| p.writes) + 1;
    // Its own heart shows what becomes of it.
    let pending = PendingRating {
        writes,
        latest,
        told: None,
    };
    s.menus.pending.insert(id.clone(), pending);
    refresh_rating(s, id);
    true
}

pub(crate) fn confirm_rating(s: &mut State, id: &TrackId, status: LikeStatus) {
    let now = Some(Instant::now());
    remember(&mut s.menus.ratings, id, status, now, now);
    crate::browse::rated(s);
    if let Some((track, _)) = &mut s.menus.open.song
        && track.id == *id
    {
        track.like = status;
    }
    refresh_rating(s, id);
}

// Play, Enqueue and Undo can receive the bar's optimistic copy. A rejected
// write must never make it back into the queue via one of those actions.
pub(crate) fn queue_rating(s: &State, track: &Track) -> LikeStatus {
    if let Some(status) = confirmed_rating(s, &track.id) {
        return status;
    }
    if let Some(current) = s.player.as_ref().and_then(|p| p.current.as_ref())
        && current.id == track.id
        && s.menus.pending.contains_key(&track.id)
    {
        return current.like;
    }
    track.like
}

pub(crate) fn open(s: &mut State, mut track: Track, source: Arc<Source>) {
    close(s);
    if !current(s, &source) {
        return;
    }
    track.like = queue_rating(s, &track);
    s.menus.library_actions(&mut track);
    s.wheel.stop();
    s.menus.pop.restart(s.wheel.reduced.get());
    aside::fresh(s);
    s.menus.open.song = Some((track, source));
}

pub(crate) fn open_comment(s: &mut State, tx: &mut Tx, generation: u64, id: String, key: String) {
    close(s);
    s.wheel.stop();
    s.menus.pop.restart(s.wheel.reduced.get());
    aside::fresh(s);
    s.menus.open.comment = Some((generation, id));
    anchor_to(s, tx, Some((key.clone(), key)));
}

pub(crate) fn comment_open(s: &State, generation: u64, id: &str) -> bool {
    s.menus
        .open
        .comment
        .as_ref()
        .is_some_and(|(g, key)| *g == generation && key == id)
}

pub(crate) fn comment_question(s: &State) -> Option<&Question> {
    s.menus.open.question.as_deref()
}

pub(crate) fn ask_comment(s: &mut State, tx: &mut Tx, question: Question) {
    close(s);
    s.wheel.stop();
    s.menus.pop.restart(s.wheel.reduced.get());
    if tx.press_point().is_none() {
        s.menus.pop.open(true, false);
    }
    tx.focus_when_shown(question.safe(), tx.press_point().is_none());
    s.menus.open.question = Some(Box::new(question));
}

pub(crate) fn anchor(s: &mut State, tx: &mut Tx) {
    let button = tx.focused().map(str::to_owned);
    anchor_to(s, tx, button.map(|key| (key.clone(), key)));
}

/// The button of the song menu that the picker was opened from.
pub(crate) fn picker_button(s: &State) -> Option<String> {
    match &s.menus.picker_return.as_ref()?.anchor {
        Some(Anchor::Button { key, .. }) => Some(key.clone()),
        _ => None,
    }
}

/// What gets the focus back from the menu that was closed last.
fn opener_of_last(s: &State) -> Option<String> {
    match s.menus.last.anchor.as_ref()? {
        Anchor::Button { back, .. } => Some(back.clone()),
        Anchor::Point(_) => None,
    }
}

fn anchor_to(s: &mut State, tx: &mut Tx, button: Option<(String, String)>) {
    if popup_open(s) {
        s.menus.open.anchor = button.map(|(key, back)| Anchor::Button { key, back });
        again(s);
        // A modal normally takes the first live action. After clicking,
        // Down should select that action and Enter alone should do nothing.
        if tx.press_point().is_some() {
            tx.focus("actions-panel", false);
        } else {
            s.menus.pop.open(true, false);
        }
    }
}

pub(crate) fn anchor_at(s: &mut State, tx: &mut Tx, at: rune::PointerPress) {
    // Menu and Shift+F10 also dispatch to on_secondary_press. A real right
    // click can leave keyboard focus on an entirely different row.
    if tx.press_activation().is_none() && !tx.touch_tap() && tx.focus_visible() {
        anchor(s, tx);
    } else if popup_open(s) {
        s.menus.open.anchor = Some(Anchor::Point(at));
        again(s);
        tx.focus("actions-panel", false);
    }
}

/// The same menu at the same place, before it had gone, goes on from there.
fn again(s: &mut State) {
    let (open, last) = (&s.menus.open, &s.menus.last);
    let song = |shown: &Shown| shown.song.as_ref().map(|(track, _)| track.id.clone());
    let same = match (&open.card, &last.card) {
        (Some(card), Some(last)) => card.item == last.item,
        (None, None) => {
            song(open).is_some() && song(open) == song(last)
                || open.comment.is_some() && open.comment == last.comment
        }
        _ => false,
    };
    let there = match (&open.anchor, &last.anchor) {
        (Some(Anchor::Button { key, .. }), Some(Anchor::Button { key: last, .. })) => key == last,
        (Some(Anchor::Point(at)), Some(Anchor::Point(last))) => {
            (at.x - last.x).abs().max((at.y - last.y).abs()) < 4.
        }
        _ => false,
    };
    if same && there {
        s.menus.pop.resume(s.wheel.reduced.get());
    }
}

pub(crate) fn open_upcoming(s: &mut State, track: Track, source: Arc<Source>, id: EntryId) {
    open(s, track, source);
    s.menus.open.upcoming = Some(Upcoming {
        id,
        play_id: s.transport.catalog.play_id(),
    });
}

/// The menu of one of the coming songs is open.
pub(crate) fn of_upcoming(s: &State) -> bool {
    s.menus.open.upcoming.is_some() || s.menus.picker_return.is_some() && playlists::dialog_open(s)
}

pub(crate) fn song_open(s: &State) -> bool {
    s.menus.open.song.is_some() && !playlists::dialog_open(s)
}

pub(crate) fn popup_open(s: &State) -> bool {
    song_open(s)
        || s.menus.open.card.is_some()
        || s.menus.open.comment.is_some()
        || comment_question(s).is_some()
}

pub(crate) fn visible(s: &State) -> bool {
    s.menus.shortcuts
        || s.menus.album.is_some()
        || s.menus.open.present()
        || playlists::dialog_open(s)
}

pub(crate) fn close(s: &mut State) -> bool {
    if comment_question(s).is_some() {
        crate::queue::comments::compose::dismiss(s);
    }
    s.menus.picker_return = None;
    let list = playlists::close(s);
    let menu = leave(s);
    let album = s.menus.album.take();
    std::mem::take(&mut s.menus.shortcuts) || list || menu.is_some() || album.is_some()
}

pub(crate) fn event(s: &mut State, ev: &UiEvent) {
    match ev {
        UiEvent::Player(player) => {
            s.menus.queue(&player.upcoming);
            s.menus.project_rating(player.current.as_ref());
        }
        UiEvent::Together(_) => card::dismiss_if_empty(s),
        UiEvent::AlbumRating {
            id,
            result,
            finished,
        } => {
            if s.menus.rating_album.is_some()
                && let Ok(status) = result
            {
                confirm_rating(s, id, *status);
            }
            album_actions::progress(s, result.as_ref().err(), *finished);
        }
        UiEvent::RatingResult(id, _) | UiEvent::RatingRefused(id, _) => {
            let mut told = None;
            if let Some(pending) = s.menus.pending.get_mut(id) {
                pending.writes -= 1;
                if pending.writes == 0 {
                    told = pending.told.take();
                    s.menus.pending.remove(id);
                }
            }
            if let UiEvent::RatingResult(_, Some(status)) = ev {
                confirm_rating(s, id, *status);
            } else {
                refresh_rating(s, id);
            }
            if let UiEvent::RatingRefused(_, error) = ev {
                if !s.menus.pending.contains_key(id) {
                    failure(s, /* tr */ "Couldn't change the rating.", error);
                }
                return;
            }
            if let Some((action, track)) = told.map(|told| *told) {
                album_actions::answered(
                    s,
                    action,
                    &track,
                    matches!(ev, UiEvent::RatingResult(_, Some(_))),
                );
            }
        }
        UiEvent::Account { .. }
        | UiEvent::AskIdentity
        | UiEvent::Identity(_)
        | UiEvent::Unreachable => {
            s.menus = Menus::default();
        }
        _ => {}
    }
}

pub(crate) fn current(s: &State, source: &Source) -> bool {
    (!cfg!(feature = "probe") || matches!(source, Source::Fixtures(_)))
        && s.transport.catalog.accepts_write(source)
}

pub(crate) fn account(s: &mut State, source: &Source, reason: &'static str) -> bool {
    if matches!(source, Source::Unreachable) {
        let text = s.tr("Can't reach the music service. Check the connection, then try again.");
        s.tell(Message::new(text).glyph(Glyph::Offline).failed());
        return false;
    }
    if !s.signed_in || !source.signed_in() {
        s.tell(Message::new(s.tr(reason)).glyph(Glyph::Artist));
        s.navigate(Page::Account);
        return false;
    }
    current(s, source)
}

// Both checks matter. The service must see the original identity even when a
// switch happens after dispatch, and a late reply must leave the new UI alone.
pub(crate) fn request<
    T: Send + 'static,
    F: Future<Output = Result<T, ApiError>> + Send + 'static,
>(
    s: &State,
    source: Arc<Source>,
    work: impl FnOnce(Arc<Source>) -> F + Send + 'static,
    done: impl FnOnce(&mut State, Result<T, ApiError>) + Send + 'static,
) {
    if !current(s, &source) {
        return;
    }
    let post = s.post();
    let catalog = s.transport.catalog.clone();
    task::boxed_on(&s.transport.runtime, async move {
        if catalog.accepts_write(&source) {
            let result = work(source.clone()).await;
            post.send(move |s: &mut State| {
                if current(s, &source) {
                    done(s, result);
                }
            });
        }
    });
}

pub(crate) fn failure(s: &mut State, what: &'static str, e: &ApiError) {
    let message = failed(s, "", &s.tr(what), e);
    s.tell(message);
}

/// The same with a button that does it once more, where that can help.
pub(crate) fn failure_again(
    s: &mut State,
    message: Message,
    e: &ApiError,
    again: impl Fn(&mut State) + 'static,
) {
    s.tell(if signed_out(e) || matches!(e, ApiError::ConsentRequired) {
        message
    } else {
        message.act(s.tr("Try again"), again)
    });
}

pub(crate) fn signed_out(e: &ApiError) -> bool {
    matches!(e, ApiError::AuthExpired | ApiError::SignInRequired)
}

/// The title was captured with the request. It can contain punctuation
/// and placeholders of its own, so keep it separate from the advice.
pub(crate) fn failed(s: &State, name: &str, what: &str, e: &ApiError) -> Message {
    let advice = match e {
        ApiError::AuthExpired | ApiError::SignInRequired => "{} Sign in again, then try once more.",
        ApiError::ConsentRequired =>
        /* tr */
        {
            "{} Review Google's consent options in your browser."
        }
        ApiError::Network(_) if !e.refused() => "{} Check the connection, then try again.",
        _ => "{} The music service said no.",
    };
    let text = s.tr(advice).replace("{}", what);
    let message = if name.is_empty() {
        Message::new(text)
    } else {
        Message::of(name, text)
    }
    .failed();
    match e {
        ApiError::ConsentRequired => consent(s, message),
        ApiError::Network(_) if !e.refused() => message.glyph(Glyph::Offline),
        _ if signed_out(e) => sign_in(s, message),
        _ => message,
    }
}

pub(crate) fn sign_in(s: &State, message: Message) -> Message {
    message.act(s.tr("Sign in"), crate::account::sign_in)
}

pub(crate) fn consent(s: &State, message: Message) -> Message {
    message.act(s.tr("Open in browser"), crate::account::consent)
}

/// What happened to what was saved to the library, or taken out of it.
pub(crate) fn in_library(saved: bool) -> &'static str {
    if saved {
        featherplay_core::tr!("Saved to your library")
    } else {
        featherplay_core::tr!("Removed from your library")
    }
}

/// How high a [`choice`] is.
pub(crate) const CHOICE: f32 = 36.;

pub(crate) fn choice(s: &State, key: &str, label: &str) -> El {
    hit(&s.theme, key, label).h(CHOICE).px(10.).w_full().child(
        body(&s.theme, label)
            .min_w(0.)
            .grow(1.)
            .help_when_truncated(label),
    )
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn shortened_menu_choice_keeps_the_artist_name() {
    use rune::{Env, Runtime, col, tooling::HeadlessScopeGuard};

    const LABEL: &str = "Go to artist · A collaboration with a very long artist name";
    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("still-queue", true).unwrap();
    let mut rt = Runtime::new(
        state,
        |s, _| col().w_full().child(choice(s, "artist", LABEL)),
        (220., 48.),
        Env::new(true, 1.5),
    );
    rt.frame(0.);
    let elements = rt.elements();
    let label = elements
        .iter()
        .find(|e| e.text.as_deref() == Some(LABEL))
        .unwrap();
    assert!(label.text_cut);
    assert_eq!(label.help.as_deref(), Some(LABEL));
    assert!(rt.find_by_role("button", LABEL).is_ok());
}

pub(crate) fn copy(s: &State, link: Link) -> El {
    choice(s, "menu-copy", &s.tr("Copy link")).on_entry(move |s: &mut State, tx: &mut Tx| {
        copy_link(s, tx, &link);
    })
}

fn copy_link(s: &mut State, tx: &mut Tx, link: &Link) {
    close(s);
    if cfg!(test) || !cfg!(feature = "probe") {
        tx.copy_then(share_link(link), |s: &mut State, result, _| {
            s.copied(
                result.is_ok(),
                /* tr */ "Link copied",
                /* tr */ "Couldn't copy the link.",
            );
        });
    }
}

pub(crate) fn track_menu_label(track: &Track) -> &'static str {
    match track.video_type {
        VideoType::Episode =>
        /* tr */
        {
            "Episode menu"
        }
        VideoType::Live =>
        /* tr */
        {
            "Station menu"
        }
        _ =>
        /* tr */
        {
            "Song menu"
        }
    }
}

fn song_name(track: &Track) -> Option<String> {
    let line = |text: &str| crate::search::query::single_line(&featherplay_core::text::plain(text));
    let artist = track
        .artists
        .iter()
        .map(|a| line(&a.name))
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let title = line(&track.display_title());
    match (artist.is_empty(), title.is_empty()) {
        (true, true) => None,
        (true, false) => Some(title),
        (false, true) => Some(artist),
        (false, false) => Some(format!("{artist} - {title}")),
    }
}

pub(crate) fn copy_name(track: &Track, tx: &mut Tx) {
    let Some(name) = song_name(track) else { return };
    tx.copy_then(name, |s: &mut State, result, _| {
        s.copied(
            result.is_ok(),
            /* tr */ "Copied",
            /* tr */ "Couldn't copy the song name.",
        );
    });
}

pub(crate) fn menu_step(event: &rune::KeyEvent, at: Option<usize>, count: usize) -> Option<usize> {
    use rune::Mods;
    if count == 0 {
        return None;
    }
    Some(match (&event.key, event.mods) {
        (Key::Tab, Mods::SHIFT) | (Key::Up, Mods::NONE) => {
            at.filter(|&i| i > 0).unwrap_or(count) - 1
        }
        (Key::Down | Key::Tab, Mods::NONE) => at.map_or(0, |i| (i + 1) % count),
        (Key::Home, Mods::NONE) => 0,
        (Key::End, Mods::NONE) => count - 1,
        _ => return None,
    })
}

pub(crate) fn frame(s: &State, width: f32, heading: &str, height: f32, contents: El) -> El {
    let name = title(&s.theme, heading, 18.).help(heading);
    action_panel(s, width, heading, name, contents).h(height)
}

fn action_panel(s: &State, width: f32, heading: &str, name: El, contents: El) -> El {
    let t = &s.theme;
    let mut dismiss = icon_button(t, "actions-dismiss", &s.tr("Close"), Icon::Close, false)
        .on_press(|s: &mut State| {
            close(s);
        });
    let contents = match contents.key_ref() {
        Some("album-actions" | "playlist-actions") => {
            // Rune starts on the first enabled action and skips disabled
            // rating or pin commands as the active account changes.
            dismiss = dismiss.tab_index(-1);
            crate::ui::parts::menu::guarded(contents)
                .focus_group()
                .focus_group_axis(FocusGroupAxis::Vertical)
                .focus_group_wrap(true)
        }
        _ => contents,
    };
    crate::ui::parts::dialog::panel(s, "actions-panel", heading, width)
        .shrink()
        .min_h(0.)
        .padding(16.)
        .gap(10.)
        .child(
            row()
                .center_y()
                .gap(8.)
                .child(name.grow(1.).min_w(0.))
                .child(dismiss),
        )
        .child(contents)
}

/// The keys of the window that work now, what each does, and whether that is
/// about what plays.
pub(crate) fn shortcuts(s: &State) -> impl Iterator<Item = (String, String, bool)> {
    [
        ("Ctrl+K", /* tr */ "Search", false),
        ("Ctrl+F", /* tr */ "Find", false),
        ("Ctrl+B", /* tr */ "Collapse or expand sidebar", false),
        ("Ctrl+M", /* tr */ "Mini player", true),
        ("Space", /* tr */ "Play or pause", true),
        ("← / →", /* tr */ "Seek 5 seconds", true),
        ("Ctrl+← / →", /* tr */ "Previous or next song", true),
        ("↑ / ↓", /* tr */ "Volume", true),
        ("Ctrl+S", /* tr */ "Shuffle", true),
        ("Ctrl+R", /* tr */ "Repeat", true),
        ("Ctrl+L", /* tr */ "Lyrics", true),
        ("U", /* tr */ "Up next", true),
        ("F", /* tr */ "Now playing", true),
        ("W", /* tr */ "Words alone", true),
        ("T", /* tr */ "Translate", true),
        ("F11", /* tr */ "Lyrics in full screen", true),
        ("Ctrl+Shift+L", /* tr */ "Desktop lyrics", true),
        (
            /* tr */ "Ctrl+= / + / - / 0",
            /* tr */ "Lyrics text size",
            true,
        ),
        (
            /* tr */ "Ctrl+Shift+Plus / Minus",
            /* tr */ "Zoom in or out",
            false,
        ),
        ("Ctrl+Shift+0", /* tr */ "Reset zoom to 100%", false),
        #[cfg(windows)]
        ("Ctrl+Shift+R", /* tr */ "Reset zoom to 100%", false),
        ("Ctrl+A", /* tr */ "Select all songs or cards", false),
        ("Ctrl+Z", /* tr */ "Undo", false),
        (
            "Alt+↑ / ↓",
            /* tr */ "Move selected songs up or down",
            false,
        ),
        (
            "Alt+Home / End",
            /* tr */ "Move selection to top or bottom",
            false,
        ),
        (
            "Alt+1 – 0 / -",
            /* tr */ "Open a section of Settings",
            false,
        ),
        ("Alt+←", /* tr */ "Back", false),
        ("Alt+→", /* tr */ "Forward", false),
        (
            /* tr */ "Esc",
            /* tr */ "Clear selection, close or go back",
            false,
        ),
        #[cfg(target_os = "linux")]
        ("Ctrl+Q", /* tr */ "Quit", false),
        ("Ctrl+/", /* tr */ "Keyboard shortcuts", false),
    ]
    .into_iter()
    .filter(|(keys, ..)| match *keys {
        "Ctrl+L" | "W" | "T" | "F11" | "Ctrl+= / + / - / 0" => s.settings.lyrics,
        "Ctrl+Shift+L" => crate::lyrics::desktop_offered(s),
        _ => true,
    })
    .map(|(keys, does, playing)| (s.tr(keys), s.tr(does), playing))
}

pub(crate) fn panel(s: &State, window: (f32, f32)) -> Option<El> {
    let width = window.0;
    if s.menus.shortcuts {
        use crate::ui::parts::{dialog, keys, slots};
        use crate::ui::tokens::Type;

        let t = &s.theme;
        let media_keys = s.tr(/* tr */ "Media keys");
        // Preserve the full action at narrow widths and in long translations.
        // Leave the two panel insets and the gap between action and binding.
        let room = dialog::wide(width) - 2. * 16. - 8.;
        let line = |binding: &str, action: String| {
            let name = slots::wide(&action, Type::Text.style(), 0.);
            let keys =
                if binding == media_keys || name + keys::width(binding, Type::SecondLine) > room {
                    muted(t, binding).shrink_by(0.)
                } else {
                    keys::caps(&s.look, binding, Type::SecondLine, t.dim)
                };
            row()
                .w_full()
                .h(28.)
                .gap(8.)
                .center_y()
                .child(
                    body(t, &action)
                        .min_w(0.)
                        .grow(1.)
                        .help_when_truncated(action),
                )
                .child(keys)
        };
        let mut list = scroll("shortcut-list").gap(5.);
        list = list.children(shortcuts(s).map(|(binding, action, _)| line(&binding, action)));
        // The system hears these, whichever app has the window.
        let head = title(t, &s.tr(/* tr */ "From any app"), 14.).pt(12.);
        let media = s.tr(/* tr */ "Play, pause or skip");
        list = list
            .child(head.role("heading"))
            .child(line(&media_keys, media));
        let own = crate::preferences::outside(s);
        list = list.children(own.into_iter().map(|(keys, does)| line(&keys, does)));
        if crate::preferences::hotkeys_off(s) {
            let off = featherplay_core::tr!(
                "Global hotkeys are off. Turn them on in Settings > Keyboard."
            );
            list = list.child(muted(t, off).wrap().w_full().pt(4.));
        }
        return Some(frame(s, width, &s.tr("Keyboard shortcuts"), 520., list));
    }
    album_actions::panel(s, width).or_else(|| playlists::panel(s, window))
}

#[derive(Clone, Copy)]
enum Pick {
    Play,
    Next,
    Upcoming(Edit),
    Queue,
    Radio,
    Rate(LikeStatus),
    Add,
    Save,
    Artist(usize),
    Episode,
    MarkEpisode(bool),
    Show,
    Album,
    Block(bool),
    Speakers,
    Room,
    Search,
    CopyName,
    Browser,
    Copy,
}

fn block_artist(s: &mut State, artist: ArtistRef, on: bool) {
    if s.filters.blocks(&artist) != on && s.send(Action::BlockArtist(artist.clone(), on)) {
        let line = if on {
            "Blocked {}. Their songs are skipped."
        } else {
            "Unblocked {}."
        };
        let message = Message::new(s.tr(line).replace("{}", &artist.name)).glyph(Glyph::Artist);
        s.tell(message.undo(s.tr("Undo"), move |s| {
            s.send(Action::BlockArtist(artist.clone(), !on));
        }));
    }
}

/// Close the menu of a song or a card, which stays to be seen as it goes.
fn leave(s: &mut State) -> Option<Shown> {
    s.menus.owner = None;
    let open = std::mem::take(&mut s.menus.open);
    if !open.present() {
        return None;
    }
    // A closing menu must not own the next wheel gesture.
    s.wheel.stop();
    aside::gone(s);
    s.menus.last_position = open.upcoming.and_then(|row| row.position(s));
    s.menus.last = open.clone();
    Some(open)
}

fn apply(s: &mut State, tx: &mut Tx, pick: Pick) {
    let Some(Shown {
        song: Some((t, origin)),
        anchor,
        upcoming,
        ..
    }) = leave(s)
    else {
        return;
    };
    if !current(s, &origin) {
        return;
    }
    if s.following() && matches!(pick, Pick::Play | Pick::Next | Pick::Queue | Pick::Radio) {
        crate::rooms::blocked_pick(s);
        return;
    }
    match pick {
        Pick::CopyName => copy_name(&t, tx),
        Pick::Browser => crate::preferences::open_link(s, &share_link(&Link::Track(t.id))),
        Pick::Copy => {
            let link = if t.video_type == VideoType::Episode {
                Link::Episode(t.id)
            } else {
                Link::Track(t.id)
            };
            copy_link(s, tx, &link);
        }
        Pick::Upcoming(edit) => {
            if upcoming.is_some_and(|row| row.position(s).is_some()) {
                edit.apply(s, &origin);
            }
        }
        Pick::Play => {
            s.play_tracks(vec![t], 0, origin);
        }
        Pick::Next => {
            messages::queue(s, QueueAction::PlayNext(t), None, &[], origin);
        }
        Pick::Queue => {
            messages::queue(s, QueueAction::Enqueue(vec![t]), None, &[], origin);
        }
        Pick::Radio => {
            s.play_radio(&t, origin);
        }
        Pick::Rate(status) => {
            s.rate(&t, status, origin);
        }
        Pick::Add => {
            playlists::add(s, origin.clone(), vec![t.clone()]);
            if playlists::dialog_open(s) {
                s.menus.picker_return = Some(Box::new(PickerReturn {
                    track: t,
                    source: origin,
                    anchor,
                    upcoming,
                }));
                tx.focus("picker-back", tx.focus_visible());
            }
        }
        Pick::Save => library::toggle(s, origin, t),
        Pick::Artist(i) => {
            if let Some(id) = t.artists.get(i).and_then(|artist| artist.id.clone()) {
                browse::open_place(s, Place::Artist(id));
            }
        }
        Pick::Episode => browse::episode_details(s, t),
        Pick::MarkEpisode(played) => {
            s.send(Action::MarkEpisode(t.id, played, origin));
        }
        Pick::Show => {
            if let Some(show) = t.episode.as_ref().and_then(|e| e.show.as_ref()) {
                browse::open_place(s, Place::Playlist(show.id.clone()));
            }
        }
        Pick::Album => {
            if let Some(album) = t.album {
                browse::open_place(s, Place::Album(album.id));
            }
        }
        Pick::Block(on) => {
            if let Some(artist) = t.artists.into_iter().next() {
                block_artist(s, artist, on);
            }
        }
        Pick::Speakers => crate::controls::play_on(s),
        Pick::Room => s.navigate(Page::Room),
        Pick::Search => {
            let artist = t.artists.first().map_or("", |a| &a.name);
            browse::search(s, format!("{} {}", artist, t.title));
        }
    }
}
