//! An album confirmation belongs to one visit. Confirmed writes can outlive
//! that visit, but neither a progress update nor a new write crosses a login.
use std::collections::HashSet;
use std::sync::Arc;

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::Action;
use featherplay_core::model::{AlbumId, LikeStatus, Track, TrackId, VideoType};
use featherplay_core::text::plain;
use featherplay_core::{tr, trn};
use featherplay_ytm::ApiError;
use rune::El;

use crate::menus;
use crate::messages::{Message, of_songs};
use crate::ui::parts::{Glyph, Say, dialog, menu, pop::Entry};
use crate::ui::{Icon, icon_button};
use crate::{Page, State, home};

pub(crate) struct Album<'a> {
    pub source: &'a Arc<Source>,
    pub id: &'a AlbumId,
    pub title: &'a str,
    pub by: &'a str,
    pub cover: Option<&'a str>,
    pub tracks: &'a [Track],
}

#[derive(Clone, Copy)]
pub(crate) enum AlbumAction {
    LikeAll,
    RemoveLikes,
    DislikeAll,
    RemoveDislikes,
}

/// What is asked before the songs are rated.
pub(crate) struct Plan {
    action: AlbumAction,
    ids: Vec<TrackId>,
    source: Arc<Source>,
}

pub(crate) struct Job {
    action: AlbumAction,
    total: usize,
    done: usize,
    failure: Option<ApiError>,
    title: String,
    cover: Option<String>,
}

#[cfg(all(test, not(feature = "probe")))]
pub(crate) fn pending_likes() -> Job {
    Job {
        action: AlbumAction::LikeAll,
        total: 4,
        done: 0,
        failure: None,
        title: String::new(),
        cover: None,
    }
}

pub(crate) fn active<'a>(s: &'a State, source: &Arc<Source>) -> Option<Album<'a>> {
    let album = s.browse.album()?;
    (s.page == Page::List && Arc::ptr_eq(album.source, source) && menus::current(s, source))
        .then_some(album)
}

pub(crate) fn toolbar(s: &State, source: Arc<Source>, side: f32) -> El {
    let label = s.tr("Album menu");
    let button = icon_button(&s.theme, home::ALBUM_TOOLS, &label, Icon::More, false)
        .size(side, side)
        .radius(side / 2.)
        .fill(s.theme.selected());
    home::page_tools(s, button, source, true)
}

pub(crate) fn panel(s: &State, width: f32) -> Option<El> {
    let plan = s.menus.album.as_ref()?;
    let album = active(s, &plan.source)?;
    let label = ok_label(plan.action);
    let question = question(plan.action, plan.ids.len(), album.title);
    let plan = plan.clone();
    let cancel = s.tr("Cancel");
    let answers = dialog::answers(
        dialog::wide(width) - 2. * dialog::PAD,
        [
            (
                &cancel,
                dialog::answer(s, "album-cancel", &cancel, false)
                    .autofocus()
                    .on_entry(|s, _| _ = menus::close(s)),
            ),
            (
                label,
                dialog::answer(s, "album-confirm", label, true)
                    .on_entry(move |s, _| confirm(s, &plan)),
            ),
        ],
    );
    let picture = dialog::sleeve(s, album.cover, 56.);
    let head = dialog::head(s, picture, &question, None);
    Some(dialog::question(
        s,
        "actions-panel",
        &question,
        width,
        [head],
        answers,
    ))
}

/// The rows of the page's menu that rate every song.
pub(crate) fn ratings(s: &State, source: &Arc<Source>) -> Vec<El> {
    use AlbumAction::*;
    let none = active(s, source).is_none_or(|album| album.tracks.is_empty());
    let rows = [
        ("album-like", tr!("Like all songs"), LikeAll, Icon::Like),
        (
            "album-remove-likes",
            tr!("Remove likes"),
            RemoveLikes,
            Icon::Unlike,
        ),
        (
            "album-dislike",
            tr!("Mark all as “Not for me”"),
            DislikeAll,
            Icon::Dislike,
        ),
        (
            "album-remove-dislikes",
            tr!("Remove all “Not for me”"),
            RemoveDislikes,
            Icon::Block,
        ),
    ];
    let row = |(key, label, action, icon): (_, _, _, Icon)| {
        let face = || icon.element(20., s.look.ink2);
        let row = menu::Row {
            face: Some(&face),
            ..Default::default()
        };
        let row = menu::item(&s.look, Say::new(key, label), row);
        if none {
            return row.disabled(true).opacity(0.5);
        }
        if s.menus.rating_album.is_some() {
            let why = crate::browse::wait(s);
            return row
                .aria_disabled(true)
                .opacity(0.5)
                .help(why.as_str())
                .description(why);
        }
        let source = source.clone();
        row.on_press(move |s: &mut State| {
            home::dismiss_menu(s);
            pick(s, &source, action);
        })
    };
    rows.map(row).into()
}

/// Every song of the open page into a playlist.
pub(crate) fn add(s: &mut State, source: &Arc<Source>) {
    if let Some(songs) = active(s, source).map(|album| album.tracks.to_vec()) {
        crate::playlists::add(s, source.clone(), songs);
    }
}

fn pick(s: &mut State, source: &Arc<Source>, action: AlbumAction) {
    if s.menus.rating_album.is_some() || !menus::account(s, source, "Sign in to rate songs") {
        return;
    }
    let Some(album) = active(s, source) else {
        return;
    };
    let ids = affected(s, album.tracks, action);
    menus::close(s);
    if ids.is_empty() {
        s.tell(none_text(action));
    } else {
        s.menus.album = Some(Arc::new(Plan {
            source: source.clone(),
            action,
            ids,
        }));
    }
}

/// A like or a dislike goes to every song, however that is rated. One is taken
/// back only where it shows, and not from a song that waits for its answer:
/// that can fail, and the opposite would go.
fn affected(s: &State, tracks: &[Track], action: AlbumAction) -> Vec<TrackId> {
    let gone = match action {
        AlbumAction::LikeAll | AlbumAction::DislikeAll => None,
        AlbumAction::RemoveLikes => Some(LikeStatus::Like),
        AlbumAction::RemoveDislikes => Some(LikeStatus::Dislike),
    };
    let mut seen = HashSet::new();
    tracks
        .iter()
        .filter(|t| seen.insert(&t.id))
        .filter(|t| {
            gone.is_none_or(|like| {
                menus::rating(s, t) == like && !menus::unanswered(s, |id| *id == t.id)
            })
        })
        .map(|t| t.id.clone())
        .collect()
}

fn confirm(s: &mut State, plan: &Arc<Plan>) {
    let Some(asked) = &s.menus.album else {
        return;
    };
    if !Arc::ptr_eq(asked, plan) || s.menus.rating_album.is_some() {
        return;
    }
    menus::close(s);
    let Some(album) = active(s, &plan.source) else {
        return;
    };
    // Ratings can change behind the question. Never expand the selection.
    let asked: HashSet<_> = plan.ids.iter().collect();
    let mut ids = affected(s, album.tracks, plan.action);
    ids.retain(|id| asked.contains(id));
    let (title, cover) = (album.title.to_owned(), album.cover.map(str::to_owned));
    if !menus::account(s, &plan.source, "Sign in to rate songs") {
        return;
    }
    if ids.is_empty() {
        s.tell(none_text(plan.action));
        return;
    }
    let total = ids.len();
    if s.send(Action::RateAlbum(
        ids,
        target(plan.action),
        plan.source.clone(),
    )) {
        let job = Job {
            action: plan.action,
            total,
            done: 0,
            failure: None,
            title,
            cover,
        };
        let message = job.progress(s);
        s.menus.rating_album = Some(job);
        s.tell(message);
    }
}

fn likes(like: bool) -> AlbumAction {
    if like {
        AlbumAction::LikeAll
    } else {
        AlbumAction::RemoveLikes
    }
}

/// Like this song, or take the like back that it shows, the way its own heart
/// does it. Only the last answer is told.
pub(crate) fn rate_song(s: &mut State, source: Arc<Source>, track: &Track, like: bool) {
    if s.menus.rating_album.is_some() || !menus::account(s, &source, "Sign in to rate songs") {
        return;
    }
    let action = likes(like);
    if (like || menus::rating(s, track) == LikeStatus::Like)
        && menus::rate(s, &track.id, target(action), source)
    {
        menus::tell_answer(s, track, action);
    }
}

/// A video of somebody whom YouTube Music has no artist's page of.
fn plain_video(track: &Track) -> bool {
    track.video_type == VideoType::UserVideo && track.artists.iter().all(|a| a.id.is_none())
}

/// The answer for one song that was let go on Liked songs, or picked.
pub(crate) fn answered(s: &mut State, action: AlbumAction, track: &Track, well: bool) {
    if well {
        // YouTube Music doesn't put it among the songs.
        let video = plain_video(track);
        let event = match action {
            AlbumAction::LikeAll if video => tr!("Added to your liked videos"),
            AlbumAction::RemoveLikes if video => tr!("Removed from your liked videos"),
            AlbumAction::LikeAll => tr!("Added to Liked songs"),
            AlbumAction::RemoveLikes => tr!("Removed from Liked songs"),
            AlbumAction::DislikeAll => tr!("Marked as “Not for me”"),
            AlbumAction::RemoveDislikes => tr!("Removed “Not for me”"),
        };
        let message = of_songs(s, std::slice::from_ref(track), None, event);
        s.tell(match action {
            AlbumAction::RemoveLikes => message.gone(),
            AlbumAction::LikeAll if video => {
                message.act(s.tr(/* tr */ "Show"), crate::browse::open_videos)
            }
            _ => message,
        });
    } else {
        s.notice(unconfirmed());
    }
}

// The controller stops starting writes on the first failure. Count any
// outstanding successes before announcing the final result.
pub(crate) fn progress(s: &mut State, error: Option<&ApiError>, finished: bool) {
    let Some(job) = &mut s.menus.rating_album else {
        return;
    };
    if let Some(error) = error {
        job.failure.get_or_insert_with(|| error.clone());
    } else {
        job.done += 1;
    }
    if finished {
        let Some(job) = s.menus.rating_album.take() else {
            return;
        };
        let message = Message::of(plain(&job.title), job.result());
        s.worked();
        s.tell(match job.failure {
            Some(ApiError::ConsentRequired) => menus::consent(s, message.failed()),
            Some(e @ ApiError::Network(_)) if !e.refused() => {
                message.glyph(Glyph::Offline).failed()
            }
            Some(_) => message.failed(),
            None => message.done().covers(s, [job.cover.as_deref()]),
        });
    } else if job.failure.is_none() {
        let job = s.menus.rating_album.as_ref();
        if let Some(message) = job.map(|job| job.progress(s)) {
            s.tell(message);
        }
    }
}

impl Job {
    fn progress(&self, s: &State) -> Message {
        let text = progress_text(self.action, self.done, self.total);
        let message = Message::of(plain(&self.title), text);
        message
            .part(self.done, self.total)
            .covers(s, [self.cover.as_deref()])
    }

    fn result(&self) -> String {
        let total = self.total;
        let Some(error) = &self.failure else {
            return done_text(self.action, total);
        };
        let why = reason(error);
        match error {
            _ if self.done > 0 => tr!("Stopped after {} of {}: {}", self.done, total, why),
            // It can have been done all the same.
            ApiError::Network(_) | ApiError::Parse(_) if !error.refused() => unconfirmed().into(),
            _ => tr!("Nothing changed: {}", why),
        }
    }
}

fn target(action: AlbumAction) -> LikeStatus {
    match action {
        AlbumAction::LikeAll => LikeStatus::Like,
        AlbumAction::DislikeAll => LikeStatus::Dislike,
        AlbumAction::RemoveLikes | AlbumAction::RemoveDislikes => LikeStatus::Indifferent,
    }
}

fn quoted(name: &str) -> String {
    format!("\u{201C}{name}\u{201D}")
}

fn question(action: AlbumAction, n: usize, album: &str) -> String {
    let album = quoted(album);
    match action {
        AlbumAction::LikeAll => trn!("Like {n} song on {}?" | "Like {n} songs on {}?" % n, album),
        AlbumAction::RemoveLikes => trn!(
            "Remove the like from {n} song on {}?" | "Remove likes from {n} songs on {}?" % n,
            album
        ),
        AlbumAction::DislikeAll => {
            trn!(
                "Mark {n} song on {} as “Not for me”?"
                    | "Mark {n} songs on {} as “Not for me”?" % n,
                album
            )
        }
        AlbumAction::RemoveDislikes => trn!(
            "Remove “Not for me” from {n} song on {}?"
                | "Remove “Not for me” from {n} songs on {}?" % n,
            album
        ),
    }
}

fn ok_label(action: AlbumAction) -> &'static str {
    match action {
        AlbumAction::LikeAll => tr!("Like"),
        AlbumAction::RemoveLikes => tr!("Remove likes"),
        AlbumAction::DislikeAll => tr!("Not for me"),
        AlbumAction::RemoveDislikes => tr!("Remove “Not for me”"),
    }
}

/// Only what is taken back can find nothing to do.
fn none_text(action: AlbumAction) -> &'static str {
    match action {
        AlbumAction::RemoveDislikes => tr!("No “Not for me” to remove right now"),
        _ => tr!("No likes to remove right now"),
    }
}

/// While the job runs, with `done` of its `total` songs rated so far.
fn progress_text(action: AlbumAction, done: usize, total: usize) -> String {
    match action {
        AlbumAction::LikeAll => tr!("Liking songs… {} of {}", done, total),
        AlbumAction::RemoveLikes => tr!("Removing likes… {} of {}", done, total),
        AlbumAction::DislikeAll => tr!("Marking songs as “Not for me”… {} of {}", done, total),
        AlbumAction::RemoveDislikes => tr!("Removing “Not for me”… {} of {}", done, total),
    }
}

fn done_text(action: AlbumAction, n: usize) -> String {
    match action {
        AlbumAction::LikeAll => trn!("Liked {n} song" | "Liked {n} songs" % n),
        AlbumAction::RemoveLikes => trn!("Removed {n} like" | "Removed {n} likes" % n),
        AlbumAction::DislikeAll => {
            trn!("Marked {n} song as “Not for me”" | "Marked {n} songs as “Not for me”" % n)
        }
        AlbumAction::RemoveDislikes => {
            trn!("Removed “Not for me” from {n} song" | "Removed “Not for me” from {n} songs" % n)
        }
    }
}

fn unconfirmed() -> &'static str {
    tr!("Couldn't confirm the change. Check the connection, then try again.")
}

/// Why a write failed, short enough to follow "Stopped after 4 of 12: ".
fn reason(e: &ApiError) -> &'static str {
    match e {
        ApiError::AuthExpired | ApiError::SignInRequired => tr!("sign in again"),
        ApiError::ConsentRequired => tr!("review Google's consent options in your browser"),
        ApiError::Network(_) if e.refused() => tr!("the music service said no"),
        ApiError::Network(_) => tr!("no connection"),
        ApiError::NotFound => tr!("a song wasn't found"),
        ApiError::Parse(_) => tr!("the music service said no"),
    }
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use LikeStatus::{Dislike, Indifferent, Like};
    use featherplay_controller::controller::{SharedTracks, UiEvent};
    use featherplay_core::queue::EntryId;
    use rune::{Env, Key, tooling::HeadlessScopeGuard};

    #[test]
    fn a_mixed_album_uses_current_ratings_once_per_song_in_album_order() {
        use AlbumAction::*;
        let mut s = crate::probe::start("still-album", true).unwrap();
        let queued = s.player.as_mut().unwrap().current.as_mut().unwrap();
        queued.like = Like;
        let mut tracks: [Track; 5] = std::array::from_fn(|_| queued.clone());
        tracks[0].like = Indifferent;
        tracks[1].id = TrackId("b".into());
        tracks[2].id = TrackId("a".into());
        tracks[2].like = Indifferent;
        tracks[3].id = TrackId("c".into());
        s.event(UiEvent::RatingResult(tracks[1].id.clone(), Some(Dislike)));
        let ids = |action| affected(&s, &tracks, action);
        let [a, b, c, d, _] = tracks.each_ref().map(|t| t.id.clone());
        for all in [LikeAll, DislikeAll] {
            assert_eq!(ids(all), [&a, &b, &c, &d].map(Clone::clone));
        }
        assert_eq!(ids(RemoveLikes), [a, d]);
        assert_eq!(ids(RemoveDislikes), [b]);
        // Its heart goes by the same.
        assert_eq!(menus::rating(&s, &tracks[0]), Like);
        // Radio can omit ratings even for songs explicitly rated on the album.
        s.player.as_mut().unwrap().current.as_mut().unwrap().like = Indifferent;
        tracks[0].like = Dislike;
        assert_eq!(
            affected(&s, &tracks[..1], RemoveDislikes),
            [tracks[0].id.clone()]
        );
        // A copy that is to come counts as the current one does.
        let row = Track {
            like: Indifferent,
            ..tracks[3].clone()
        };
        let mut player = s.player.clone().unwrap();
        player.upcoming = SharedTracks::numbered(vec![tracks[3].clone()], vec![EntryId(1)]);
        s.event(UiEvent::Player(player));
        assert_eq!(menus::rating(&s, &row), Like);
        let ids = affected(&s, std::slice::from_ref(&row), RemoveLikes);
        assert_eq!(ids.as_slice(), std::slice::from_ref(&row.id));
        // It is a hint for a neutral row. What a row says itself goes first.
        let row = Track {
            like: Dislike,
            ..row
        };
        assert_eq!(menus::rating(&s, &row), Dislike);
        assert!(affected(&s, &[row], RemoveLikes).is_empty());
    }

    #[test]
    fn remove_likes_requires_a_settled_like_at_selection_and_confirmation() {
        let mut s = crate::probe::start("album", true).unwrap();
        let album = s.browse.album().unwrap();
        let source = album.source.clone();
        let track = album.tracks[0].clone();
        let mut commands = s.transport.capture_actions();
        s.event(UiEvent::RatingResult(track.id.clone(), Some(Dislike)));
        assert!(s.rate(&track, Like, source.clone()));
        assert!(affected(&s, std::slice::from_ref(&track), AlbumAction::RemoveLikes).is_empty());

        s.event(UiEvent::RatingResult(track.id.clone(), Some(Like)));
        pick(&mut s, &source, AlbumAction::RemoveLikes);
        let plan = s.menus.album.clone().unwrap();
        assert!(s.rate(&track, Dislike, source));
        confirm(&mut s, &plan);
        assert!(s.menus.rating_album.is_none());
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok())
                .any(|a| matches!(a, Action::RateAlbum(..)))
        );
    }

    #[test]
    fn album_confirmation_queues_behind_both_song_clicks_before_any_reply() {
        let mut s = crate::probe::start("album", true).unwrap();
        let album = s.browse.album().unwrap();
        let track = album.tracks[0].clone();
        let source = album.source.clone();
        let mut commands = s.transport.capture_actions();
        s.event(UiEvent::RatingResult(track.id.clone(), Some(Indifferent)));
        assert!(s.rate(&track, Like, source.clone()));
        assert_eq!(
            affected(&s, std::slice::from_ref(&track), AlbumAction::LikeAll),
            std::slice::from_ref(&track.id)
        );
        assert!(s.rate(&track, Indifferent, source.clone()));
        pick(&mut s, &source, AlbumAction::LikeAll);
        let plan = s.menus.album.clone().unwrap();
        confirm(&mut s, &plan);
        s.transport.restore_actions();
        for expected in [Like, Indifferent] {
            let click = commands.try_recv().unwrap();
            assert!(matches!(&click, Action::RateFrom(id, status, _)
                if *id == track.id && *status == expected));
            s.transport.actions.send(click).unwrap();
        }
        let album = commands.try_recv().unwrap();
        assert!(matches!(&album, Action::RateAlbum(ids, Like, origin)
            if ids == std::slice::from_ref(&track.id) && Arc::ptr_eq(origin, &source)));
        s.transport.actions.send(album).unwrap();
        crate::probe::wait(&mut s, |s| Ok(s.menus.rating_album.is_none())).unwrap();
        assert_eq!(menus::confirmed_rating(&s, &track.id), Some(Like));
        assert_eq!(menus::rating(&s, &track), Like);
    }

    #[test]
    fn album_menu_asks_before_rating_and_takes_back_only_what_shows() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("album", true).unwrap();
        let track = s.browse.album().unwrap().tracks[0].clone();
        s.event(UiEvent::RatingResult(track.id.clone(), Some(Indifferent)));
        let mut received = s.transport.capture_actions();
        let mut commands = std::iter::from_fn(|| received.try_recv().ok())
            .filter(|action| !matches!(action, Action::Prepare(_) | Action::Prefetch { .. }));
        let mut rt = crate::shell::app(s).headless_runtime((1280., 900.), Env::new(true, 1.));
        rt.frame(0.);
        rt.frame(0.25);
        rt.click("album-tools");
        assert!(rt.find("album-link").is_some());
        rt.click("album-pin");
        rt.click("album-tools");
        assert!(rt.find_by_role("menuitem", &rt.state.tr("Unpin")).is_ok());
        rt.click("album-unpin");
        rt.click("album-tools");
        rt.click_by_role("menuitem", tr!("Like all songs"));
        assert!(rt.find("album-confirm").is_some());
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
        rt.frame(0.);
        assert!(!menus::visible(&rt.state));
        assert!(rt.state.menus.rating_album.is_none());
        assert!(commands.next().is_none());

        for (key, status) in [
            ("album-like", Like),
            ("album-remove-likes", Indifferent),
            ("album-dislike", Dislike),
            ("album-remove-dislikes", Indifferent),
        ] {
            rt.click("album-tools");
            rt.click(key);
            assert!(rt.find("album-confirm").is_some());
            assert!(commands.next().is_none());
            rt.click("album-confirm");
            assert!(
                matches!(commands.next(), Some(Action::RateAlbum(ids, actual, source))
                if ids == [track.id.clone()] && actual == status && menus::current(&rt.state, &source))
            );
            rt.update(|s, _| {
                s.event(UiEvent::AlbumRating {
                    id: track.id.clone(),
                    result: Ok(status),
                    finished: true,
                })
            });
            rt.frame(0.);
            assert_eq!(menus::rating(&rt.state, &track), status);
            // Only what is taken back can find nothing to do.
            rt.click("album-tools");
            rt.click(key);
            let asks = rt.find("album-confirm").is_some();
            assert_eq!(asks, status != Indifferent, "{key}");
            if asks {
                rt.click("album-cancel");
            }
            assert!(!menus::visible(&rt.state));
            assert!(commands.next().is_none());
        }
    }

    /// A player whose writes are held, with a song to make others of.
    fn likes() -> (rune::Runtime<State>, impl FnMut() -> Vec<Sent>, Track) {
        let s = crate::probe::start("still-album", true).unwrap();
        let track = s.player.as_ref().unwrap().current.clone().unwrap();
        let mut rt = crate::shell::app(s).headless_runtime((1280., 900.), Env::new(true, 1.));
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        let mut received = rt.state.transport.capture_actions();
        let sent = move || {
            let all = std::iter::from_fn(|| received.try_recv().ok());
            let all = all.filter_map(|action| match action {
                Action::RateFrom(id, to, _) => Some(("own", vec![id.0], to)),
                Action::RateAlbum(ids, to, _) => {
                    Some(("all", ids.into_iter().map(|id| id.0).collect(), to))
                }
                _ => None,
            });
            all.collect()
        };
        (rt, sent, track)
    }

    type Sent = (&'static str, Vec<String>, LikeStatus);

    fn song(track: &Track, id: &str) -> Track {
        Track {
            id: TrackId(id.into()),
            like: Indifferent,
            ..track.clone()
        }
    }

    fn rate(rt: &mut rune::Runtime<State>, songs: &[Track], like: bool) {
        rt.update(|s, _| {
            let source = s.source();
            rate_song(s, source, &songs[0], like);
        });
        rt.frame(0.1);
    }

    fn tells(rt: &mut rune::Runtime<State>, event: UiEvent) {
        rt.update(|s, _| s.event(event));
        rt.frame(0.3);
    }

    fn says(rt: &rune::Runtime<State>, what: &str) -> bool {
        let mut all = rt.elements().into_iter().filter_map(|e| e.text);
        all.any(|text| text.contains(what))
    }

    #[test]
    fn one_song_goes_the_way_of_its_heart_and_only_its_answer_is_told() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, mut sent, track) = likes();
        let [a, b] = ["a", "b"].map(|id| song(&track, id));
        let of = |song: &Track, to| UiEvent::RatingResult(song.id.clone(), to);
        let answer = |to| of(&a, to);
        let own = |to| ("own", vec!["a".to_owned()], to);
        for (like, to, said) in [
            (true, Like, "Added to Liked songs"),
            (false, Indifferent, "Removed from Liked songs"),
        ] {
            rate(&mut rt, std::slice::from_ref(&a), like);
            assert!(rt.find("said").is_none(), "before the answer");
            // Its heart has it at once.
            assert_eq!(menus::rating(&rt.state, &a), to);
            tells(&mut rt, answer(Some(to)));
            assert!(says(&rt, said) && rt.find("notice-act").is_none());
            assert_eq!(sent(), [own(to)]);
            rt.update(|s, _| s.messages.hush());
            rt.frame(0.1);
        }
        rate(&mut rt, std::slice::from_ref(&a), true);
        // It can be taken back before the answer, and a lost one is no "no".
        rate(&mut rt, std::slice::from_ref(&a), false);
        assert_eq!(sent(), [own(Like), own(Indifferent)]);
        tells(&mut rt, answer(Some(Like)));
        assert!(rt.find("said").is_none(), "of what was taken back");
        tells(&mut rt, answer(None));
        let notice = rt.state.said().unwrap();
        assert!(notice.starts_with("Couldn't confirm"), "{notice}");
        rt.update(|s, _| s.dismiss_notice());

        // Who rates it by hand meanwhile sees it at the heart.
        rate(&mut rt, std::slice::from_ref(&b), true);
        rt.update(|s, _| assert!(s.rate(&b, Dislike, s.source())));
        tells(&mut rt, of(&b, Some(Like)));
        tells(&mut rt, of(&b, Some(Dislike)));
        assert!(rt.find("said").is_none() && rt.state.said().is_none());
    }

    /// YouTube Music doesn't put such a video among the songs.
    #[test]
    fn a_video_that_is_not_a_song_is_told_of_as_a_liked_video() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, _sent, track) = likes();
        let mut video = song(&track, "v");
        video.video_type = featherplay_core::model::VideoType::UserVideo;
        for artist in &mut video.artists {
            artist.id = None;
        }
        let answer = |to| UiEvent::RatingResult(video.id.clone(), Some(to));
        rate(&mut rt, std::slice::from_ref(&video), true);
        tells(&mut rt, answer(Like));
        assert!(says(&rt, "Added to your liked videos"));
        rt.click("notice-act");
        assert!(crate::browse::showing_videos(&rt.state));
        rate(&mut rt, std::slice::from_ref(&video), false);
        tells(&mut rt, answer(Indifferent));
        assert!(says(&rt, "Removed from your liked videos") && rt.find("notice-act").is_none());
        // One that somebody uploaded to an artist's page can be a song there.
        video.artists = track.artists.clone();
        rate(&mut rt, std::slice::from_ref(&video), true);
        tells(&mut rt, answer(Like));
        let own = video.artists.iter().any(|a| a.id.is_some());
        assert!(own && says(&rt, "Added to Liked songs"));
    }

    #[test]
    fn a_like_is_always_sent_and_told_once_after_the_last_answer() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, mut sent, track) = likes();
        let mut a = song(&track, "a");
        a.like = Like;
        tells(&mut rt, UiEvent::RatingResult(a.id.clone(), Some(Like)));
        for _ in 0..2 {
            rate(&mut rt, std::slice::from_ref(&a), true);
        }
        let own = || ("own", vec!["a".to_owned()], Like);
        assert_eq!(sent(), [own(), own()]);
        for last in [false, true] {
            assert!(rt.find("said").is_none(), "before the last answer");
            tells(&mut rt, UiEvent::RatingResult(a.id.clone(), Some(Like)));
            assert_eq!(says(&rt, "Added to Liked songs"), last);
        }
    }

    /// The change may have been made, and search says of every song that it is
    /// not rated. Neither tells of a like to remove.
    #[test]
    fn a_dislike_with_a_lost_answer_is_never_taken_for_a_like() {
        use featherplay_ytm::SearchFilter;
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, mut sent, _) = likes();
        let track = rt.state.browse.album().unwrap().tracks[0].clone();
        let answer = |to| UiEvent::RatingResult(track.id.clone(), to);
        tells(&mut rt, answer(Some(Indifferent)));
        for key in ["album-tools", "album-dislike", "album-confirm"] {
            rt.click(key);
        }
        assert_eq!(sent().len(), 1);
        tells(
            &mut rt,
            UiEvent::AlbumRating {
                id: track.id.clone(),
                result: Err(ApiError::Network(String::new())),
                finished: true,
            },
        );
        rt.click("album-tools");
        rt.click("album-remove-likes");
        assert!(rt.find("album-confirm").is_none() && sent().is_empty());

        let mut s = crate::probe::start("still-recorded-playlist", true).unwrap();
        let _sent = s.transport.capture_actions();
        let lists = s.transport.catalog.fixtures().unwrap();
        let found = lists.search(SearchFilter::Songs).unwrap().songs[0].clone();
        s.event(UiEvent::RatingResult(found.id.clone(), Some(Dislike)));
        assert!(s.rate(&found, Like, s.source()));
        s.event(UiEvent::RatingResult(found.id.clone(), None));
        crate::browse::search_filtered(&mut s, "test".into(), SearchFilter::Songs);
        crate::probe::wait(&mut s, crate::browse::perf_ready).unwrap();
        let row = s.browse_visible_song(0).unwrap();
        assert_eq!((&row.id, row.like), (&found.id, Indifferent));
        assert_eq!(menus::rating(&s, row), Dislike);
    }

    #[test]
    fn session_check_on_a_rating_offers_consent_without_sending_the_rating_again() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, mut sent, track) = likes();
        let a = song(&track, "a");
        rate(&mut rt, std::slice::from_ref(&a), true);
        assert_eq!(sent().len(), 1);
        tells(
            &mut rt,
            UiEvent::RatingRefused(a.id, ApiError::ConsentRequired),
        );
        assert!(says(&rt, "consent options"));
        assert!(says(&rt, "Open in browser"));
        rt.click("notice-act");
        assert!(sent().is_empty());
    }

    #[test]
    fn every_song_that_waits_has_its_own_answer() {
        let _scope = HeadlessScopeGuard::enter();
        let (mut rt, _sent, track) = likes();
        let [a, b] = ["a", "b"].map(|id| song(&track, id));
        rate(&mut rt, std::slice::from_ref(&a), true);
        rate(&mut rt, std::slice::from_ref(&b), true);
        tells(&mut rt, UiEvent::RatingResult(b.id, Some(Like)));
        assert!(says(&rt, "Added to Liked songs"));
        tells(&mut rt, UiEvent::RatingResult(a.id, None));
        let notice = rt.state.said().unwrap();
        assert!(notice.starts_with("Couldn't confirm"), "{notice}");
    }

    fn start_job(s: &mut State) -> Vec<TrackId> {
        s.menus.rating_album = Some(Job {
            action: AlbumAction::LikeAll,
            total: 8,
            done: 0,
            failure: None,
            title: "Oil on Rain".into(),
            cover: None,
        });
        (0..8).map(|i| TrackId(i.to_string())).collect()
    }

    #[test]
    fn first_failure_stops_new_writes_and_counts_late_successes_after_navigation() {
        let mut s = crate::probe::start("album", true).unwrap();
        let ids = start_job(&mut s);
        s.navigate(Page::Settings);
        for i in [1, 0, 3, 2] {
            s.event(UiEvent::AlbumRating {
                id: ids[i].clone(),
                result: if i == 0 {
                    Err(ApiError::Network(String::new()))
                } else {
                    Ok(Like)
                },
                finished: i == 2,
            });
        }
        assert!(s.menus.rating_album.is_none());
        let stopped = tr!("Stopped after {} of {}: {}", 3, 8, tr!("no connection"));
        assert!(s.said().unwrap().ends_with(&stopped));
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(
                menus::confirmed_rating(&s, id),
                (1..=3).contains(&i).then_some(Like)
            );
        }
    }

    #[test]
    fn identity_change_discards_the_job_and_its_late_replies() {
        let mut s = crate::probe::start("album", true).unwrap();
        let ids = start_job(&mut s);
        s.event(UiEvent::Account { signed_in: false });
        assert!(s.menus.rating_album.is_none());
        s.event(UiEvent::AlbumRating {
            id: ids[0].clone(),
            result: Ok(Like),
            finished: true,
        });
        assert!(
            ids.iter()
                .all(|id| menus::confirmed_rating(&s, id).is_none())
        );
    }
}
