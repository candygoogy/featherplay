//! Looks for a file's songs in the catalogue, one search after another and never two at
//! once. The waits are caution: nobody knows how soon the service asks for fewer.
use std::time::Duration;

use featherplay_core::model::{Track, TrackId};
use featherplay_ytm::{ApiError, SearchFilter};
use tokio::time::Instant;

use super::matching::{Answer, Doubt, MAX_ANSWERS, Verdict, decide};
use super::state::Offer;
use super::{Found, Song};
use crate::catalog::Source;

/// From the start of one search to the start of the next.
pub const PACE: Duration = Duration::from_millis(1200);
/// The waits after a search that failed. After the last one the song is given up.
const AGAIN: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(30)];
/// So many songs given up in a row, and it's the service that isn't there.
const SEVERAL: usize = 3;
/// Without a connection: the waits before the next try, the last one from then on. It can stay
/// away for hours.
const AWAY: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(60),
];
/// A connection that isn't there shows sooner than this. An answer that doesn't come takes
/// longer, and is the song's matter.
const SLOW: Duration = Duration::from_secs(10);
/// After the service asked for fewer searches.
pub const REST: Duration = Duration::from_secs(15 * 60);

/// Where the songs are looked for.
pub trait Catalogue: Sync {
    fn songs(&self, words: &str) -> impl Future<Output = Result<Vec<Track>, ApiError>> + Send;
    fn videos(&self, words: &str) -> impl Future<Output = Result<Vec<Track>, ApiError>> + Send;
    fn track(&self, id: &TrackId) -> impl Future<Output = Result<Option<Track>, ApiError>> + Send;
}

impl Catalogue for Source {
    async fn songs(&self, words: &str) -> Result<Vec<Track>, ApiError> {
        Ok(self.search(words, SearchFilter::Songs).await?.songs)
    }
    async fn videos(&self, words: &str) -> Result<Vec<Track>, ApiError> {
        Ok(self.search(words, SearchFilter::Videos).await?.songs)
    }
    async fn track(&self, id: &TrackId) -> Result<Option<Track>, ApiError> {
        Source::track(self, id).await
    }
}

/// What `search` tells while it runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Found(usize, Found),
    /// This one has no answer, however often it's asked for.
    Failed(usize),
    /// It goes on by itself after this long.
    Rests(Duration),
    /// There is no connection. It goes on by itself once there is.
    Offline,
    /// The rest is over, or the connection is back.
    GoesOn,
}

/// One search at a time, `PACE` apart.
struct Pace<'a, C, F> {
    catalogue: &'a C,
    last: Option<Instant>,
    /// How often the song at hand failed.
    fails: usize,
    each: F,
}

impl<'a, C: Catalogue, F: FnMut(Step) + Send> Pace<'a, C, F> {
    fn new(catalogue: &'a C, each: F) -> Self {
        Self {
            catalogue,
            last: None,
            fails: 0,
            each,
        }
    }

    /// The answer of `ask`, after as many tries as a song has.
    async fn ask<T, A>(&mut self, ask: impl Fn(&'a C) -> A) -> Result<T, ApiError>
    where
        A: Future<Output = Result<T, ApiError>>,
    {
        let mut away = 0;
        loop {
            if let Some(last) = self.last {
                tokio::time::sleep_until(last + PACE).await;
            }
            let start = Instant::now();
            self.last = Some(start);
            let answer = ask(self.catalogue).await;
            if let Err(e) = &answer
                && e.unanswered()
                && start.elapsed() < SLOW
            {
                if away == 0 {
                    (self.each)(Step::Offline);
                }
                tokio::time::sleep(AWAY[away.min(AWAY.len() - 1)]).await;
                away += 1;
                continue;
            }
            if std::mem::take(&mut away) > 0 {
                (self.each)(Step::GoesOn);
            }
            match answer {
                Ok(answer) => return Ok(answer),
                Err(e) if e.too_many() => {
                    (self.each)(Step::Rests(REST));
                    tokio::time::sleep(REST).await;
                    (self.each)(Step::GoesOn);
                }
                Err(e) => {
                    let Some(wait) = AGAIN.get(self.fails) else {
                        return Err(e);
                    };
                    self.fails += 1;
                    tokio::time::sleep(*wait).await;
                }
            }
        }
    }

    async fn find(&mut self, song: &Song) -> Result<Found, ApiError> {
        self.fails = 0;
        if let Some(id) = &song.id {
            let id = TrackId(id.clone());
            let track = self.ask(|c| c.track(&id)).await?;
            return Ok(track
                .filter(|t| !t.is_live())
                .map_or(Found::Missing, Found::Sure));
        }
        let words = song.words();
        let songs = for_playlist(self.ask(|c| c.songs(&words)).await?);
        let answers: Vec<Answer> = songs.iter().map(Answer::from).collect();
        let mut verdict = decide(song, &answers, &[]);
        if let Verdict::Sure(at) = verdict {
            return Ok(Found::sure(songs, at));
        }
        // Without this one there are still the answers for the name.
        if let Some(code) = &song.isrc
            && let Ok(coded) = self.ask(|c| c.songs(code)).await
        {
            let coded = for_playlist(coded);
            let by_code: Vec<Answer> = coded.iter().map(Answer::from).collect();
            verdict = decide(song, &answers, &by_code);
            if let Verdict::SureByCode(at) = verdict {
                return Ok(Found::sure(coded, at));
            }
        }
        if verdict != Verdict::Missing {
            return Ok(Found::of(songs, verdict));
        }
        let videos = for_playlist(self.ask(|c| c.videos(&words)).await?);
        let answers: Vec<Answer> = videos
            .iter()
            .map(|track| Answer {
                video: true,
                ..Answer::from(track)
            })
            .collect();
        let verdict = decide(song, &answers, &[]);
        Ok(Found::of(videos, verdict))
    }
}

/// Looks for each of `songs` and calls `each` with what came. Whoever drops it stops it.
/// A song without an answer doesn't hold up the others. Several in a row end it: then it's the
/// service that has none. Without a connection it waits, and no song is given up for that.
pub async fn search<C: Catalogue>(
    catalogue: &C,
    songs: Vec<(usize, Song)>,
    each: impl FnMut(Step) + Send,
) -> Result<(), ApiError> {
    let mut pace = Pace::new(catalogue, each);
    let mut failed = 0;
    for (at, song) in songs {
        match pace.find(&song).await {
            Ok(found) => {
                failed = 0;
                (pace.each)(Step::Found(at, found));
            }
            Err(e) => {
                failed += 1;
                (pace.each)(Step::Failed(at));
                if failed == SEVERAL {
                    return Err(e);
                }
            }
        }
    }
    Ok(())
}

// As with Add to playlist, an ID alone cannot reliably reopen a station.
// Filter before ranking or truncating so a song behind one still gets its place.
fn for_playlist(mut tracks: Vec<Track>) -> Vec<Track> {
    tracks.retain(|t| !t.is_live());
    tracks
}

/// The first answers to a person's own words: songs, or videos when there are none.
pub async fn by_hand(catalogue: &impl Catalogue, words: &str) -> Result<Vec<Offer>, ApiError> {
    let mut found = for_playlist(catalogue.songs(words).await?);
    if found.is_empty() {
        found = for_playlist(catalogue.videos(words).await?);
    }
    found.truncate(MAX_ANSWERS);
    Ok(found.into_iter().map(Offer::from).collect())
}

impl Found {
    fn sure(mut tracks: Vec<Track>, at: usize) -> Self {
        Self::Sure(tracks.swap_remove(at))
    }

    fn of(tracks: Vec<Track>, verdict: Verdict) -> Self {
        match verdict {
            Verdict::Sure(at) | Verdict::SureByCode(at) => Self::sure(tracks, at),
            Verdict::Missing => Self::Missing,
            Verdict::Doubtful(offers) => {
                let offer = |(track, doubts): (Track, Vec<Doubt>)| Offer { track, doubts };
                let offers = offers.into_iter();
                let picked = offers.map(|c| (tracks[c.at].clone(), c.doubts));
                Self::Doubtful(picked.map(offer).collect())
            }
        }
    }
}
