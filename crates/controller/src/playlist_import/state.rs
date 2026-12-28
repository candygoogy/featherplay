//! An import while it lasts: what the file asks for, what was found and chosen, and how far
//! its playlists are written. It outlives its page and the app, as one file per import and
//! one beside it for what came after that was written.
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use featherplay_core::model::{LikeStatus, PlaylistId, Track, TrackId, VideoType};
use featherplay_ytm::PlaylistPrivacy;
use serde::{Deserialize, Serialize};

use super::matching::{Doubt, First, first};
use super::{Import, LeftOut, Song};
use crate::playlist_write::{ADD, CREATE, MOST, New};

const VERSION: u32 = 2;
/// The folder of the unfinished imports.
const FOLDER: &str = "imports";

/// A song that can be the wanted one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub track: Track,
    /// Why it isn't sure, the weightiest first. None for a sure one, and for what a person
    /// searched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doubts: Vec<Doubt>,
}

impl From<Track> for Offer {
    fn from(track: Track) -> Self {
        Self {
            track,
            doubts: Vec::new(),
        }
    }
}

/// What a search brought.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    Sure(Track),
    Doubtful(Vec<Offer>),
    Missing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum State {
    /// Not searched yet.
    Waits,
    Sure(Offer),
    /// A person has to say which. At least one.
    Check(Vec<Offer>),
    Missing,
    /// It was asked for, and every time the service had no answer for it.
    Failed,
    /// A person said this one.
    Chosen {
        at: usize,
        offers: Vec<Offer>,
    },
    /// A person left it out. What it was before.
    LeftOut(Box<State>),
}

impl State {
    fn offers(&self) -> &[Offer] {
        match self {
            Self::Sure(offer) => std::slice::from_ref(offer),
            Self::Check(offers) | Self::Chosen { offers, .. } => offers,
            Self::LeftOut(was) => was.offers(),
            Self::Waits | Self::Missing | Self::Failed => &[],
        }
    }

    /// What the search says of a song that waits for it. Of one that the file named itself it
    /// says the name, and a person's answer stays.
    fn found(&mut self, song: &Song, found: &Found) {
        match (&mut *self, found) {
            (Self::LeftOut(was), _) => was.found(song, found),
            (Self::Waits, Found::Doubtful(offers)) => {
                *self = Self::Check(offers.iter().cloned().map(slim).collect());
            }
            (Self::Waits | Self::Sure(_), Found::Sure(track)) => {
                *self = Self::Sure(slim(track.clone().into()));
            }
            (Self::Waits | Self::Sure(_), Found::Missing) => *self = Self::Missing,
            (Self::Chosen { offers, .. }, Found::Sure(track)) => {
                let own = |offer: &&mut Offer| Some(&offer.track.id.0) == song.id.as_ref();
                if let Some(offer) = offers.iter_mut().find(own) {
                    offer.track = slim(track.clone().into()).track;
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub song: Song,
    pub state: State,
    pub delivery: Delivery,
    /// The file has only its id, and its name was asked for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    named: bool,
    /// Derived once per search or on the disk thread when resuming. Never
    /// parse thousands of titles in a view or on a button press.
    #[serde(skip)]
    first: Option<First>,
}

/// Only the final count confirms which of the sent songs are in the playlist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Delivery {
    Unsent,
    Pending,
    Sent { confirmed: bool },
}

impl Item {
    fn line(&self) -> (&str, &str, &str, Option<u32>, Option<&str>) {
        let s = &self.song;
        (&s.title, &s.artist, &s.album, s.seconds, s.id.as_deref())
    }

    fn first_match(&self) -> Option<First> {
        if self.delivery == Delivery::Unsent
            && let State::Check(offers) = &self.state
            && !offers.is_empty()
        {
            return Some(self.first.unwrap_or(First::Other));
        }
        None
    }

    fn classify(&mut self, shared: &mut Option<First>) {
        let state = match &self.state {
            State::LeftOut(was) => was.as_ref(),
            state => state,
        };
        if let State::Check(offers) = state {
            self.first = Some(*shared.get_or_insert_with(|| first(&self.song, offers)));
        }
    }

    pub fn added(&self) -> bool {
        self.delivery == Delivery::Sent { confirmed: true }
    }

    pub fn unconfirmed(&self) -> bool {
        self.delivery == Delivery::Sent { confirmed: false }
    }

    /// The song that goes into the playlist.
    pub fn track(&self) -> Option<&Track> {
        match &self.state {
            State::Sure(offer) => Some(&offer.track),
            State::Chosen { at, offers } => offers.get(*at).map(|offer| &offer.track),
            _ => None,
        }
    }

    pub fn offers(&self) -> &[Offer] {
        self.state.offers()
    }

    /// Which of the offers it is.
    pub fn one(&self) -> Option<usize> {
        match self.state {
            State::Sure(_) => Some(0),
            State::Chosen { at, .. } => Some(at),
            _ => None,
        }
    }

    /// The file named the song itself and nobody asked here whether it is still there.
    pub fn unasked(&self) -> bool {
        self.exact() && !self.named
    }

    /// The file named the song itself, not a name to look for.
    fn exact(&self) -> bool {
        self.song.id.is_some()
    }

    /// Asked for once, however it is answered.
    fn wants_name(&self) -> bool {
        let nameless = |track: &Track| track.title.is_empty();
        self.exact() && !self.named && self.track().is_some_and(nameless)
    }
}

/// Only the last press on the open page. The usual case moves the same
/// offers back and forth without keeping a second copy of the tracks.
#[derive(Default)]
pub struct FirstChoice {
    rows: HashMap<usize, (Option<First>, Option<Vec<Offer>>)>,
}

impl FirstChoice {
    pub fn places(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        self.rows.keys().copied()
    }

    /// Even choosing the very same answer by hand supersedes this press.
    pub fn edited(&mut self, places: &[usize]) {
        for at in places {
            self.rows.remove(at);
        }
    }

    pub fn undo(self, wish: &mut Wish) -> usize {
        let mut count = 0;
        for (at, (why, old)) in self.rows {
            if let Some(item) = wish.songs.get_mut(at)
                && item.delivery == Delivery::Unsent
                && let State::Chosen { at: 0, offers } = &mut item.state
            {
                item.state = State::Check(old.unwrap_or_else(|| std::mem::take(offers)));
                item.first = why;
                count += 1;
            }
        }
        count
    }
}

/// How the songs of one playlist stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub all: usize,
    pub waits: usize,
    /// Have a song that goes in.
    pub ready: usize,
    pub check: usize,
    pub missing: usize,
    /// Had no answer from the service.
    pub failed: usize,
    /// Ready for a write, excluding songs whose delivery is uncertain.
    pub new: usize,
    pub uncertain: usize,
}

/// A playlist that is being written, or was, in the account of its `Job`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Writing {
    /// Only a create reply can supply this ID.
    pub id: Option<PlaylistId>,
    pub privacy: PlaylistPrivacy,
    pub status: Status,
    /// Number of rows at the last successful count, including unnamed songs.
    #[serde(default)]
    pub measured: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Adding,
    Refused,
    VisibilityChanged,
    Checking,
    Checked,
    Short,
}

/// One playlist of the file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wish {
    pub name: String,
    pub songs: Vec<Item>,
    #[serde(default)]
    pub writing: Option<Writing>,
    /// The playlist was deleted here. Only a new request can replace it.
    #[serde(default)]
    pub deleted: bool,
    /// Makes itself once its songs are found, as the one before it was made.
    #[serde(default)]
    pub follows: Option<(PlaylistPrivacy, bool)>,
}

impl Wish {
    pub fn counts(&self) -> Counts {
        let mut counts = Counts {
            all: self.songs.len(),
            ..Counts::default()
        };
        for item in &self.songs {
            match item.state {
                State::Waits => counts.waits += 1,
                State::Sure(_) | State::Chosen { .. } => {
                    counts.ready += 1;
                    counts.new += usize::from(item.delivery == Delivery::Unsent);
                    counts.uncertain += usize::from(item.unconfirmed());
                }
                State::Check(_) => counts.check += 1,
                State::Missing => counts.missing += 1,
                State::Failed => counts.failed += 1,
                State::LeftOut(_) => {}
            }
        }
        counts
    }

    /// The file has the songs themselves, not names to look for, so there is nothing to check.
    pub fn exact(&self) -> bool {
        self.songs.iter().all(Item::exact)
    }

    /// Some of them are only known from the file.
    pub fn unasked(&self) -> bool {
        self.songs.iter().any(Item::unasked)
    }

    /// What is still to be searched, each song once however often the file has it. Whatever
    /// the search says of one, `found` or `failed`, it isn't here again by itself.
    pub fn waiting(&self) -> Vec<(usize, Song)> {
        let mut seen = HashSet::new();
        let mut waiting = Vec::new();
        for (at, item) in self.songs.iter().enumerate() {
            if (item.state == State::Waits || item.wants_name()) && seen.insert(&item.song) {
                waiting.push((at, item.song.clone()));
            }
        }
        waiting
    }

    /// The answer for the song at `at`, and for every other one that is the same.
    pub fn found(&mut self, at: usize, found: &Found) {
        let mut reason = None;
        for at in self.same(at) {
            let item = &mut self.songs[at];
            item.named = true;
            if item.delivery == Delivery::Unsent
                || matches!(found, Found::Sure(t) if item.track().is_some_and(|old| t.id == old.id))
            {
                let waiting = match &item.state {
                    State::LeftOut(was) => matches!(**was, State::Waits),
                    state => matches!(state, State::Waits),
                };
                item.state.found(&item.song, found);
                if waiting && matches!(found, Found::Doubtful(_)) {
                    item.classify(&mut reason);
                }
            }
        }
    }

    /// The service had no answer for the song at `at`, as often as it was asked.
    pub fn failed(&mut self, at: usize) {
        for at in self.same(at) {
            let item = &mut self.songs[at];
            item.named = true;
            if item.state == State::Waits {
                item.state = State::Failed;
            }
        }
    }

    fn same(&self, at: usize) -> Vec<usize> {
        let Some(song) = self.songs.get(at).map(|item| &item.song) else {
            return Vec::new();
        };
        let all = self.songs.iter().enumerate();
        all.filter(|(_, item)| item.song == *song)
            .map(|(at, _)| at)
            .collect()
    }

    /// An uncertain song can be chosen again only after the final count.
    pub fn fixed(&self, at: usize) -> bool {
        self.songs.get(at).is_none_or(|item| {
            item.delivery != Delivery::Unsent
                && !(item.unconfirmed() && self.status() == Some(Status::Short))
        })
    }

    /// The row being edited and any unanswered copies of the same file line.
    /// An ISRC helps the search, but only a direct link identifies a recording.
    fn answering(&self, at: usize) -> Vec<usize> {
        if self.fixed(at) {
            return Vec::new();
        }
        let line = self.songs[at].line();
        let mut rows = vec![at];
        for (i, item) in self.songs.iter().enumerate() {
            if i != at
                && item.delivery == Delivery::Unsent
                && matches!(
                    item.state,
                    State::Waits | State::Check(_) | State::Missing | State::Failed
                )
                && item.line() == line
            {
                rows.push(i);
            }
        }
        rows
    }

    /// Keep the offers that were shown, including a person's own search. Return the
    /// places to save, in the same journal edit.
    pub fn choose(&mut self, at: usize, offers: Vec<Offer>, one: usize) -> Vec<usize> {
        if one >= offers.len() {
            return Vec::new();
        }
        let rows = self.answering(at);
        if let Some((&first, rest)) = rows.split_first() {
            let answer = State::Chosen {
                at: one,
                offers: offers.into_iter().map(slim).collect(),
            };
            for &i in rest {
                self.songs[i].state = answer.clone();
                self.songs[i].first = None;
            }
            self.songs[first].delivery = Delivery::Unsent;
            self.songs[first].state = answer;
            self.songs[first].first = None;
        }
        rows
    }

    pub fn leave_out(&mut self, at: usize) -> Vec<usize> {
        if self
            .songs
            .get(at)
            .is_some_and(|item| matches!(item.state, State::LeftOut(_)))
        {
            return Vec::new();
        }
        let rows = self.answering(at);
        for &at in &rows {
            let item = &mut self.songs[at];
            item.delivery = Delivery::Unsent;
            let was = std::mem::replace(&mut item.state, State::Waits);
            item.state = State::LeftOut(Box::new(was));
        }
        rows
    }

    pub fn put_back(&mut self, at: usize) {
        if let Some(item) = self.songs.get_mut(at)
            && let State::LeftOut(was) = &mut item.state
        {
            item.state = std::mem::replace(was, State::Waits);
        }
    }

    /// Takes the first answer of every song that nobody checked.
    pub fn take_first(&mut self) {
        self.choose_first(false);
    }

    /// One search normally serves all copies. A different ISRC can have
    /// caused another search. If those disagree, keep the whole group open
    /// for the careful choice. The explicit all choice uses the first copy.
    fn first_rows(&self) -> Vec<(usize, usize, First)> {
        let mut lines = HashMap::new();
        let mut rows = Vec::new();
        for (at, item) in self.songs.iter().enumerate() {
            let Some(why) = item.first_match() else {
                continue;
            };
            let (source, reason) = lines.entry(item.line()).or_insert((at, why));
            if *reason != why
                || self.songs[*source].offers()[0].track.id != item.offers()[0].track.id
            {
                *reason = First::Other;
            }
            rows.push((at, *source, why));
        }
        for (at, _, why) in &mut rows {
            *why = lines[&self.songs[*at].line()].1;
        }
        rows
    }

    pub fn first_matches(&self) -> impl Iterator<Item = First> {
        self.first_matches_by_row().map(|(_, why)| why)
    }

    /// Includes the verdict shared by copies of the same file line.
    pub fn first_matches_by_row(&self) -> impl Iterator<Item = (usize, First)> {
        self.first_rows().into_iter().map(|(at, _, why)| (at, why))
    }

    pub fn choose_first(&mut self, careful: bool) -> FirstChoice {
        let mut choice = FirstChoice::default();
        for (at, source, why) in self.first_rows() {
            if careful && why != First::NoLength {
                continue;
            }
            let (before, rest) = self.songs.split_at_mut(at);
            let item = &mut rest[0];
            let State::Check(offers) = &mut item.state else {
                continue;
            };
            let different =
                at != source && before[source].offers()[0].track.id != offers[0].track.id;
            let old =
                different.then(|| std::mem::replace(offers, before[source].offers().to_vec()));
            item.state = State::Chosen {
                at: 0,
                offers: std::mem::take(offers),
            };
            choice.rows.insert(at, (item.first.take(), old));
        }
        choice
    }

    /// Those of `which` that weren't found, or that had no answer, wait again.
    pub fn search_again(&mut self, which: impl Fn(usize, &State) -> bool) {
        for (at, item) in self.songs.iter_mut().enumerate() {
            if matches!(item.state, State::Missing | State::Failed) && which(at, &item.state) {
                (item.state, item.named) = (State::Waits, false);
            }
        }
    }

    /// The playlist is about to be made, with every song that is ready and has room in it. It
    /// doesn't make itself any more, also when it is taken back.
    pub fn begin(&mut self, name: String, privacy: PlaylistPrivacy) {
        self.name = name;
        self.deleted = false;
        self.follows = None;
        self.writing = Some(Writing {
            id: None,
            privacy,
            status: Status::Adding,
            measured: None,
        });
    }

    /// A copy follows the same steps without a file or a search.
    pub fn copy(new: &New) -> Self {
        let songs = new
            .songs
            .iter()
            .map(|id| {
                item(Song {
                    id: Some(id.0.clone()),
                    ..Song::default()
                })
            })
            .collect();
        let mut wish = Self {
            name: String::new(),
            songs,
            writing: None,
            deleted: false,
            follows: None,
        };
        wish.begin(new.name.clone(), new.privacy);
        wish
    }

    pub fn sent(&self) -> usize {
        self.songs
            .iter()
            .filter(|item| matches!(item.delivery, Delivery::Sent { .. }))
            .count()
    }

    pub fn pending(&self) -> bool {
        self.songs
            .iter()
            .any(|item| item.delivery == Delivery::Pending)
    }

    pub fn room(&self) -> usize {
        MOST.saturating_sub(self.sent())
    }

    pub fn status(&self) -> Option<Status> {
        self.writing.as_ref().map(|w| w.status)
    }

    /// After the final read, how many songs are still unresolved.
    pub fn lacks(&self) -> Option<usize> {
        match self.status()? {
            Status::Checked => Some(0),
            Status::Short => {
                let counts = self.counts();
                Some(counts.new.min(self.room()) + counts.uncertain)
            }
            _ => None,
        }
    }

    pub fn unseen(&self) -> bool {
        self.status() == Some(Status::Checking)
    }

    pub fn unmade(&mut self) {
        self.writing = None;
        for item in &mut self.songs {
            item.delivery = Delivery::Unsent;
        }
    }

    pub fn playlist(&self) -> Option<&PlaylistId> {
        self.writing.as_ref()?.id.as_ref()
    }
}

/// Without what only a row of the library needs.
fn slim(mut offer: Offer) -> Offer {
    offer.track.library = None;
    offer.track.counterpart = None;
    offer.track.like = LikeStatus::Indifferent;
    offer.track.like_known = false;
    offer
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    version: u32,
    /// Also the name of its file.
    pub id: u64,
    /// The name of the file it came from.
    pub file: String,
    /// Whose it is, as `Source::whose` says it: what was made is in that account, and only
    /// there it goes on. None until it was first asked.
    #[serde(default)]
    pub owner: Option<String>,
    /// What the file has besides.
    #[serde(default)]
    pub left_out: LeftOut,
    /// In the order of the file. At least one.
    pub lists: Vec<Wish>,
    /// The number of its last whole writing. What changed since is in the file of that number.
    #[serde(default)]
    saves: u64,
}

/// What is to be written of an import. A search of hours would write all of it again and
/// again, so what only a few songs changed goes behind the last whole writing.
pub enum Save {
    Whole(Box<Job>),
    Parts {
        id: u64,
        saves: u64,
        parts: Vec<Part>,
    },
}

/// One line of the file beside.
#[derive(Serialize, Deserialize)]
pub enum Part {
    /// Its playlist and its place.
    Song(usize, usize, Box<Item>),
    List(usize, Wish),
}

/// Up to this it isn't worth writing all of it.
const BESIDE: u64 = 1024 * 1024;

impl Save {
    /// Returns whether the next one had better be whole: a lot is beside it.
    pub fn write(&self, config: &Path) -> std::io::Result<bool> {
        match self {
            Self::Whole(job) => {
                // Prepare a fresh journal before publishing its generation. Until the
                // rename succeeds the old base still needs every line of its own.
                let path = Job::path(job.id, config);
                if featherplay_store::is_held(&path) {
                    return Err(ErrorKind::WouldBlock.into());
                }
                fs::create_dir_all(config.join(FOLDER))?;
                let beside = Job::beside(job.id, job.saves, config);
                File::create_new(&beside)?;
                if let Err(e) = featherplay_store::write_json(&path, &**job) {
                    _ = fs::remove_file(beside);
                    return Err(e);
                }
                Job::drop_beside(job.id, Some(job.saves), config);
                Ok(false)
            }
            Self::Parts { id, saves, parts } => {
                let mut lines = Vec::new();
                for part in parts {
                    serde_json::to_writer(&mut lines, part)?;
                    lines.push(b'\n');
                }
                // It is there once the whole one is.
                let beside = Job::beside(*id, *saves, config);
                let mut file = std::fs::OpenOptions::new().append(true).open(beside)?;
                let before = file.metadata()?.len();
                if let Err(e) = file.write_all(&lines).and_then(|()| file.sync_data()) {
                    // Half a line would hide whatever comes after it.
                    _ = file.set_len(before);
                    return Err(e);
                }
                let whole = std::fs::metadata(Job::path(*id, config))?.len();
                Ok(before + lines.len() as u64 > BESIDE.max(2 * whole))
            }
        }
    }
}

/// The imports that a start couldn't open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Missing {
    /// Another program had the file. The next start tries again.
    pub later: usize,
    /// Damaged, and put aside.
    pub aside: usize,
}

impl Job {
    /// Of the playlists of `import`, those at `chosen`.
    pub fn new(id: u64, file: &str, import: Import, chosen: impl Fn(usize) -> bool) -> Self {
        let lists = import.lists.into_iter().enumerate();
        let lists = lists.filter(|(at, _)| chosen(*at)).map(|(_, list)| Wish {
            name: list.name,
            songs: list.songs.into_iter().map(item).collect(),
            writing: None,
            deleted: false,
            follows: None,
        });
        Self {
            version: VERSION,
            id,
            file: file.to_owned(),
            owner: None,
            left_out: import.left_out,
            lists: lists.collect(),
            saves: 0,
        }
    }

    /// Nothing is left to do in any of its playlists.
    pub fn finished(&self) -> bool {
        self.lists.iter().all(|list| {
            let counts = list.counts();
            let open = counts.waits + counts.check + counts.missing + counts.failed + counts.new;
            list.lacks() == Some(0) && open == 0
        })
    }

    fn path(id: u64, config: &Path) -> PathBuf {
        config.join(FOLDER).join(format!("{id}.json"))
    }

    /// What was written since the whole one with this number.
    fn beside(id: u64, saves: u64, config: &Path) -> PathBuf {
        config.join(FOLDER).join(format!("{id}.{saves}.more"))
    }

    fn drop_beside(id: u64, but: Option<u64>, config: &Path) {
        let Ok(folder) = std::fs::read_dir(config.join(FOLDER)) else {
            return;
        };
        for file in folder.flatten() {
            let name = file.file_name();
            let saves = name.to_str().and_then(|name| {
                let saves = name
                    .strip_prefix(&format!("{id}."))?
                    .strip_suffix(".more")?;
                saves.parse::<u64>().ok()
            });
            if saves.is_some()
                && saves != but
                && let Err(e) = featherplay_store::remove_file(&file.path())
            {
                log!("import: an old part of it stays: {e}");
            }
        }
    }

    /// All of it.
    pub fn whole(&mut self) -> Save {
        self.saves += 1;
        Save::Whole(Box::new(self.clone()))
    }

    /// The songs at these places of one playlist, with every other one that is the same.
    pub fn songs(&mut self, list: usize, places: &[usize]) -> Save {
        let mut parts = Vec::new();
        if let Some(wish) = self.lists.get(list) {
            // A single choice may already name thousands of copies. Walk the
            // playlist once, whether we got one place per search or every copy.
            let songs: HashSet<_> = places
                .iter()
                .filter_map(|&at| wish.songs.get(at).map(|item| &item.song))
                .collect();
            for (at, item) in wish.songs.iter().enumerate() {
                if songs.contains(&item.song) {
                    parts.push(Part::Song(list, at, Box::new(item.clone())));
                }
            }
        }
        self.parts(parts)
    }

    /// One playlist, with how far it is written.
    pub fn list(&mut self, list: usize) -> Save {
        let part = self.lists.get(list).cloned();
        self.parts(
            part.map(|wish| Part::List(list, wish))
                .into_iter()
                .collect(),
        )
    }

    /// Beside the whole one, if there is one.
    fn parts(&mut self, parts: Vec<Part>) -> Save {
        if self.saves == 0 {
            return self.whole();
        }
        Save::Parts {
            id: self.id,
            saves: self.saves,
            parts,
        }
    }

    /// Changes nothing on the disk unless every record that should be there is good.
    fn load(id: u64, config: &Path) -> io::Result<Self> {
        let invalid = || io::Error::from(ErrorKind::InvalidData);
        #[derive(Deserialize)]
        struct Header {
            version: u64,
        }
        let bytes = fs::read(Self::path(id, config))?;
        if serde_json::from_slice::<Header>(&bytes)?.version > u64::from(VERSION) {
            return Err(ErrorKind::Unsupported.into());
        }
        let mut job: Self = serde_json::from_slice(&bytes)?;
        if job.version != VERSION || job.id != id || id == u64::MAX || job.saves == u64::MAX {
            return Err(invalid());
        }
        let beside = Self::beside(id, job.saves, config);
        let bytes = match fs::read(&beside) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                job.check()?;
                File::create_new(beside)?;
                return Ok(job);
            }
            Err(e) => return Err(e),
        };
        let mut whole = 0;
        for line in bytes.split_inclusive(|byte| *byte == b'\n') {
            let part = match serde_json::from_slice(line) {
                Ok(part) => part,
                Err(e) if e.is_eof() && !line.ends_with(b"\n") => break,
                Err(e) => return Err(e.into()),
            };
            match part {
                Part::Song(list, at, item) => {
                    let wish = job.lists.get_mut(list).ok_or_else(invalid)?;
                    *wish.songs.get_mut(at).ok_or_else(invalid)? = *item;
                }
                Part::List(list, wish) => *job.lists.get_mut(list).ok_or_else(invalid)? = wish,
            }
            whole += line.len();
        }
        job.check()?;
        if whole < bytes.len() {
            File::options()
                .write(true)
                .open(beside)?
                .set_len(whole as u64)?;
        } else if !bytes.is_empty() && !bytes.ends_with(b"\n") {
            // A whole record whose newline alone was lost.
            File::options()
                .append(true)
                .open(beside)?
                .write_all(b"\n")?;
        }
        // What a save that never got through, or one that was replaced, left behind.
        Self::drop_beside(id, Some(job.saves), config);
        Ok(job)
    }

    fn check(&mut self) -> io::Result<()> {
        let valid = |list: &Wish| {
            if list.songs.is_empty() {
                return false;
            }
            let pending = list
                .songs
                .iter()
                .filter(|i| i.delivery == Delivery::Pending)
                .count();
            let sent = list.sent();
            if list
                .songs
                .iter()
                .any(|i| i.delivery != Delivery::Unsent && i.track().is_none())
            {
                return false;
            }
            let Some(w) = &list.writing else {
                return sent + pending == 0;
            };
            match &w.id {
                None => sent == 0 && pending <= CREATE && w.status == Status::Adding,
                Some(id) => {
                    !id.0.trim().is_empty()
                        && sent + pending <= MOST
                        && pending <= ADD
                        && (pending == 0
                            || matches!(w.status, Status::Adding | Status::VisibilityChanged))
                }
            }
        };
        if self.lists.is_empty() || !self.lists.iter().all(valid) {
            return Err(ErrorKind::InvalidData.into());
        }
        for item in self.lists.iter_mut().flat_map(|list| &mut list.songs) {
            item.classify(&mut None);
        }
        Ok(())
    }

    pub fn remove(id: u64, config: &Path) -> io::Result<()> {
        match fs::remove_file(Self::path(id, config)) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        Self::drop_beside(id, None, config);
        Ok(())
    }

    /// A partial clear must leave every surviving base with its journal.
    pub fn remove_all(config: &Path) -> io::Result<()> {
        let path = config.join(FOLDER);
        let folder = match fs::read_dir(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            other => other?,
        };
        for file in folder {
            let file = file?.path();
            if file.extension().is_some_and(|ext| ext == "json") {
                fs::remove_file(file)?;
            }
        }
        fs::remove_dir_all(path)
    }

    /// The newest first, and how many are missing from them.
    pub fn load_all(config: &Path) -> (Vec<Self>, Missing) {
        let mut jobs = Vec::new();
        let mut bad = Missing::default();
        let folder = match fs::read_dir(config.join(FOLDER)) {
            Ok(folder) => folder,
            Err(e) => {
                bad.later = usize::from(e.kind() != ErrorKind::NotFound);
                return (jobs, bad);
            }
        };
        let mut bases = HashSet::new();
        let mut journals = Vec::new();
        let mut complete = true;
        for file in folder {
            let Ok(file) = file else {
                complete = false;
                bad.later += 1;
                continue;
            };
            let name = file.file_name();
            let Some((id, suffix)) = name.to_str().and_then(|n| n.split_once('.')) else {
                continue;
            };
            let Ok(id) = id.parse::<u64>() else { continue };
            if suffix == "json" || suffix.starts_with("json.broken-") {
                bases.insert(id);
            }
            if suffix
                .strip_suffix(".more")
                .is_some_and(|n| n.parse::<u64>().is_ok())
            {
                journals.push((id, file.path()));
            }
            if suffix != "json" {
                continue;
            }
            match Self::load(id, config) {
                Ok(job) => jobs.push(job),
                // A newer version made it and will find it as it was.
                Err(e) if e.kind() == ErrorKind::Unsupported => {}
                // Its songs stay beside it, so nothing that was in it is lost.
                Err(e)
                    if matches!(e.kind(), ErrorKind::InvalidData | ErrorKind::UnexpectedEof)
                        && featherplay_store::set_aside(&file.path(), "damaged").is_some() =>
                {
                    bad.aside += 1;
                }
                Err(_) => bad.later += 1,
            }
        }
        // A held or damaged base still owns its journal. An incomplete listing
        // can't tell us which imports were removed.
        if complete {
            for (id, path) in journals {
                if !bases.contains(&id) {
                    _ = featherplay_store::remove_file(&path);
                }
            }
        }
        jobs.sort_unstable_by_key(|job| std::cmp::Reverse(job.id));
        (jobs, bad)
    }
}

fn item(song: Song) -> Item {
    let state = match &song.id {
        None => State::Waits,
        Some(id) => State::Sure(Offer::from(Track {
            id: TrackId(id.clone()),
            title: song.title.clone(),
            artists: Vec::new(),
            album: None,
            duration: song
                .seconds
                .map(|s| std::time::Duration::from_secs(s.into())),
            video_type: VideoType::Song,
            thumbnail: None,
            like: LikeStatus::Indifferent,
            like_known: false,
            episode: None,
            counterpart: None,
            library: None,
            explicit: false,
        })),
    };
    Item {
        song,
        state,
        delivery: Delivery::Unsent,
        named: false,
        first: None,
    }
}
