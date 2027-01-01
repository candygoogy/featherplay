//! Which playlists have the songs that are about to be added, and what a press on one of
//! them does. Whatever shows the playlists asks here.
//!
//! A mark that isn't true keeps a person from adding a song, one that is missing costs
//! nothing: the service refuses what is there. So a doubt is no mark.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use featherplay_ytm::{Added, ApiError, PlaylistRemove};

use super::*;

/// The service tells of a change 10 to 25 s late. For a question asked within this time, what
/// was done here counts.
pub(crate) const LATE: Duration = Duration::from_secs(60);
/// No question is open for longer.
const KEPT: Duration = Duration::from_secs(600);
/// The most songs that are asked about, one read each. More get no marks.
const MOST: usize = 30;
/// The most writes that one press makes, when the service refuses all for a few.
const WRITES: usize = 40;
/// How long a row says that it has the songs.
const TOLD: f64 = 2.5;
const WAKE: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"marktold"));

/// How many of the songs a playlist has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Holds {
    All,
    Some,
}

pub(crate) struct Marks {
    source: Weak<Source>,
    /// The songs that are asked about, each once.
    songs: Vec<Asked>,
    /// The number of the question, and when it was asked. An answer to an earlier one marks
    /// nothing.
    asked: u64,
    at: Instant,
    /// For each of the songs, the playlists that have it. Empty before the answer.
    found: Vec<HashSet<String>>,
    /// The same of the pages that the app had read then. The service knows a video that was put
    /// in by its own id alone, a page has it as the song that the account lists for it.
    read: Vec<HashSet<String>>,
    /// How often a row changed, for lists that keep theirs.
    seen: u64,
    done: HashMap<String, HashMap<TrackId, Done>>,
    /// What was taken out on a page, while it can still be undone and until it is written.
    leaving: Vec<Removal>,
    /// The playlist whose row says that it has them, and until when.
    told: Option<(String, f64)>,
}

struct Removal {
    id: u64,
    list: String,
    title: String,
    tracks: HashSet<TrackId>,
}

impl Default for Marks {
    fn default() -> Self {
        Self {
            source: Weak::default(),
            songs: Vec::new(),
            asked: 0,
            at: Instant::now(),
            found: Vec::new(),
            read: Vec::new(),
            seen: 0,
            done: HashMap::new(),
            leaving: Vec::new(),
            told: None,
        }
    }
}

#[derive(Clone, PartialEq)]
struct Asked {
    id: TrackId,
    /// The account lists a music video as its song, with another id. So nobody can say that a
    /// video isn't what was taken out.
    video: bool,
}

/// Songs once each, as they are asked about.
fn asked(songs: &[Track]) -> Vec<Asked> {
    let mut seen = HashSet::new();
    let songs = songs.iter().filter(|song| seen.insert(&song.id));
    let one = |song: &Track| Asked {
        id: song.id.clone(),
        video: song.video_type != VideoType::Song,
    };
    songs.map(one).collect()
}

/// A song that was put into a playlist here, or taken out again.
struct Done {
    there: bool,
    at: Instant,
}

impl Marks {
    /// For another account. The numbers go on.
    pub(super) fn cleared(&self) -> Self {
        Self {
            asked: self.asked.wrapping_add(1),
            seen: self.seen,
            ..Self::default()
        }
    }

    /// These are in the playlist now.
    pub(super) fn came(&mut self, list: &PlaylistId, tracks: impl IntoIterator<Item = TrackId>) {
        self.note(list, tracks, true);
    }

    /// These were taken out of it.
    pub(super) fn went(&mut self, list: &PlaylistId, tracks: impl IntoIterator<Item = TrackId>) {
        self.note(list, tracks, false);
    }

    fn note(&mut self, list: &PlaylistId, tracks: impl IntoIterator<Item = TrackId>, there: bool) {
        let now = Instant::now();
        self.done.retain(|_, entries| {
            entries.retain(|_, done| now.saturating_duration_since(done.at) < KEPT);
            !entries.is_empty()
        });
        let mut tracks = tracks.into_iter().peekable();
        if tracks.peek().is_some() {
            let list = bare_playlist_id(&list.0);
            let entries = self.done.entry(list.to_owned()).or_default();
            for track in tracks {
                entries.insert(track, Done { there, at: now });
            }
        }
        self.seen += 1;
    }

    /// These are being taken out of a playlist on its page, under the number of that removal.
    pub(super) fn leaves(
        &mut self,
        id: u64,
        list: &PlaylistId,
        title: String,
        tracks: Vec<TrackId>,
    ) {
        let list = bare_playlist_id(&list.0).to_owned();
        self.leaving.push(Removal {
            id,
            list,
            title,
            tracks: tracks.into_iter().collect(),
        });
        self.seen += 1;
    }

    /// That removal is over: written, undone or refused.
    pub(super) fn settled(&mut self, id: u64) -> String {
        let Some(at) = self.leaving.iter().position(|of| of.id == id) else {
            return String::new();
        };
        self.seen += 1;
        self.leaving.swap_remove(at).title
    }

    /// One of these songs is on its way out of the playlist, as far as anybody can say.
    fn leaving(&self, list: &str, songs: &[Asked]) -> bool {
        let mut here = self.leaving.iter().filter(|of| of.list == list);
        here.any(|of| songs.iter().any(|x| x.video || of.tracks.contains(&x.id)))
    }

    #[cfg(all(test, feature = "probe"))]
    pub(super) fn asked(&self) -> u64 {
        self.asked
    }

    /// As if the question was asked this much later.
    #[cfg(all(test, feature = "probe"))]
    pub(super) fn later(&mut self, by: Duration) {
        self.at += by;
    }

    pub(crate) fn several(&self) -> bool {
        self.songs.len() > 1
    }

    /// This one was pressed, and says why nothing was done.
    pub(crate) fn tells(&self, list: &PlaylistId) -> bool {
        let list = bare_playlist_id(&list.0);
        self.told.as_ref().is_some_and(|(told, _)| told == list)
    }

    pub(crate) fn seen(&self) -> u64 {
        self.seen
    }

    /// Whether the playlist has the song at this place of the question, if that is known.
    fn there(&self, view: &mut ListMarks<'_>, at: usize) -> Option<bool> {
        let song = &self.songs[at];
        if view.leaving.iter().any(|of| of.tracks.contains(&song.id)) {
            return Some(false);
        }
        if let Some(done) = view
            .done
            .and_then(|entries| entries.get(&song.id))
            .filter(|d| d.at + LATE > self.at)
        {
            return Some(done.there);
        }
        if self.read[at].contains(view.list) {
            return Some(true);
        }
        // What the account lists the video as may be what was taken out.
        if song.video && view.any_removed(self.at) {
            return Some(false);
        }
        Some(self.found.get(at)?.contains(view.list))
    }

    fn for_list<'a>(&'a self, list: &'a str) -> ListMarks<'a> {
        ListMarks {
            list,
            done: self.done.get(list),
            leaving: self.leaving.iter().filter(|of| of.list == list).collect(),
            removed_video: None,
        }
    }

    /// What this playlist has of the songs that were asked about, as far as that is known.
    pub(crate) fn of(&self, list: &PlaylistId) -> Option<Holds> {
        if self.songs.is_empty() {
            return None;
        }
        let list = bare_playlist_id(&list.0);
        let mut view = self.for_list(list);
        let (mut yes, mut no) = (false, false);
        for i in 0..self.songs.len() {
            if self.there(&mut view, i) == Some(true) {
                yes = true;
            } else {
                no = true;
            }
            if yes && no {
                return Some(Holds::Some);
            }
        }
        yes.then_some(Holds::All)
    }

    /// The songs that this playlist surely has.
    fn known(&self, list: &PlaylistId) -> HashSet<TrackId> {
        let list = bare_playlist_id(&list.0);
        let mut view = self.for_list(list);
        self.songs
            .iter()
            .enumerate()
            .filter(|&(i, _)| self.there(&mut view, i) == Some(true))
            .map(|(_, song)| song.id.clone())
            .collect()
    }
}

struct ListMarks<'a> {
    list: &'a str,
    done: Option<&'a HashMap<TrackId, Done>>,
    leaving: Vec<&'a Removal>,
    removed_video: Option<bool>,
}

impl ListMarks<'_> {
    fn any_removed(&mut self, at: Instant) -> bool {
        if let Some(removed) = self.removed_video {
            return removed;
        }
        let removed = !self.leaving.is_empty()
            || self
                .done
                .is_some_and(|entries| entries.values().any(|d| !d.there && d.at + LATE > at));
        self.removed_video = Some(removed);
        removed
    }
}

/// What this playlist has of the songs that were asked about last.
pub(crate) fn of(s: &State, list: &PlaylistId) -> Option<Holds> {
    s.playlists.marks.of(list)
}

/// Its row was pressed, and says for a while that it has the song.
pub(crate) fn tells(s: &State, list: &PlaylistId) -> bool {
    s.playlists.marks.tells(list)
}

/// Asks once which playlists have these songs. Nothing is said when no answer comes.
pub(crate) fn ask(s: &mut State, source: &Arc<Source>, songs: &[Track]) {
    let marks = &mut s.playlists.marks;
    marks.asked = marks.asked.wrapping_add(1);
    marks.at = Instant::now();
    marks.source = Arc::downgrade(source);
    marks.songs = asked(songs);
    marks.found.clear();
    let ids: Vec<_> = marks.songs.iter().map(|song| &song.id).collect();
    marks.read = s.browse.lists_with(&ids);
    marks.told = None;
    let number = marks.asked;
    if ids.is_empty() || ids.len() > MOST || !s.signed_in || !source.signed_in() {
        return;
    }
    let ids: Vec<_> = ids.into_iter().cloned().collect();
    let work = move |src: Arc<Source>| async move { src.playlists_with(&ids).await };
    menus::request(s, source.clone(), work, move |s, result| {
        answered(s, number, result)
    });
}

pub(super) fn answered(s: &mut State, asked: u64, result: Result<Vec<Vec<PlaylistId>>, ApiError>) {
    let found = match result {
        Ok(found) if s.playlists.marks.asked == asked => found,
        Ok(_) => return,
        Err(e) => return log::info!("no marks for playlists: {e}"),
    };
    let marks = &mut s.playlists.marks;
    let bare = |id: PlaylistId| bare_playlist_id(&id.0).to_owned();
    let found = found.into_iter();
    marks.found = found
        .map(|lists| lists.into_iter().map(bare).collect())
        .collect();
    marks.seen += 1;
}

/// A row says that it has the songs only for a while.
pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let marks = &mut s.playlists.marks;
    let Some((_, until)) = marks.told else {
        return false;
    };
    if tx.clock() < until {
        tx.wake_at_key(WAKE, until);
        return false;
    }
    marks.told = None;
    marks.seen += 1;
    tx.animated();
    true
}

/// Puts these songs into a playlist, those that it does not have. Whether something is done:
/// a playlist that has them all only says so in its row, and another can be chosen.
pub(crate) fn press(
    s: &mut State,
    tx: &mut Tx,
    source: Arc<Source>,
    id: PlaylistId,
    songs: Vec<Track>,
) -> bool {
    let Some(title) = owned(s, &id.0).filter(|_| menus::current(s, &source)) else {
        return false;
    };
    let to = (id, title.to_owned());
    let marks = &s.playlists.marks;
    let mine = marks.source.ptr_eq(&Arc::downgrade(&source)) && marks.songs == asked(&songs);
    if mine && marks.of(&to.0) == Some(Holds::All) {
        tx.announce(tr!("Already in {}", to.1), rune::LiveRegion::Polite);
        let list = bare_playlist_id(&to.0.0).to_owned();
        let marks = &mut s.playlists.marks;
        marks.told = Some((list, tx.clock() + TOLD));
        marks.seen += 1;
        return false;
    }
    let there = if mine {
        marks.known(&to.0)
    } else {
        HashSet::new()
    };
    write(s, source, to, songs, Vec::new(), there);
    true
}

fn ids(songs: &[Track]) -> Vec<TrackId> {
    songs.iter().map(|song| song.id.clone()).collect()
}

/// To the end of an own playlist, from where Undo takes them out again.
/// `notes` says what is missing of them.
pub(crate) fn put(
    s: &mut State,
    source: Arc<Source>,
    to: (PlaylistId, String),
    songs: Vec<Track>,
    notes: Vec<String>,
) {
    write(s, source, to, songs, notes, HashSet::new());
}

/// What came of a write.
#[derive(Default)]
struct Came {
    added: Vec<PlaylistRemove>,
    /// The playlist had these.
    there: HashSet<TrackId>,
}

/// Adds them in their order. The service takes all of a request or, when it has one of the
/// songs, none. Then what the playlist lists is left out, and the rest goes in by halves until
/// each song is in or refused alone, as one can be listed with another id.
async fn add(
    src: &Source,
    list: &PlaylistId,
    ids: Vec<TrackId>,
    came: &mut Came,
) -> Result<(), ApiError> {
    let mut read = false;
    // The next one is the last.
    let mut left = vec![ids];
    for _ in 0..WRITES {
        let Some(mut part) = left.pop() else {
            break;
        };
        match src.add_to_playlist(list, &part).await {
            Ok(Added::Entries(added)) => came.added.extend(arrived(&part, added)),
            Ok(Added::There) if part.len() == 1 => came.there.extend(part),
            Ok(Added::There) if !read => {
                read = true;
                let page = src.playlist(list).await?;
                let listed: HashSet<_> = page.tracks.iter().map(|t| &t.id).collect();
                let (there, others): (Vec<_>, Vec<_>) =
                    part.into_iter().partition(|id| listed.contains(id));
                came.there.extend(there);
                if !others.is_empty() {
                    left.push(others);
                }
            }
            Ok(Added::There) => {
                let half = part.split_off(part.len() / 2);
                left.extend([half, part]);
            }
            Err(e) if came.added.is_empty() => return Err(e),
            // The message says how many are in.
            Err(e) => {
                log::warn!("not all songs were added: {e}");
                break;
            }
        }
    }
    // One that was given twice went in once.
    let Came { added, there } = came;
    there.retain(|id| !added.iter().any(|entry| entry.track == *id));
    Ok(())
}

/// The playlist has those that are `there`.
pub(super) fn write(
    s: &mut State,
    source: Arc<Source>,
    to: (PlaylistId, String),
    songs: Vec<Track>,
    notes: Vec<String>,
    there: HashSet<TrackId>,
) {
    if songs.is_empty() || s.browse.saves.gone(&to.0.0) || !writable(s, &source) {
        return;
    }
    // A song that is on its way out would be refused, and then be gone. It goes first.
    let list = bare_playlist_id(&to.0.0);
    if s.playlists.marks.leaving(list, &asked(&songs)) {
        let list = list.to_owned();
        let after = move |s: &mut State| write(s, source, to, songs, notes, there);
        s.playlists.after.push((list, Box::new(after)));
        s.send(Action::Playlist(PlaylistAction::FlushRemoval(None)));
        return;
    }
    let (list, mut left) = (to.0.clone(), ids(&songs));
    let asked = std::time::Instant::now();
    left.retain(|id| !there.contains(id));
    let work = move |src: Arc<Source>| async move {
        // A refusal can tell us which songs were there before a later request fails.
        let mut came = Came {
            there,
            ..Came::default()
        };
        let result = add(&src, &list, left, &mut came).await;
        Ok((came, result))
    };
    menus::request(s, source.clone(), work, move |s, reply| {
        let Ok((came, result)) = reply else { return };
        if s.browse.saves.gone(&to.0.0) {
            return;
        }
        let mut to = to;
        s.browse.saves.keep(&to.0.0, &mut to.1, asked);
        if let Err(e) = result {
            let mut missing = songs;
            missing.retain(|song| !came.there.contains(&song.id));
            let name = format!("{} · {}", to.1, selection_name(&missing));
            let message = edit_failure(s, &name, tr!("Couldn't add to playlist."), &e);
            menus::failure_again(s, message, &e, move |s| {
                super::add(s, source.clone(), missing.clone());
            });
        } else {
            told(s, source, to, songs, came, &notes);
        }
    });
}

/// What waited for a removal from this playlist, once none is under way.
pub(super) fn after_removal(s: &mut State, list: &PlaylistId) {
    let list = bare_playlist_id(&list.0);
    let marks = &s.playlists.marks;
    if marks.leaving.iter().any(|of| of.list == list) {
        return;
    }
    let all = std::mem::take(&mut s.playlists.after);
    let (now, later) = all.into_iter().partition(|(of, _)| of == list);
    s.playlists.after = later;
    let now: Vec<_> = now;
    for (_, act) in now {
        act(s);
    }
}

fn told(
    s: &mut State,
    source: Arc<Source>,
    (id, name): (PlaylistId, String),
    songs: Vec<Track>,
    Came { added, there }: Came,
    notes: &[String],
) {
    let marks = &mut s.playlists.marks;
    marks.came(&id, there.iter().cloned());
    marks.came(&id, added.iter().map(|entry| entry.track.clone()));
    if added.is_empty() && songs.iter().all(|song| there.contains(&song.id)) {
        let event = tr!("Already in {}", name);
        s.tell(messages::of_songs(s, &songs, None, &event));
        return;
    }
    if !added.is_empty() {
        crate::home::filled(s, &id, &name);
    }
    refresh(s, &id);
    let (there, songs): (Vec<_>, Vec<_>) =
        songs.into_iter().partition(|song| there.contains(&song.id));
    let (n, of) = (added.len(), songs.len());
    let event = tr!("Saved to {}", name);
    let mut message = if n == of {
        messages::of_songs(s, &songs, None, &event)
    } else {
        let came = |song: &&Track| added.iter().any(|entry| entry.track == song.id);
        let message = Message::of(tr!("{} of {} songs", n, of), event);
        message.songs(s, songs.iter().filter(came))
    };
    if !there.is_empty() {
        let n = there.len();
        message = message.and(&trn!(
            "{n} song was already there" | "{n} songs were already there" % n
        ));
    }
    message = notes
        .iter()
        .fold(message, |message, note| message.and(note));
    if !added.is_empty() {
        message = message.act(s.tr("Undo"), move |s: &mut State| {
            let to = (id.clone(), name.clone());
            take_out(s, source.clone(), to, added.clone(), songs.clone());
        });
    }
    s.tell(message);
}

/// This one has the songs, as if the service had said so.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn has(s: &mut State, list: &str) {
    preview(s, vec![(PlaylistId(list.into()), Holds::All)]);
}

/// These have the songs, or the first of them, as if the service had said so.
#[cfg(feature = "probe")]
pub(super) fn preview(s: &mut State, lists: Vec<(PlaylistId, Holds)>) {
    let marks = &s.playlists.marks;
    let of = |i: usize| {
        let has = lists.iter().filter(|(_, h)| i == 0 || *h == Holds::All);
        has.map(|(list, _)| list.clone()).collect()
    };
    let found = (0..marks.songs.len()).map(of).collect();
    // The service's own answer would replace this one.
    s.playlists.marks.asked += 1;
    answered(s, s.playlists.marks.asked, Ok(found));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_index_handles_overwrites_bare_ids_leaving_and_video_removals() {
        let mut marks = Marks {
            songs: vec![
                Asked {
                    id: TrackId("s1".into()),
                    video: false,
                },
                Asked {
                    id: TrackId("v1".into()),
                    video: true,
                },
            ],
            read: vec![HashSet::new(), HashSet::new()],
            found: vec![HashSet::from(["PL1".into()]), HashSet::from(["PL1".into()])],
            ..Marks::default()
        };
        let pl1 = PlaylistId("VLPL1".into());
        let pl2 = PlaylistId("PL2".into());
        assert_eq!(marks.of(&pl1), Some(Holds::All));
        assert_eq!(
            marks.known(&pl1),
            HashSet::from([TrackId("s1".into()), TrackId("v1".into())])
        );
        assert_eq!(marks.of(&pl2), None);

        // Removing an unrelated song hides a video's mark on that playlist only.
        marks.went(&pl1, [TrackId("other".into())]);
        marks.came(&pl2, []);
        assert_eq!(marks.of(&pl1), Some(Holds::Some));
        assert_eq!(marks.known(&pl1), HashSet::from([TrackId("s1".into())]));

        // Putting the video back explicitly overrides the video fallback; removing again flips it.
        marks.came(&pl1, [TrackId("v1".into())]);
        assert_eq!(marks.of(&pl1), Some(Holds::All));
        marks.leaves(1, &pl1, "PL1".into(), vec![TrackId("s1".into())]);
        assert!(marks.leaving("PL1", &marks.songs));
        assert_eq!(marks.of(&pl1), Some(Holds::Some));
        assert_eq!(marks.known(&pl1), HashSet::from([TrackId("v1".into())]));
        marks.settled(1);
        assert!(!marks.leaving("PL1", &marks.songs));

        // Past LATE, recent edits no longer override `found`.
        marks.at += LATE * 2;
        assert_eq!(marks.of(&pl1), Some(Holds::All));
    }
}
