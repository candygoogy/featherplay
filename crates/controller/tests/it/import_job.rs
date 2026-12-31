//! An import while it lasts: the search for its songs, what a person answers, and its file.
use std::sync::Mutex;
use std::time::Duration;

use featherplay_controller::playlist_import::*;
use featherplay_controller::playlist_write::{Account, Halt, Listed, New, check, write};
use featherplay_core::model::{ArtistRef, LikeStatus, PlaylistId, Track, TrackId, VideoType};
use featherplay_ytm::{ApiError, PlaylistPrivacy};
use tokio::time::Instant;

const ASIDE: Missing = Missing { later: 0, aside: 1 };

fn track(title: &str, seconds: u64) -> Track {
    Track {
        id: TrackId(format!("{title}-{seconds}")),
        title: title.into(),
        artists: vec![ArtistRef {
            id: None,
            name: "Ana".into(),
        }],
        album: None,
        duration: Some(Duration::from_secs(seconds)),
        video_type: VideoType::Song,
        thumbnail: None,
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        library: None,
        explicit: false,
    }
}

fn song(title: &str) -> Song {
    Song {
        title: title.into(),
        artist: "Ana".into(),
        seconds: Some(200),
        ..Song::default()
    }
}

fn job(titles: &str) -> Job {
    let lists = vec![List {
        name: "Mixed".into(),
        songs: titles.split(' ').map(song).collect(),
    }];
    let import = Import {
        lists,
        left_out: LeftOut::default(),
        sides_guessed: false,
        artists: Vec::new(),
    };
    Job::new(7, "mixed.csv", import, |_| true)
}

/// "gone" is nowhere, "near" has another length, "bad" never has an answer, and "hangs" lets
/// one wait for it. The first calls answer with `fails`.
#[derive(Default)]
struct Shop {
    fails: Mutex<Vec<ApiError>>,
    asked: Mutex<Vec<(String, Instant)>>,
}

impl Shop {
    fn answer(&self, words: &str, video: bool) -> Result<Vec<Track>, ApiError> {
        let mut asked = self.asked.lock().unwrap();
        asked.push((words.to_owned(), Instant::now()));
        let mut fails = self.fails.lock().unwrap();
        if !fails.is_empty() {
            return Err(fails.remove(0));
        }
        let title = words.split(' ').next().unwrap();
        if title.starts_with("bad") {
            return Err(ApiError::Parse("a broken answer".into()));
        }
        Ok(match title {
            "station" | "mixed" => {
                let mut live = track("station", 0);
                live.video_type = VideoType::Live;
                live.duration = None;
                let mut rows = vec![live];
                if video && title == "mixed" {
                    rows.push(track("mixed", 200));
                }
                rows
            }
            _ if video => Vec::new(),
            "gone" => Vec::new(),
            "near" => vec![track(title, 260), track(title, 100)],
            _ => vec![track(title, 200)],
        })
    }
}

#[tokio::test(start_paused = true)]
async fn live_import_results_never_displace_or_travel_with_a_song_choice() {
    let shop = Shop::default();
    let home = crate::test_home("live-import");
    let mut job = job("station mixed");
    let wish = &mut job.lists[0];
    assert!(searched(&shop, wish).await);
    assert_eq!(wish.songs[0].state, State::Missing);
    assert!(by_hand(&shop, "station").await.unwrap().is_empty());
    let offers = by_hand(&shop, "mixed").await.unwrap();
    assert_eq!(offers, [Offer::from(track("mixed", 200))]);
    assert_eq!(wish.songs[1].offers().len(), 1);
    assert_eq!(wish.songs[1].offers()[0].track.id.0, "mixed-200");
    let direct = Song {
        id: Some("station".into()),
        ..Song::default()
    };
    search(&shop, vec![(0, direct)], |step| {
        assert_eq!(step, Step::Found(0, Found::Missing))
    })
    .await
    .unwrap();

    job.whole().write(&home).unwrap();
    let changed = job.lists[0].choose(1, offers, 0);
    job.songs(0, &changed).write(&home).unwrap();
    let (jobs, bad) = Job::load_all(&home);
    assert_eq!(bad.aside, 0);
    assert_eq!(jobs[0].lists[0].songs[1].track().unwrap().id.0, "mixed-200");
}

/// As the client says it, without a connection and also when no answer comes.
fn unsent() -> ApiError {
    ApiError::Network("error sending request for url (https://example.org/)".into())
}

impl Catalogue for Shop {
    async fn songs(&self, words: &str) -> Result<Vec<Track>, ApiError> {
        if words.starts_with("hangs") {
            tokio::time::sleep(Duration::from_secs(20)).await;
            return Err(unsent());
        }
        self.answer(words, false)
    }
    async fn videos(&self, words: &str) -> Result<Vec<Track>, ApiError> {
        self.answer(words, true)
    }
    async fn track(&self, id: &TrackId) -> Result<Option<Track>, ApiError> {
        let mut found = self.answer(&id.0, false)?;
        Ok(found.pop().filter(|_| id.0 != "nameless"))
    }
}

#[tokio::test(start_paused = true)]
async fn it_asks_slowly_waits_when_told_and_ends_without_the_service() {
    let shop = Shop::default();
    let busy = || ApiError::Network("API error code 429".into());
    shop.fails.lock().unwrap().extend([busy(), busy()]);
    let mut job = job("one two one gone");
    let mut steps = Vec::new();
    let waiting = job.lists[0].waiting();
    let each = |step| steps.push(step);
    search(&shop, waiting.clone(), each).await.unwrap();
    // A song that is there twice is asked for once.
    let words: Vec<_> = shop
        .asked
        .lock()
        .unwrap()
        .iter()
        .map(|a| a.0.clone())
        .collect();
    assert_eq!(
        words,
        [
            "one Ana", "one Ana", "one Ana", "two Ana", "gone Ana", "gone Ana"
        ]
    );
    let times: Vec<_> = shop.asked.lock().unwrap().iter().map(|a| a.1).collect();
    let gaps: Vec<_> = times.windows(2).map(|t| t[1] - t[0]).collect();
    assert!(gaps[..2].iter().all(|gap| *gap >= REST), "{gaps:?}");
    assert!(gaps[2..].iter().all(|gap| *gap >= PACE), "{gaps:?}");
    assert_eq!(
        steps[..4],
        [
            Step::Rests(REST),
            Step::GoesOn,
            Step::Rests(REST),
            Step::GoesOn
        ]
    );
    for step in steps {
        if let Step::Found(at, found) = step {
            job.lists[0].found(at, &found);
        }
    }
    let counts = job.lists[0].counts();
    assert_eq!((counts.ready, counts.missing, counts.waits), (3, 1, 0));
}

/// What the search says of the songs that wait, in the order it says it.
async fn searched(shop: &Shop, wish: &mut Wish) -> bool {
    let mut steps = Vec::new();
    let end = search(shop, wish.waiting(), |step| steps.push(step)).await;
    for step in steps {
        match step {
            Step::Found(at, found) => wish.found(at, &found),
            Step::Failed(at) => wish.failed(at),
            _ => {}
        }
    }
    end.is_ok()
}

/// One song without an answer keeps no other one waiting. Only several different ones in a
/// row say that the service can't be reached, and then the others still wait.
#[tokio::test(start_paused = true)]
async fn a_song_without_an_answer_does_not_stop_the_others() {
    let shop = Shop::default();
    let mut job = job("one bad two bad2 bad3 three");
    let wish = &mut job.lists[0];
    assert!(searched(&shop, wish).await);
    let counts = wish.counts();
    assert_eq!((counts.ready, counts.failed, counts.waits), (3, 3, 0));
    let tries = |shop: &Shop| {
        let asked = shop.asked.lock().unwrap();
        asked.iter().filter(|(words, _)| words == "bad Ana").count()
    };
    assert_eq!(tries(&shop), 3);
    assert!(wish.waiting().is_empty());
    // It is asked for again when a person says so.
    wish.search_again(|at, _| at == 1);
    assert_eq!(wish.waiting().len(), 1);
    assert!(searched(&shop, wish).await);
    assert_eq!((tries(&shop), wish.counts().failed), (6, 3));

    let mut job = self::job("one bad bad2 bad3 two three");
    let wish = &mut job.lists[0];
    assert!(!searched(&shop, wish).await);
    let counts = wish.counts();
    assert_eq!((counts.ready, counts.failed, counts.waits), (1, 3, 2));
}

/// It is said at the first request, no song is given up for it, however long it lasts, and
/// nobody has to press anything. An answer that never comes is no missing connection.
#[tokio::test(start_paused = true)]
async fn without_a_connection_the_search_waits_and_goes_on_by_itself() {
    let shop = Shop::default();
    *shop.fails.lock().unwrap() = vec![unsent(); 40];
    let mut steps = Vec::new();
    let start = Instant::now();
    let waiting = job("bad two hangs").lists[0].waiting();
    let each = |step| steps.push((step, start.elapsed()));
    search(&shop, waiting, each).await.unwrap();
    let (steps, times): (Vec<_>, Vec<_>) = steps.into_iter().unzip();
    let two = Found::Sure(track("two", 200));
    assert_eq!(
        steps,
        [
            Step::Offline,
            Step::GoesOn,
            Step::Failed(0),
            Step::Found(1, two),
            Step::Failed(2)
        ]
    );
    assert_eq!(times[0], Duration::ZERO);
    // About once a minute.
    assert!(times[1] > Duration::from_secs(35 * 60), "{times:?}");
    // The song had its own three tries after that.
    assert_eq!(shop.asked.lock().unwrap().len(), 40 + 3 + 1);
}

/// Whatever the answer is, also one that a person gave by hand, none is asked for again.
#[tokio::test(start_paused = true)]
async fn a_song_of_the_file_itself_is_asked_for_once() {
    let shop = Shop::default();
    let songs = ["one", "nameless", "bad", "two"].map(|id| Song {
        id: Some(id.into()),
        ..Song::default()
    });
    let lists = vec![List {
        name: "Mine".into(),
        songs: songs.into(),
    }];
    let import = Import {
        lists,
        left_out: LeftOut::default(),
        sides_guessed: false,
        artists: Vec::new(),
    };
    let mut job = Job::new(8, "mine.csv", import, |_| true);
    let wish = &mut job.lists[0];
    let mut named = track("two", 0);
    (named.id, named.title) = (TrackId("two".into()), String::new());
    wish.choose(3, vec![named.into()], 0);
    assert_eq!(wish.waiting().len(), 4);
    assert!(searched(&shop, wish).await);
    assert!(wish.waiting().is_empty());
    let counts = wish.counts();
    // Without a name it can still go in.
    assert_eq!((counts.ready, counts.missing, counts.failed), (3, 1, 0));
}

/// Takes everything but the song called "near-260", without a word.
#[derive(Default)]
struct Library {
    has: Mutex<Vec<TrackId>>,
    /// It takes what is added, and answers neither that nor who reads it.
    mute: Mutex<bool>,
}

impl Library {
    fn put(&self, songs: &[TrackId]) -> usize {
        let songs = songs.iter().filter(|song| song.0 != "near-260");
        let mut there = self.has.lock().unwrap();
        let before = there.len();
        there.extend(songs.cloned());
        there.len() - before
    }

    fn answer<T>(&self, answer: T) -> Result<T, ApiError> {
        match *self.mute.lock().unwrap() {
            true => Err(unsent()),
            false => Ok(answer),
        }
    }

    /// Makes the playlist of `wish`, or goes on with it, as the app does.
    async fn write(&self, wish: &mut Wish) -> Result<(), Halt> {
        let rest = write(self, wish, |_| ()).await;
        if rest.is_ok() {
            _ = check(self, wish).await;
        }
        rest
    }
}

impl Account for Library {
    fn may(&self) -> bool {
        true
    }
    async fn create(&self, new: &New) -> Result<PlaylistId, ApiError> {
        self.put(&new.songs);
        Ok(PlaylistId("PL1".into()))
    }
    async fn append(&self, _: &PlaylistId, songs: &[TrackId]) -> Result<usize, ApiError> {
        let came = self.put(songs);
        self.answer(came)
    }
    async fn songs(&self, _: &PlaylistId) -> Result<Listed, ApiError> {
        let songs = self.has.lock().unwrap().clone();
        self.answer(Listed(
            songs.into_iter().map(Some).collect(),
            Some(PlaylistPrivacy::Private),
        ))
    }
}

/// The answer to a create is about the playlist and not about its songs: until it was read,
/// none is in it, the import isn't finished, and that is so after a restart.
#[tokio::test(start_paused = true)]
async fn a_new_playlist_has_no_song_until_it_was_read() {
    let home = crate::test_home("import-unread");
    let shop = Shop::default();
    let mut job = job("one near two");
    let wish = &mut job.lists[0];
    assert!(searched(&shop, wish).await);
    wish.take_first();
    wish.begin("Mixed".into(), PlaylistPrivacy::Private);
    let library = Library::default();
    *library.mute.lock().unwrap() = true;
    library.write(wish).await.unwrap();
    job.whole().write(&home).unwrap();

    let mut job = Job::load_all(&home).0.remove(0);
    let wish = &mut job.lists[0];
    assert!(wish.unseen() && wish.songs.iter().all(|song| !song.added()));
    *library.mute.lock().unwrap() = false;
    assert_eq!(check(&library, wish).await, Ok(2));
    let added: Vec<_> = wish.songs.iter().map(Item::added).collect();
    assert_eq!((added, wish.lacks()), (vec![true, false, true], Some(1)));
    assert!(!job.finished());
}

#[test]
fn only_a_gap_in_the_file_qualifies_for_the_careful_choice() {
    let classify = |name: &str, track: Track| {
        let mut job = job("a");
        let wish = &mut job.lists[0];
        wish.songs[0].song.title = name.into();
        wish.songs[0].song.seconds = None;
        // Even a stale reason from an older search must pass today's checks.
        wish.found(
            0,
            &Found::Doubtful(vec![Offer {
                track,
                doubts: vec![Doubt::NoLength],
            }]),
        );
        wish.first_matches().next().unwrap()
    };
    assert_eq!(classify("Dawn", track("dawn", 200)), First::NoLength);
    for version in [
        "Live",
        "Remix",
        "Cover",
        "Karaoke",
        "Sped Up",
        "Acoustic",
        "Ao vivo",
        "New Version",
        "Remastered",
        "Official Video",
    ] {
        for title in [format!("Dawn ({version})"), format!("Dawn {version}")] {
            assert_ne!(
                classify(&title, track(&title, 200)),
                First::NoLength,
                "{title}"
            );
        }
    }
    let mut other = track("Dawn", 200);
    other.artists[0].name = "Anna".into();
    assert_eq!(classify("Dawn", other), First::Other);
    assert_eq!(classify("Down", track("Dawn", 200)), First::Other);
    assert_eq!(classify("Dawn", track("Dawn", 0)), First::Other);
    let mut video = track("Dawn", 200);
    video.video_type = VideoType::MusicVideo;
    assert_eq!(classify("Dawn", video), First::Video);
}

#[test]
fn conflicting_first_results_for_a_repeat_are_kept_together_and_restored_separately() {
    let mut job = job("Dawn Dawn Cloud");
    let wish = &mut job.lists[0];
    for (i, item) in wish.songs.iter_mut().enumerate() {
        item.song.seconds = None;
        item.song.isrc = Some(i.to_string());
    }
    let offer = |title: &str, seconds| Offer {
        track: track(title, seconds),
        doubts: vec![Doubt::NoLength],
    };
    wish.found(0, &Found::Doubtful(vec![offer("Dawn", 150)]));
    wish.found(1, &Found::Doubtful(vec![offer("Dawn", 180)]));
    wish.found(
        2,
        &Found::Doubtful(vec![offer("Cloud", 200), offer("Cloud", 225)]),
    );
    let before = wish.clone();
    assert_eq!(wish.choose_first(true).places().len(), 0);
    let undo = wish.choose_first(false);
    assert_eq!(wish.songs[0].track(), wish.songs[1].track());
    assert_eq!(undo.undo(wish), 3);
    assert_eq!(*wish, before);
}

#[test]
fn a_first_choice_moves_only_open_checks_and_never_undoes_delivery() {
    let mut job = job("a a b c d e f g h");
    let wish = &mut job.lists[0];
    let found = Found::Doubtful(vec![track("same", 123).into()]);
    for i in 0..7 {
        wish.found(i, &found);
    }
    wish.songs[0].delivery = Delivery::Pending;
    wish.songs[1].delivery = Delivery::Sent { confirmed: false };
    wish.leave_out(2);
    wish.choose(3, vec![track("own", 150).into()], 0);
    wish.found(7, &Found::Missing);
    let mut choice = wish.choose_first(false);
    assert_eq!(choice.places().len(), 3);
    wish.songs[4].delivery = Delivery::Pending;
    wish.songs[5].delivery = Delivery::Sent { confirmed: true };
    choice.edited(&wish.choose(6, vec![track("same", 123).into()], 0));
    assert_eq!(choice.undo(wish), 0);
    assert_eq!(wish.counts().ready, 4);
    assert_eq!(wish.counts().missing, 1);
    assert_eq!(wish.counts().waits, 1);
    assert_eq!(wish.songs[3].track().unwrap().title, "own");
}

#[test]
fn a_manual_choice_and_an_omission_reach_only_open_copies_of_the_file_line() {
    let mut job = job("a a a a a a a a b");
    let wish = &mut job.lists[0];
    wish.songs[4].song.album = "Other".into();
    wish.songs[5].song.artist = "Ada".into();
    wish.songs[6].song.seconds = None;
    wish.songs[7].song.isrc = Some("extra".into());
    wish.songs[0].state = State::Sure(track("sure", 200).into());
    wish.songs[1].state = State::LeftOut(Box::new(State::Missing));
    wish.songs[2].state = State::Failed;
    wish.songs[3].state = State::Missing;
    wish.choose(3, vec![track("manual", 200).into()], 0);
    for at in [2, 3, 7] {
        assert_eq!(wish.songs[at].track().unwrap().title, "manual");
    }
    assert_eq!(wish.counts().waits, 4);
    wish.songs[2].state = State::Check(vec![track("other", 210).into()]);
    wish.leave_out(7);
    assert!(matches!(wish.songs[2].state, State::LeftOut(_)));
    assert!(matches!(wish.songs[1].state, State::LeftOut(_)));
    assert_eq!(wish.songs[0].track().unwrap().title, "sure");
    assert_eq!(wish.songs[3].track().unwrap().title, "manual");
    wish.put_back(2);
    assert_eq!(wish.counts().check, 1);
}

/// The answer to the last part was lost, and a person answers one more song before it was
/// read again. That one was never sent, and isn't said to be.
#[tokio::test(start_paused = true)]
async fn a_song_answered_after_a_lost_part_was_not_sent() {
    let shop = Shop::default();
    let mut job = job("one two one near");
    let wish = &mut job.lists[0];
    assert!(searched(&shop, wish).await);
    wish.begin("Mixed".into(), PlaylistPrivacy::Private);
    let library = Library::default();
    *library.mute.lock().unwrap() = true;
    assert_eq!(library.write(wish).await, Err(Halt::Unanswered));
    assert!(wish.pending());
    // A late answer may fill in a title but cannot change a saved request.
    wish.found(2, &Found::Sure(track("other", 200)));
    assert_eq!(wish.songs[2].track().unwrap().id.0, "one-200");
    let offers = wish.songs[3].offers().to_vec();
    wish.choose(3, offers, 1);
    *library.mute.lock().unwrap() = false;
    library.write(wish).await.unwrap();
    assert_eq!((wish.lacks(), job.finished()), (Some(0), true));
    let has = library.has.lock().unwrap().clone();
    let has: Vec<_> = has.iter().map(|id| id.0.as_str()).collect();
    assert_eq!(has, ["one-200", "two-200", "one-200", "near-100"]);
}

/// A search of hours writes only what it found since. Whatever was cut off with the app is
/// lost, and nothing before or after it.
#[test]
fn what_changed_since_is_kept_beside_the_whole_import() {
    let home = crate::test_home("import-beside");
    let mut job = job("one two one near three");
    job.whole().write(&home).unwrap();
    let folder = home.join("imports");
    let beside = || {
        let files = std::fs::read_dir(&folder).unwrap().flatten();
        let mut files = files.map(|file| file.path());
        files.find(|file| file.extension().is_some_and(|end| end == "more"))
    };
    let whole = std::fs::read(folder.join("7.json")).unwrap();
    job.lists[0].found(0, &Found::Sure(track("one", 200)));
    job.songs(0, &[0]).write(&home).unwrap();
    assert_eq!(Job::load_all(&home).0, [job.clone()]);

    let mut cut = std::fs::OpenOptions::new()
        .append(true)
        .open(beside().unwrap())
        .unwrap();
    std::io::Write::write_all(&mut cut, br#"{"Song":[0,1,{"so"#).unwrap();
    assert_eq!(Job::load_all(&home).0, [job.clone()]);
    job.lists[0].leave_out(4);
    job.list(0).write(&home).unwrap();
    assert_eq!(Job::load_all(&home).0, [job.clone()]);
    assert_eq!(std::fs::read(folder.join("7.json")).unwrap(), whole);

    // The next whole one stands for itself.
    job.lists[0].put_back(4);
    job.whole().write(&home).unwrap();
    assert_eq!(Job::load_all(&home).0, [job]);
    assert_eq!(std::fs::metadata(beside().unwrap()).unwrap().len(), 0);
    // A save that was cut off before its base leaves an empty part, which goes at the start.
    std::fs::write(folder.join("7.99.more"), b"").unwrap();
    assert_eq!(Job::load_all(&home).0.len(), 1);
    assert!(!folder.join("7.99.more").exists());
    Job::remove(7, &home).unwrap();
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn a_held_journal_or_base_keeps_the_last_answer() {
    use std::os::windows::fs::OpenOptionsExt;
    for journal in [false, true] {
        let home = crate::test_home("held-import");
        let mut job = job("one two");
        job.whole().write(&home).unwrap();
        job.lists[0].leave_out(0);
        job.list(0).write(&home).unwrap();
        let mut options = std::fs::OpenOptions::new();
        let held = if journal {
            options
                .write(true)
                .share_mode(6)
                .open(home.join("imports/7.1.more"))
        } else {
            options
                .read(true)
                .share_mode(3)
                .open(home.join("imports/7.json"))
        }
        .unwrap();
        if journal {
            let loaded = Job::load_all(&home);
            assert!(
                loaded.0.is_empty() && loaded.1.later == 1,
                "read the older base"
            );
        } else {
            assert!(Job::remove(7, &home).is_err());
            assert!(Job::remove_all(&home).is_err());
        }
        drop(held);
        assert_eq!(Job::load_all(&home), (vec![job], Missing::default()));
    }
}

#[test]
fn startup_removes_only_journals_without_a_base() {
    let home = crate::test_home("orphan-import");
    job("one two").whole().write(&home).unwrap();
    let folder = home.join("imports");
    let orphan = folder.join("7.1.more");
    #[cfg(windows)]
    let held = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&orphan)
            .unwrap()
    };
    Job::remove(7, &home).unwrap();
    #[cfg(windows)]
    drop(held);
    #[cfg(not(windows))]
    std::fs::write(&orphan, b"").unwrap();
    assert!(orphan.exists());
    for name in [
        "7.a.more",
        "8.3.more",
        "8.json.broken-20261227",
        "9.json",
        "9.2.more",
    ] {
        std::fs::write(folder.join(name), b"bad").unwrap();
    }
    assert_eq!(Job::load_all(&home).1, ASIDE);
    assert!(!orphan.exists());
    for name in ["7.a.more", "8.3.more", "9.2.more"] {
        assert!(folder.join(name).exists(), "{name}");
    }
}

#[test]
fn a_bad_record_never_hides_or_truncates_a_later_one() {
    let home = crate::test_home("bad-import");
    let mut job = job("one two");
    job.whole().write(&home).unwrap();
    let path = home.join("imports/7.1.more");
    std::fs::write(&path, b"broken\n").unwrap();
    job.lists[0].leave_out(1);
    job.list(0).write(&home).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    // The base goes aside once, and what was beside it stays whole.
    assert_eq!(Job::load_all(&home), (vec![], ASIDE));
    assert_eq!(Job::load_all(&home), (vec![], Missing::default()));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let base = home.join("imports/7.json");
    let mut newer = serde_json::to_value(&job).unwrap();
    newer["version"] = 99.into();
    newer["lists"] = "new format".into();
    std::fs::write(&base, newer.to_string()).unwrap();
    std::fs::write(&path, b"{").unwrap();
    assert_eq!(Job::load_all(&home), (vec![], Missing::default()));
    assert_eq!(std::fs::read(&path).unwrap(), b"{");
    assert!(base.exists());
}

#[tokio::test(start_paused = true)]
async fn impossible_progress_is_withheld_after_replay() {
    let home = crate::test_home("invalid-import");
    let mut job = job("one two");
    job.whole().write(&home).unwrap();
    let wish = &mut job.lists[0];
    assert!(searched(&Shop::default(), wish).await);
    wish.begin("Mixed".into(), PlaylistPrivacy::Private);
    Library::default().write(wish).await.unwrap();
    wish.songs[0].state = State::LeftOut(Box::new(State::Missing));
    job.list(0).write(&home).unwrap();
    assert_eq!(Job::load_all(&home), (vec![], ASIDE));
}

#[tokio::test(start_paused = true)]
async fn after_an_interruption_only_current_choices_go_in() {
    let mut job = job("one two one three four");
    let wish = &mut job.lists[0];
    assert!(searched(&Shop::default(), wish).await);
    wish.begin("Mixed".into(), PlaylistPrivacy::Private);
    let library = Library::default();
    // Interrupted after the ID and the first two songs were saved.
    wish.writing.as_mut().unwrap().id = Some(PlaylistId("PL1".into()));
    for item in &mut wish.songs[..2] {
        library.put(std::slice::from_ref(&item.track().unwrap().id));
        item.delivery = Delivery::Sent { confirmed: false };
    }
    wish.leave_out(3);
    wish.choose(4, vec![track("other", 200).into()], 0);
    library.write(wish).await.unwrap();
    let has = library.has.lock().unwrap();
    assert_eq!(
        has.iter().map(|id| id.0.as_str()).collect::<Vec<_>>(),
        ["one-200", "two-200", "one-200", "other-200"]
    );
    assert!(matches!(wish.songs[3].state, State::LeftOut(_)));
    assert!(job.finished());
}

/// Made with what was sure, closed, opened again, and the rest added after it.
#[tokio::test(start_paused = true)]
async fn what_was_answered_later_goes_in_once_after_a_restart_too() {
    let home = crate::test_home("import-job");
    let shop = Shop::default();
    let mut before = job("one near two gone");
    assert!(searched(&shop, &mut before.lists[0]).await);
    let library = Library::default();
    let wish = &mut before.lists[0];
    wish.begin("Mixed".into(), PlaylistPrivacy::Private);
    library.write(wish).await.unwrap();
    before.whole().write(&home).unwrap();

    let (mut jobs, bad) = Job::load_all(&home);
    assert_eq!((jobs.len(), bad), (1, Missing::default()));
    let after = &mut jobs[0];
    assert_eq!(*after, before);
    let wish = &mut after.lists[0];
    assert_eq!(wish.counts().new, 0);
    // What is in the playlist is changed there.
    wish.choose(0, vec![track("other", 200).into()], 0);
    wish.leave_out(2);
    assert_eq!((wish.counts().new, wish.counts().ready), (0, 2));
    // The first answer cannot be confirmed. Only choosing the second releases the row.
    let offers = wish.songs[1].offers().to_vec();
    for (one, lacks) in [(0, 1), (1, 0)] {
        wish.choose(1, offers.clone(), one);
        assert_eq!(wish.counts().new, 1);
        library.write(wish).await.unwrap();
        assert_eq!(
            (wish.lacks(), wish.counts().uncertain),
            (Some(lacks), lacks)
        );
        assert_eq!(wish.counts().new, 0);
    }
    let ids: Vec<_> = library
        .has
        .lock()
        .unwrap()
        .iter()
        .map(|id| id.0.clone())
        .collect();
    assert_eq!(ids, ["one-200", "two-200", "near-100"]);
    assert_eq!((wish.counts().new, after.finished()), (0, false));

    // A damaged file is put aside, and the others open.
    std::fs::write(home.join("imports/8.json"), b"{").unwrap();
    let (jobs, bad) = Job::load_all(&home);
    assert_eq!((jobs.len(), bad), (1, ASIDE));
    Job::remove(7, &home).unwrap();
    assert_eq!(Job::load_all(&home).0, []);

    // However many there are, none is left out.
    for id in 100..160 {
        before.id = id;
        before.whole().write(&home).unwrap();
    }
    assert_eq!(Job::load_all(&home).0.len(), 60);
    // All of them go, with the one that was put aside.
    Job::remove_all(&home).unwrap();
    assert!(!home.join("imports").exists());
    Job::remove_all(&home).unwrap();
}
