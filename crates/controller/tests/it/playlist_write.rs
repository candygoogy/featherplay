use std::sync::Mutex;

use featherplay_controller::playlist_import::{Delivery, Job, Wish, read};
use featherplay_controller::playlist_write::*;
use featherplay_core::model::{PlaylistId, TrackId};
use featherplay_ytm::{ApiError, PlaylistPrivacy};

/// What happens to a write.
#[derive(Clone, Copy, PartialEq)]
enum Fate {
    Works,
    /// It is written, and the answer is lost.
    Unanswered,
    /// The request never arrived.
    Lost,
    Refused,
    Explicit,
    /// It has no room for them.
    Full,
}
use Fate::*;

/// Behaves as the service did when it was tried: a create drops doubles and dead songs
/// without a word, an add only dead ones.
#[derive(Default)]
struct Service {
    lists: Mutex<Vec<(String, Vec<TrackId>)>>,
    /// What happens to the writes, one after another. All work after these.
    fates: Mutex<Vec<Fate>>,
    writes: Mutex<Vec<String>>,
    kept: Mutex<Vec<Wish>>,
    revoke_on_save: bool,
    fail_rollback: bool,
    unreadable: bool,
    reads: Mutex<Vec<Result<Listed, ApiError>>>,
    empty_id: bool,
    public: bool,
}

impl Service {
    fn write(&self, what: String, act: impl FnOnce()) -> Result<(), ApiError> {
        self.writes.lock().unwrap().push(what);
        let mut fates = self.fates.lock().unwrap();
        let fate = if fates.is_empty() {
            Works
        } else {
            fates.remove(0)
        };
        if matches!(fate, Works | Unanswered) {
            act();
        }
        match fate {
            Works => Ok(()),
            Refused => Err(ApiError::AuthExpired),
            Explicit => {
                Err(featherplay_ytm::convert::added(r#"{"status":"STATUS_FAILED"}"#).unwrap_err())
            }
            Full => Err(ApiError::Network("API error code 400".into())),
            _ => Err(ApiError::Network("reset".into())),
        }
    }
}

impl Account for Service {
    fn may(&self) -> bool {
        !self.revoke_on_save
            || !self
                .kept
                .lock()
                .unwrap()
                .iter()
                .any(|w| w.playlist().is_some() && w.pending())
    }
    async fn create(&self, new: &New) -> Result<PlaylistId, ApiError> {
        let songs = &new.songs;
        let mut lists = self.lists.lock().unwrap();
        let id = PlaylistId(lists.len().to_string());
        self.write(format!("create {}", songs.len()), || {
            let mut kept: Vec<TrackId> = Vec::new();
            for song in songs {
                if song.0 != "dead" && !kept.contains(song) {
                    kept.push(song.clone());
                }
            }
            lists.push((new.name.clone(), kept));
        })?;
        Ok(if self.empty_id {
            PlaylistId(String::new())
        } else {
            id
        })
    }
    async fn append(&self, list: &PlaylistId, songs: &[TrackId]) -> Result<usize, ApiError> {
        let mut lists = self.lists.lock().unwrap();
        let there = &mut lists[list.0.parse::<usize>().unwrap()].1;
        let before = there.len();
        self.write(format!("add {}", songs.len()), || {
            let songs = songs.iter().filter(|song| song.0 != "dead");
            there.extend(songs.cloned());
        })?;
        Ok(there.len() - before)
    }
    async fn keep(&self, wish: &Wish) -> bool {
        if self.fail_rollback && !self.may() {
            return false;
        }
        self.kept.lock().unwrap().push(wish.clone());
        true
    }
    async fn songs(&self, list: &PlaylistId) -> Result<Listed, ApiError> {
        if let Some(answer) = self.reads.lock().unwrap().pop() {
            return answer;
        }
        if self.unreadable {
            return Err(ApiError::Network("offline".into()));
        }
        let lists = self.lists.lock().unwrap();
        let songs = lists
            .get(list.0.parse::<usize>().unwrap())
            .ok_or(ApiError::NotFound)?
            .1
            .iter();
        // One that doesn't play in this country is there, without its name.
        let named = songs.map(|song| Some(song.clone()).filter(|song| song.0 != "abroad"));
        Ok(Listed(
            named.collect(),
            Some(if self.public {
                PlaylistPrivacy::Public
            } else {
                PlaylistPrivacy::Private
            }),
        ))
    }
}

fn new(songs: impl IntoIterator<Item = String>) -> New {
    New {
        name: "Slow mornings".into(),
        privacy: PlaylistPrivacy::Private,
        songs: songs.into_iter().map(TrackId).collect(),
    }
}

/// All of it, as the app does it. An older playlist has the same name.
async fn run(fates: &[Fate], new: &New) -> (Service, Wish, Result<(), Halt>) {
    let service = Service::default();
    let older = (new.name.clone(), Vec::new());
    service.lists.lock().unwrap().push(older);
    *service.fates.lock().unwrap() = fates.to_vec();
    let mut wish = Wish::copy(new);
    let result = write(&service, &mut wish, |_| ()).await;
    (service, wish, result)
}

fn many(n: usize) -> New {
    new((0..n).map(|i| format!("song-{i}")))
}

#[tokio::test(start_paused = true)]
async fn every_song_lands_at_its_place_doubles_too() {
    let doubles = new("a b a c a".split(' ').map(String::from));
    let mut long = many(2300);
    long.songs[1700] = long.songs[3].clone();
    for (new, writes) in [
        (doubles, "create 2, add 3"),
        (long, "create 1000, add 500, add 500, add 300"),
    ] {
        let (service, mut wish, rest) = run(&[], &new).await;
        assert_eq!(rest, Ok(()));
        assert_eq!(service.lists.lock().unwrap()[1].1, new.songs);
        assert_eq!(service.writes.lock().unwrap().join(", "), writes);
        assert_eq!(check(&service, &mut wish).await, Ok(new.songs.len()));
        assert_eq!(wish.lacks(), Some(0));
    }
}

#[tokio::test(start_paused = true)]
async fn only_matching_ids_are_confirmed_even_when_the_count_includes_unnamed_rows() {
    let mut new = many(1300);
    for at in [7, 1005] {
        new.songs[at] = TrackId("dead".into());
    }
    new.songs[500] = TrackId("abroad".into());
    let (service, mut wish, result) = run(&[], &new).await;
    result.unwrap();
    assert_eq!(check(&service, &mut wish).await, Ok(1298));
    let missing: Vec<_> = wish
        .songs
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.added())
        .map(|(i, _)| i)
        .collect();
    assert_eq!(missing, [7, 500, 1005]);
    assert_eq!((wish.counts().new, wish.counts().uncertain), (0, 3));
    assert_eq!(service.writes.lock().unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_partial_gap_does_not_repeat_either_song() {
    let songs = new(["a", "abroad", "dead", "b"].map(String::from));
    let (service, mut wish, result) = run(&[], &songs).await;
    result.unwrap();
    assert_eq!(check(&service, &mut wish).await, Ok(3));
    for item in &wish.songs[1..3] {
        assert_eq!(item.delivery, Delivery::Sent { confirmed: false });
    }
    write(&service, &mut wish, |_| ()).await.unwrap();
    assert_eq!(service.writes.lock().unwrap().as_slice(), ["create 4"]);
}

#[tokio::test(start_paused = true)]
async fn a_lost_create_never_adopts_a_namesake() {
    for fate in [Unanswered, Lost, Refused, Full] {
        let (service, mut wish, result) = run(&[fate], &many(1100)).await;
        if matches!(fate, Unanswered | Lost) {
            assert_eq!(result, Err(Halt::Unmade(Unmade::Unsure)));
            assert_eq!(write(&service, &mut wish, |_| ()).await, result);
        } else {
            assert!(matches!(result, Err(Halt::Unmade(Unmade::Failed(_)))));
        }
        assert!(wish.playlist().is_none());
        assert_eq!(service.writes.lock().unwrap().len(), 1);
        assert!(service.lists.lock().unwrap()[0].1.is_empty());
    }
    for empty_id in [true, false] {
        let service = Service {
            empty_id,
            ..Default::default()
        };
        if !empty_id {
            service.fates.lock().unwrap().push(Unanswered);
        }
        assert_eq!(create_once(&service, &many(0)).await, Err(Unmade::Unsure));
        assert_eq!(service.writes.lock().unwrap().len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn a_switch_during_the_checkpoint_stops_the_next_write() {
    let new = new("a b a c".split(' ').map(String::from));
    for fail_rollback in [false, true] {
        let mut service = Service {
            revoke_on_save: true,
            fail_rollback,
            ..Default::default()
        };
        let mut wish = Wish::copy(&new);
        assert!(write(&service, &mut wish, |_| ()).await.is_err());
        assert_eq!(service.writes.lock().unwrap().len(), 1);
        assert_eq!(wish.pending(), fail_rollback);
        assert_eq!(service.kept.lock().unwrap().last(), Some(&wish));
        service.revoke_on_save = false;
        write(&service, &mut wish, |_| ()).await.unwrap();
        if fail_rollback {
            assert_eq!(check(&service, &mut wish).await, Ok(2));
            assert_eq!(wish.counts().uncertain, 2);
            assert_eq!(service.writes.lock().unwrap().len(), 1);
            for at in 2..4 {
                wish.choose(at, wish.songs[at].offers().to_vec(), 0);
            }
            write(&service, &mut wish, |_| ()).await.unwrap();
        }
        assert_eq!(service.lists.lock().unwrap()[0].1, new.songs);
    }
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_part_waits_for_a_press_and_counts_ids() {
    let new = new("a b a c".split(' ').map(String::from));
    for fate in [Unanswered, Lost] {
        let (mut service, mut wish, result) = run(&[Works, fate], &new).await;
        assert_eq!(result, Err(Halt::Unanswered));
        assert_eq!(service.writes.lock().unwrap().len(), 2);
        let saved = wish.clone();
        assert!(saved.pending() && !saved.unseen());
        service.unreadable = true;
        assert!(matches!(
            write(&service, &mut wish, |_| ()).await,
            Err(Halt::Read(_))
        ));
        assert_eq!(wish, saved);
        service.unreadable = false;
        service.lists.lock().unwrap()[1]
            .1
            .extend([TrackId("X".into()), TrackId("Y".into())]);
        write(&service, &mut wish, |_| ()).await.unwrap();
        assert_eq!(service.writes.lock().unwrap().len(), 2);
        let count = if fate == Lost { 4 } else { 6 };
        assert_eq!(check(&service, &mut wish).await, Ok(count));
        assert_eq!(wish.counts().uncertain, 6 - count);
        assert_eq!(wish.counts().new, 0);
        assert_eq!(wish.sent(), 4);
    }
}

#[tokio::test(start_paused = true)]
async fn a_visibility_change_stops_the_first_press() {
    let new = many(1200);
    let (mut service, mut wish, first) = run(&[Works, Full], &new).await;
    assert!(matches!(first, Err(Halt::Failed(_))));
    assert!(!wish.pending());
    service.public = true;
    assert_eq!(
        write(&service, &mut wish, |_| ()).await,
        Err(Halt::Visibility(PlaylistPrivacy::Public))
    );
    assert_eq!(service.writes.lock().unwrap().len(), 2);
    let mut wish = service.kept.lock().unwrap().last().unwrap().clone();
    write(&service, &mut wish, |_| ()).await.unwrap();
    assert_eq!(service.lists.lock().unwrap()[1].1, new.songs);
    service.lists.lock().unwrap().clear();
    assert_eq!(
        write(&service, &mut wish, |_| ()).await,
        Err(Halt::Read(ApiError::NotFound))
    );
    assert_eq!(service.writes.lock().unwrap().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn restarting_at_each_save_never_repeats_a_write() {
    let new = many(1600);
    let (service, _, result) = run(&[], &new).await;
    result.unwrap();
    let steps = service.kept.into_inner().unwrap();
    assert_eq!(steps.len(), 7);
    let home = crate::test_home("restart-import");
    let mut job = Job::new(1, "a.txt", read(b"Ana - Song", "a.txt").unwrap(), |_| true);
    for step in steps {
        job.lists[0] = step.clone();
        job.list(0).write(&home).unwrap();
        let mut restored = Job::load_all(&home).0.remove(0).lists.remove(0);
        assert_eq!(restored, step);
        if restored.playlist().is_none() {
            assert_eq!(
                write(&Service::default(), &mut restored, |_| ()).await,
                Err(Halt::Unmade(Unmade::Unsure))
            );
            continue;
        }
        let pending = restored
            .songs
            .iter()
            .filter(|s| s.delivery == Delivery::Pending)
            .count();
        for landed in [0, pending] {
            let service = Service::default();
            let has = new.songs[..restored.sent() + landed].to_vec();
            service
                .lists
                .lock()
                .unwrap()
                .extend([("old".into(), vec![]), (new.name.clone(), has)]);
            let mut wish = restored.clone();
            write(&service, &mut wish, |_| ()).await.unwrap();
            check(&service, &mut wish).await.unwrap();
            let missing = pending - landed;
            assert_eq!(wish.lacks(), Some(missing));
            assert_eq!(wish.counts().new, 0);
            if missing > 0 {
                let at = restored.sent();
                let mut expected = new.songs.clone();
                expected.drain(at..at + missing);
                assert_eq!(service.lists.lock().unwrap()[1].1, expected);
                for i in at..at + missing {
                    assert!(wish.songs[i].unconfirmed());
                    wish.choose(i, wish.songs[i].offers().to_vec(), 0);
                }
                write(&service, &mut wish, |_| ()).await.unwrap();
                check(&service, &mut wish).await.unwrap();
                expected.extend_from_slice(&new.songs[at..at + missing]);
                assert_eq!(service.lists.lock().unwrap()[1].1, expected);
            } else {
                assert_eq!(service.lists.lock().unwrap()[1].1, new.songs);
            }
            assert_eq!(wish.lacks(), Some(0));
        }
    }
}

#[test]
fn a_name_that_the_service_refuses_is_known_before() {
    let long = "é".repeat(151);
    assert_eq!(bad_name(&long[2..]), None);
    assert_eq!(bad_name(&long), Some(BadName::Long));
    assert_eq!(bad_name("a > b < c"), None);
    assert_eq!(bad_name("I <3 you > me"), Some(BadName::Brackets));
    let both = format!("<é>{long}");
    for name in [long.as_str(), "I <3 you > me", " <a> ", &both, "<>"] {
        let fits = fitting_name(name);
        assert!(bad_name(&fits).is_none() && !fits.is_empty(), "{fits}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_failed_last_read_cannot_authorize_an_append_or_a_count() {
    let new = new("a a b".split(' ').map(String::from));
    let (service, mut wish, first) = run(&[Works, Lost], &new).await;
    assert_eq!(first, Err(Halt::Unanswered));
    let short = Listed(
        vec![Some(TrackId("a".into()))],
        Some(PlaylistPrivacy::Private),
    );
    let fail = || {
        *service.reads.lock().unwrap() = vec![
            Err(ApiError::Network("offline".into())),
            Err(ApiError::Parse("cut".into())),
            Ok(short.clone()),
        ];
    };
    fail();
    let before = wish.clone();
    assert!(matches!(
        write(&service, &mut wish, |_| ()).await,
        Err(Halt::Read(ApiError::Network(_)))
    ));
    assert_eq!(wish, before);
    assert_eq!(service.writes.lock().unwrap().len(), 2);
    write(&service, &mut wish, |_| ()).await.unwrap();
    fail();
    let before = wish.clone();
    assert!(matches!(
        check(&service, &mut wish).await,
        Err(Halt::Read(_))
    ));
    assert_eq!(wish, before);
}

#[tokio::test(start_paused = true)]
async fn a_refused_edit_releases_the_part_for_changes() {
    use featherplay_ytm::convert;
    let failed = r#"{"status":"STATUS_FAILED"}"#;
    let refusal = convert::added(failed).unwrap_err();
    assert!(refusal.refused());
    for operation in ["move", "remove"] {
        assert!(
            convert::edit_outcome(failed, operation)
                .unwrap_err()
                .refused()
        );
    }
    for raw in ["{", "{}", r#"{"dedupeOption":"DEDUPE_OPTION_SKIP"}"#] {
        assert!(!convert::added(raw).unwrap_err().refused());
    }
    let new = new("a a b".split(' ').map(String::from));
    let (_, mut wish, result) = run(&[Works, Explicit], &new).await;
    assert_eq!(result, Err(Halt::Failed(refusal)));
    wish.leave_out(2);
    assert!(wish.songs[2].track().is_none());
}
