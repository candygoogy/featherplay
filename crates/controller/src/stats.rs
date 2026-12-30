//! The Stats page's numbers, from the play record (`featherplay_store::stats`): a period's
//! figures, days, tops, hours and moments (`view`), and the all-time counts the artist and
//! album headers and the song menu show (`counts`). Read and tallied off the UI thread.
//!
//! Times are the plays' local time (start plus the offset kept with it), so a period is the
//! calendar's as the user lived it. A play is 30 s of the song heard
//! (`PlayRecord::is_play`); time listened is the person's, skips included.
//!
//! `CACHE` keeps the all-time index (a count and the first play of each song, artist and
//! album) and the current month's lines, built on the first ask. Every line written goes
//! through `save` under the same lock, so they stay in step with the files.

pub mod import;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use featherplay_core::model::{
    AlbumId, AlbumRef, ArtistId, ArtistRef, LikeStatus, Track, TrackId, VideoType,
};
use featherplay_core::sync::LockExt;
use featherplay_store::stats::{self, Kind, PlayRecord, Tally, civil, days_from_civil};

const DAY: i64 = 86_400;
/// The most top songs a period lists ("Show all").
pub const MAX_SONGS: usize = 100;
/// Artists and albums: as many tiles as the widest row.
pub const MAX_TILES: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    Week,
    #[default]
    Month,
    Year,
    All,
}

/// A period, `back` steps before the current one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ask {
    pub period: Period,
    pub back: u32,
}

/// The wall clock now: seconds since 1970 as local time reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now(pub i64);

impl Now {
    pub fn current() -> Now {
        let t = featherplay_platform::system::local_time();
        Now(
            days_from_civil(t.year.into(), t.month.into(), t.day.into()) * DAY
                + i64::from(t.hour) * 3600
                + i64::from(t.minute) * 60
                + i64::from(t.second),
        )
    }

    pub fn today(self) -> i64 {
        self.0.div_euclid(DAY)
    }
}

/// A play's local time, in seconds since 1970.
pub fn local(r: &PlayRecord) -> i64 {
    r.start + i64::from(r.tz) * 60
}

/// What the page shows for a song, an artist or an album.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub plays: u32,
    /// The first play's local time.
    pub first: i64,
}

/// All-time plays and first plays, by song (the id that played), artist (id, else name) and
/// album (id). Only plays count.
#[derive(Clone, Debug, Default)]
pub struct Index {
    songs: HashMap<String, Seen>,
    artists: HashMap<String, (Seen, String)>,
    albums: HashMap<String, Seen>,
    /// The first line's local day, play or not.
    first_day: Option<i64>,
    /// Lines brought in from ListenBrainz.
    pub brought_in: u32,
    /// The newest of them, local time.
    pub brought_in_last: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountOf {
    Song,
    Artist,
    Album,
}

impl Index {
    pub fn of(rows: &[PlayRecord]) -> Index {
        let mut index = Index::default();
        let mut scratch = Vec::new();
        for r in rows {
            index.add_fields(
                local(r),
                r.src.is_some(),
                r.is_play(),
                r.song_key(),
                &r.artists,
                r.album.as_ref().map(|a| a.id.as_str()),
                &mut scratch,
            );
        }
        index
    }

    fn from_dir(dir: &Path) -> Index {
        let mut index = Index::default();
        let mut scratch = Vec::new();
        stats::visit_index(dir, |r| {
            let at = r.start + i64::from(r.tz) * 60;
            index.add_fields(
                at,
                r.src.is_some(),
                r.is_play(),
                r.song_key(),
                &r.artists,
                r.album.as_ref().map(|a| a.id.as_str()),
                &mut scratch,
            );
        });
        index
    }

    #[allow(clippy::too_many_arguments)]
    fn add_fields(
        &mut self,
        at: i64,
        brought_in: bool,
        is_play: bool,
        song_key: &str,
        artists: &[stats::Artist],
        album_id: Option<&str>,
        artist_idx: &mut Vec<usize>,
    ) {
        let day = at.div_euclid(DAY);
        self.first_day = Some(self.first_day.map_or(day, |d| d.min(day)));
        if brought_in {
            self.brought_in += 1;
            self.brought_in_last = Some(self.brought_in_last.map_or(at, |t| t.max(at)));
        }
        if !is_play {
            return;
        }
        let seen = |s: &mut Seen| {
            s.first = if s.plays == 0 { at } else { s.first.min(at) };
            s.plays += 1;
        };
        if let Some(s) = self.songs.get_mut(song_key) {
            seen(s);
        } else {
            self.songs.insert(
                song_key.to_string(),
                Seen {
                    plays: 1,
                    first: at,
                },
            );
        }
        fill_artist_indices(artists, artist_idx);
        for &i in artist_idx.iter() {
            let a = &artists[i];
            let key = a.id.as_deref().unwrap_or(&a.name);
            if let Some(e) = self.artists.get_mut(key) {
                seen(&mut e.0);
                if e.1.is_empty() && !a.name.is_empty() {
                    e.1 = a.name.clone();
                }
            } else {
                self.artists.insert(
                    key.to_string(),
                    (
                        Seen {
                            plays: 1,
                            first: at,
                        },
                        a.name.clone(),
                    ),
                );
            }
        }
        if let Some(aid) = album_id {
            if let Some(s) = self.albums.get_mut(aid) {
                seen(s);
            } else {
                self.albums.insert(
                    aid.to_string(),
                    Seen {
                        plays: 1,
                        first: at,
                    },
                );
            }
        }
    }

    pub fn get(&self, of: CountOf, key: &str) -> Option<Seen> {
        match of {
            CountOf::Song => self.songs.get(key).copied(),
            CountOf::Artist => self.artists.get(key).map(|a| a.0),
            CountOf::Album => self.albums.get(key).copied(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.first_day.is_none()
    }
}

/// Indices into `artists` for each artist credited once (deduplicated by key: id, else name),
/// reusing `out` across records.
fn fill_artist_indices(artists: &[stats::Artist], out: &mut Vec<usize>) {
    out.clear();
    for (i, a) in artists.iter().enumerate() {
        let key = a.id.as_deref().unwrap_or(&a.name);
        if !key.is_empty()
            && !out.iter().any(|&j| {
                let b = &artists[j];
                b.id.as_deref().unwrap_or(&b.name) == key
            })
        {
            out.push(i);
        }
    }
}

/// Each artist credited once: its key (id, else name) and name.
fn artist_keys(r: &PlayRecord) -> Vec<(&str, &str)> {
    let mut keys: Vec<(&str, &str)> = Vec::with_capacity(r.artists.len());
    for a in &r.artists {
        let key = a.id.as_deref().unwrap_or(&a.name);
        if !key.is_empty() && !keys.iter().any(|(k, _)| *k == key) {
            keys.push((key, &a.name));
        }
    }
    keys
}

/// One bar: a day, a month or a year.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    /// Its first local day.
    pub day: i64,
    pub unit: Unit,
    pub heard: u64,
    /// Still to come.
    pub future: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Day,
    Month,
    Year,
}

/// A song, artist or album at the top: its latest line names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Top {
    pub tally: Tally,
    pub record: PlayRecord,
    /// The artist's key and name (artists only).
    pub key: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub ask: Ask,
    /// The period's local days, `[from, to)`.
    pub from: i64,
    pub to: i64,
    pub today: i64,
    /// No line at all, in any period.
    pub nothing: bool,
    pub total: Tally,
    /// Artists played.
    pub artists_played: u32,
    pub new_songs: u32,
    pub new_artists: u32,
    /// The first artist new in the period, and when.
    pub first_new_artist: Option<(String, i64)>,
    pub slots: Vec<Slot>,
    /// Days in the period so far, since the record's first day, for the daily average.
    pub days_so_far: i64,
    pub songs: Vec<Top>,
    pub artists: Vec<Top>,
    pub albums: Vec<Top>,
    pub by_hour: [u64; 24],
    pub by_weekday: [u64; 7],
    /// The busiest 3 hours' first hour, and the busiest weekday (Monday 0).
    pub peak_hour: Option<u8>,
    pub peak_weekday: Option<u8>,
    /// The longest run of days with a play: its first day and length (latest on a tie).
    pub streak: Option<(i64, u32)>,
    /// The day with the most heard.
    pub busiest: Option<(i64, u64)>,
    /// The period's first line, and its local time.
    pub first: Option<(PlayRecord, i64)>,
    /// Lines brought in from ListenBrainz, all time.
    pub brought_in: u32,
    /// The record's first local day.
    pub first_day: Option<i64>,
}

impl View {
    /// Earlier and later periods, for the figures on screen or a request still being counted.
    pub fn steps(&self, ask: Ask, from: i64) -> [bool; 2] {
        if ask.period == Period::All {
            return [false; 2];
        }
        [
            self.first_day.is_some_and(|first| first < from),
            ask.back > 0,
        ]
    }
}

/// The period's local days, `[from, to)`. All time runs from the first line's day.
pub fn range(ask: Ask, now: Now, first_day: Option<i64>) -> (i64, i64) {
    let today = now.today();
    let back = i64::from(ask.back);
    match ask.period {
        Period::Week => {
            let monday = today - (today + 3).rem_euclid(7) - 7 * back;
            (monday, monday + 7)
        }
        Period::Month => {
            let (y, m, _) = civil(today);
            let months = y * 12 + i64::from(m) - 1 - back;
            let (y, m) = (months.div_euclid(12), months.rem_euclid(12) as u32 + 1);
            (
                days_from_civil(y, m, 1),
                next_month(days_from_civil(y, m, 1)),
            )
        }
        Period::Year => {
            let y = civil(today).0 - back;
            (days_from_civil(y, 1, 1), days_from_civil(y + 1, 1, 1))
        }
        Period::All => (first_day.unwrap_or(today).min(today), today + 1),
    }
}

fn next_month(day: i64) -> i64 {
    let (y, m, _) = civil(day);
    if m == 12 {
        days_from_civil(y + 1, 1, 1)
    } else {
        days_from_civil(y, m + 1, 1)
    }
}

/// Single-pass streaming accumulator for `View`: retains only the latest `PlayRecord` per
/// unique song, artist and album (shared via `Rc` across all three maps and `first`),
/// avoiding materialising the whole period's records in memory.
#[derive(Default)]
struct Acc {
    total: Tally,
    songs: HashMap<String, (Tally, Rc<PlayRecord>)>,
    artists: HashMap<String, (Tally, Rc<PlayRecord>)>,
    albums: HashMap<String, (Tally, Rc<PlayRecord>)>,
    by_hour: [u64; 24],
    by_weekday: [u64; 7],
    by_day: HashMap<i64, u64>,
    played: HashSet<i64>,
    first: Option<(Rc<PlayRecord>, i64)>,
    artist_idx: Vec<usize>,
}

impl Acc {
    fn push(&mut self, r: PlayRecord) {
        let is_play = r.is_play();
        let heard = u64::from(r.heard);
        let add = |t: &mut Tally| {
            t.plays += u32::from(is_play);
            t.heard += heard;
        };
        add(&mut self.total);
        let at = local(&r);
        let day = at.div_euclid(DAY);
        self.by_hour[(at.rem_euclid(DAY) / 3600) as usize] += heard;
        self.by_weekday[(day + 3).rem_euclid(7) as usize] += heard;
        *self.by_day.entry(day).or_default() += heard;
        if is_play {
            self.played.insert(day);
        }

        let r = Rc::new(r);
        if self.first.as_ref().is_none_or(|&(_, t)| at < t) {
            self.first = Some((Rc::clone(&r), at));
        }
        let song_key = r.song_key();
        if let Some((t, latest)) = self.songs.get_mut(song_key) {
            add(t);
            *latest = Rc::clone(&r);
        } else {
            let mut t = Tally::default();
            add(&mut t);
            self.songs.insert(song_key.to_string(), (t, Rc::clone(&r)));
        }
        fill_artist_indices(&r.artists, &mut self.artist_idx);
        for &i in &self.artist_idx {
            let a = &r.artists[i];
            let key = a.id.as_deref().unwrap_or(&a.name);
            if let Some((t, latest)) = self.artists.get_mut(key) {
                add(t);
                *latest = Rc::clone(&r);
            } else {
                let mut t = Tally::default();
                add(&mut t);
                self.artists.insert(key.to_string(), (t, Rc::clone(&r)));
            }
        }
        if let Some(a) = &r.album {
            if let Some((t, latest)) = self.albums.get_mut(a.id.as_str()) {
                add(t);
                *latest = Rc::clone(&r);
            } else {
                let mut t = Tally::default();
                add(&mut t);
                self.albums.insert(a.id.clone(), (t, Rc::clone(&r)));
            }
        }
    }

    fn finish(self, index: &Index, ask: Ask, now: Now, from: i64, to: i64) -> View {
        let today = now.today();
        let artists_played = self.artists.values().filter(|(t, _)| t.plays > 0).count() as u32;
        let tops = |map: HashMap<String, (Tally, Rc<PlayRecord>)>, n: usize| -> Vec<Top> {
            let mut list: Vec<(String, Tally, Rc<PlayRecord>)> = map
                .into_iter()
                .filter(|(_, (t, _))| t.plays > 0)
                .map(|(k, (t, r))| (k, t, r))
                .collect();
            list.sort_by(|a, b| {
                (b.1.plays, b.1.heard)
                    .cmp(&(a.1.plays, a.1.heard))
                    .then_with(|| a.0.cmp(&b.0))
            });
            list.truncate(n);
            list.into_iter()
                .map(|(key, tally, rec)| {
                    let name = artist_keys(&rec)
                        .into_iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, n)| n.to_string())
                        .unwrap_or_default();
                    let record = Rc::unwrap_or_clone(rec);
                    Top {
                        tally,
                        record,
                        key,
                        name,
                    }
                })
                .collect()
        };
        let (lo, hi) = (from * DAY, to * DAY);
        let fresh = |s: &Seen| (lo..hi).contains(&s.first);
        let first_new_artist = index
            .artists
            .values()
            .filter(|(s, _)| fresh(s))
            .min_by_key(|(s, _)| s.first)
            .map(|(s, name)| (name.clone(), s.first));

        let streak = longest_run(&self.played);
        let busiest = self
            .by_day
            .iter()
            .map(|(&d, &h)| (d, h))
            .max_by_key(|&(d, h)| (h, d));
        let first = self.first.map(|(r, at)| (Rc::unwrap_or_clone(r), at));

        let peak_hour = (self.total.heard > 0).then(|| {
            (0..24u8)
                .max_by_key(|&h| {
                    let w: u64 = (0..3)
                        .map(|i| self.by_hour[(usize::from(h) + i) % 24])
                        .sum();
                    (w, std::cmp::Reverse(h))
                })
                .unwrap_or(0)
        });
        let peak_weekday = (self.total.heard > 0).then(|| {
            (0..7u8)
                .max_by_key(|&d| (self.by_weekday[usize::from(d)], std::cmp::Reverse(d)))
                .unwrap_or(0)
        });

        View {
            ask,
            from,
            to,
            today,
            nothing: index.is_empty(),
            total: self.total,
            artists_played,
            new_songs: index.songs.values().filter(|s| fresh(s)).count() as u32,
            new_artists: index.artists.values().filter(|(s, _)| fresh(s)).count() as u32,
            first_new_artist,
            slots: slots(ask.period, from, to, today, &self.by_day),
            // From the record's first day when it started inside the period: a month that began
            // before the first play doesn't count the days nothing was recorded.
            days_so_far: (to.min(today + 1) - from.max(index.first_day.unwrap_or(from))).max(1),
            songs: tops(self.songs, MAX_SONGS),
            artists: tops(self.artists, MAX_TILES),
            albums: tops(self.albums, MAX_TILES),
            by_hour: self.by_hour,
            by_weekday: self.by_weekday,
            peak_hour,
            peak_weekday,
            streak,
            busiest,
            first,
            brought_in: index.brought_in,
            first_day: index.first_day,
        }
    }
}

/// The view of `rows` (the period's lines, oldest first) for `ask`, with the all-time `index`.
pub fn compute(rows: &[PlayRecord], index: &Index, ask: Ask, now: Now) -> View {
    let (from, to) = range(ask, now, index.first_day);
    let mut acc = Acc::default();
    for r in rows {
        acc.push(r.clone());
    }
    acc.finish(index, ask, now, from, to)
}

/// The longest run of consecutive days in `days`: its first day and length.
fn longest_run(days: &HashSet<i64>) -> Option<(i64, u32)> {
    let mut best: Option<(i64, u32)> = None;
    for &d in days {
        if days.contains(&(d - 1)) {
            continue;
        }
        let mut n = 1;
        while days.contains(&(d + i64::from(n))) {
            n += 1;
        }
        if best.is_none_or(|(b, bn)| (n, d) > (bn, b)) {
            best = Some((d, n));
        }
    }
    best
}

/// The period's bars: days for a week or month, months for a year, and for all time months,
/// or years past three of them.
fn slots(period: Period, from: i64, to: i64, today: i64, by_day: &HashMap<i64, u64>) -> Vec<Slot> {
    match period {
        Period::Week | Period::Month => (from..to)
            .map(|day| Slot {
                day,
                unit: Unit::Day,
                heard: by_day.get(&day).copied().unwrap_or(0),
                future: day > today,
            })
            .collect(),
        Period::Year | Period::All => {
            let years = period == Period::All && civil(to - 1).0 - civil(from).0 >= 3;
            let (y, m, _) = civil(from);
            let mut d = if years {
                days_from_civil(y, 1, 1)
            } else {
                days_from_civil(y, m, 1)
            };
            let mut out = Vec::new();
            while d < to {
                if years {
                    out.push(Slot {
                        day: d,
                        unit: Unit::Year,
                        heard: 0,
                        future: d > today,
                    });
                    d = days_from_civil(civil(d).0 + 1, 1, 1);
                } else {
                    out.push(Slot {
                        day: d,
                        unit: Unit::Month,
                        heard: 0,
                        future: d > today,
                    });
                    d = next_month(d);
                }
            }
            for (&day, &heard) in by_day {
                if day < to {
                    let idx = out.partition_point(|s| s.day <= day);
                    if idx > 0 {
                        out[idx - 1].heard += heard;
                    }
                }
            }
            out
        }
    }
}

/// The song a line names, to play or open a menu on.
pub fn track(r: &PlayRecord) -> Track {
    Track {
        id: TrackId(r.id.clone()),
        title: r.title.clone(),
        artists: r
            .artists
            .iter()
            .map(|a| ArtistRef {
                id: a.id.clone().map(ArtistId),
                name: a.name.clone(),
            })
            .collect(),
        album: r.album.as_ref().map(|a| AlbumRef {
            id: AlbumId(a.id.clone()),
            title: a.title.clone(),
        }),
        duration: r.duration.map(|d| std::time::Duration::from_secs(d.into())),
        video_type: match r.kind {
            Kind::Song => VideoType::Song,
            Kind::MusicVideo => VideoType::MusicVideo,
            Kind::UserVideo => VideoType::UserVideo,
            Kind::Episode => VideoType::Episode,
            Kind::Other => VideoType::Other,
        },
        thumbnail: r.thumb.clone(),
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        explicit: false,
        library: None,
    }
}

struct Cache {
    dir: PathBuf,
    index: Index,
    /// The current month's lines, already filtered to local days `[from, to)`.
    month: Option<((i64, i64), Vec<PlayRecord>)>,
}

struct Shared {
    cache: Option<Cache>,
    /// Bumped on every `save` or `remove`, so a read done without the lock never caches a
    /// stale snapshot.
    rev: u64,
}

static CACHE: Mutex<Shared> = Mutex::new(Shared {
    cache: None,
    rev: 0,
});
/// Held by `with_cache` callers, so only one reads the files to build the index; `CACHE`
/// stays free meanwhile, and a play's `save` doesn't wait for the build.
static BUILD: Mutex<()> = Mutex::new(());

/// Drops the cached current-month rows so an idle/hidden app releases their memory.
/// The all-time index stays (compact, serves `counts_now`), and the month cache rebuilds
/// on the next Stats page open.
pub fn trim_cache() {
    if let Some(c) = CACHE.lock_or_recover().cache.as_mut() {
        c.month = None;
    }
}

/// `f` with the cache for `dir` and the write count, the index built first if it isn't.
fn with_cache<R>(dir: &Path, f: impl FnOnce(&mut Cache, u64) -> R) -> R {
    let _build = BUILD.lock_or_recover();
    let rev = {
        let shared = &mut *CACHE.lock_or_recover();
        match shared.cache.as_mut() {
            Some(c) if c.dir == dir => return f(c, shared.rev),
            _ => shared.rev,
        }
    };
    let mut index = Index::from_dir(dir);
    let shared = &mut *CACHE.lock_or_recover();
    if shared.rev != rev {
        // A save or remove landed during the read: read again, under the lock this time.
        index = Index::from_dir(dir);
    }
    let c = shared.cache.insert(Cache {
        dir: dir.to_path_buf(),
        index,
        month: None,
    });
    f(c, shared.rev)
}

/// The page's view of `ask` from the record in `dir`. Blocking: call it off the UI thread.
pub fn view(dir: &Path, ask: Ask, now: Now) -> View {
    if ask
        == (Ask {
            period: Period::Month,
            back: 0,
        })
    {
        let miss = with_cache(dir, |c, rev| {
            let (from, to) = range(ask, now, c.index.first_day);
            if let Some((r, rows)) = c.month.as_ref()
                && *r == (from, to)
            {
                return Ok(compute(rows, &c.index, ask, now));
            }
            Err((from, to, rev))
        });
        let (from, to, rev) = match miss {
            Ok(v) => return v,
            Err(m) => m,
        };
        let mut rows = Vec::new();
        stats::visit_range(dir, (from - 1) * DAY, (to + 1) * DAY, |r| {
            if (from * DAY..to * DAY).contains(&local(&r)) {
                rows.push(r);
            }
        });
        return with_cache(dir, |c, now_rev| {
            if now_rev == rev {
                c.month = Some(((from, to), rows));
                let cached = c.month.as_ref().map_or(&[][..], |m| m.1.as_slice());
                compute(cached, &c.index, ask, now)
            } else {
                compute(&rows, &c.index, ask, now)
            }
        });
    }

    let (from, to) = with_cache(dir, |c, _| range(ask, now, c.index.first_day));
    let mut acc = Acc::default();
    stats::visit_range(dir, (from - 1) * DAY, (to + 1) * DAY, |r| {
        if (from * DAY..to * DAY).contains(&local(&r)) {
            acc.push(r);
        }
    });
    with_cache(dir, |c, _| acc.finish(&c.index, ask, now, from, to))
}

/// The view of `ask` over `all` the lines there are (the demo set's).
pub fn view_of(all: &[PlayRecord], ask: Ask, now: Now) -> View {
    let index = Index::of(all);
    let (from, to) = range(ask, now, index.first_day);
    let mut acc = Acc::default();
    for r in all {
        if (from * DAY..to * DAY).contains(&local(r)) {
            acc.push(r.clone());
        }
    }
    acc.finish(&index, ask, now, from, to)
}

/// All-time plays and first play of a song, artist or album. Blocking (the first call reads
/// the whole record).
pub fn counts(dir: &Path, of: CountOf, key: &str) -> Option<Seen> {
    with_cache(dir, |c, _| c.index.get(of, key))
}

/// Builds the index for `dir` if it isn't, so `counts_now` answers at once (the song menu's
/// plays line is there on its opening frame). Blocking: call it off the UI thread.
pub fn warm(dir: &Path) {
    with_cache(dir, |_, _| ());
}

/// `counts`, if the index is built already; never blocks on the files.
pub fn counts_now(of: CountOf, key: &str) -> Option<Option<Seen>> {
    let shared = CACHE.try_lock().ok()?;
    shared.cache.as_ref().map(|c| c.index.get(of, key))
}

/// The lines brought in from ListenBrainz, and the newest one's local time.
pub fn brought_in(dir: &Path) -> (u32, Option<i64>) {
    with_cache(dir, |c, _| (c.index.brought_in, c.index.brought_in_last))
}

/// Appends `rows` to the record, and to the cache when it's built.
pub fn save(dir: &Path, rows: &[PlayRecord]) -> std::io::Result<()> {
    save_unless_stopped(dir, rows, None).map(|_| ())
}

/// Test cancellation under the same lock as Clear. Either these rows are in the
/// record when Clear runs, or the cancelled import leaves it alone.
pub(crate) fn save_unless_stopped(
    dir: &Path,
    rows: &[PlayRecord],
    stop: Option<&AtomicBool>,
) -> std::io::Result<bool> {
    let shared = &mut *CACHE.lock_or_recover();
    if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
        return Ok(false);
    }
    stats::append_all(dir, rows)?;
    shared.rev = shared.rev.wrapping_add(1);
    if let Some(c) = shared.cache.as_mut().filter(|c| c.dir == dir) {
        let mut scratch = Vec::new();
        for r in rows {
            let at = local(r);
            c.index.add_fields(
                at,
                r.src.is_some(),
                r.is_play(),
                r.song_key(),
                &r.artists,
                r.album.as_ref().map(|a| a.id.as_str()),
                &mut scratch,
            );
            if let Some(((from, to), month)) = c.month.as_mut()
                && (*from * DAY..*to * DAY).contains(&at)
            {
                month.push(r.clone());
            }
        }
    }
    Ok(true)
}

/// Appends `r`, a song just left, and drops the line kept while it played.
pub fn left(dir: &Path, r: &PlayRecord) -> std::io::Result<()> {
    save(dir, std::slice::from_ref(r))?;
    // Another song may play by now, when this one waited for its name.
    if stats::playing(dir).is_some_and(|p| p.same_listen(r)) {
        stats::forget_playing(dir)?;
    }
    Ok(())
}

/// At the start: the song a crash or a power cut left playing gets its line, if it has none
/// yet (the end came between its line and the kept one's removal). `true` when it was added.
/// One that can't be read stays for the next start.
pub fn recover(dir: &Path) -> std::io::Result<bool> {
    let kept = stats::playing_at_start(dir)?;
    let mut known = false;
    if let Some(r) = &kept {
        stats::visit_range(dir, r.start, r.start.saturating_add(1), |old| {
            known |= old.same_listen(r);
        });
        if !known {
            save(dir, std::slice::from_ref(r))?;
        }
    }
    stats::forget_playing(dir)?;
    Ok(kept.is_some() && !known)
}

/// Removes the lines `drop` picks (all of them: `stats::clear`), and forgets the cache.
pub fn remove(dir: &Path, drop: Option<&dyn Fn(&PlayRecord) -> bool>) -> std::io::Result<()> {
    let mut shared = CACHE.lock_or_recover();
    shared.cache = None;
    shared.rev = shared.rev.wrapping_add(1);
    match drop {
        None => stats::clear(dir),
        Some(f) => stats::retain(dir, f),
    }
}

/// A year and more of plays of `tracks`, for the demo snapshots: the same for the same day.
pub fn demo(tracks: &[Track], now: Now) -> Vec<PlayRecord> {
    let mut rows = Vec::new();
    if tracks.is_empty() {
        return rows;
    }
    let today = now.today();
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n.max(1)
    };
    for day in today - 420..=today {
        let weekend = (day + 3).rem_euclid(7) >= 5;
        let plays = 4 + next(if weekend { 22 } else { 14 }) + 4 * u64::from(day > today - 60);
        let mut at = day * DAY + 3600 * (7 + next(4) as i64 + if next(3) == 0 { 0 } else { 10 });
        for _ in 0..plays {
            // Earlier songs in the list come up more.
            let i = next(tracks.len() as u64).min(next(tracks.len() as u64)) as usize;
            let t = &tracks[i];
            let length = t.duration.map_or(200, |d| d.as_secs() as u32);
            let skipped = next(6) == 0;
            let heard = if skipped { 5 + next(20) as u32 } else { length };
            if at >= now.0 {
                break;
            }
            let mut r = PlayRecord {
                v: stats::VERSION,
                start: at,
                tz: 0,
                title: t.title.clone(),
                duration: Some(length),
                heard,
                end: if skipped {
                    stats::End::Next
                } else {
                    stats::End::Ended
                },
                thumb: t.thumbnail.clone(),
                id: t.id.0.clone(),
                ..PlayRecord::default()
            };
            r.artists = t
                .artists
                .iter()
                .map(|a| stats::Artist {
                    name: a.name.clone(),
                    id: a.id.as_ref().map(|i| i.0.clone()),
                })
                .collect();
            r.album = t.album.as_ref().map(|a| stats::Album {
                id: a.id.0.clone(),
                title: a.title.clone(),
            });
            rows.push(r);
            at += i64::from(heard) + 2;
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use featherplay_store::stats::Artist;

    fn row(id: &str, day: i64, hour: i64, heard: u32, artist: &str) -> PlayRecord {
        PlayRecord {
            v: stats::VERSION,
            start: day * DAY + hour * 3600,
            id: id.into(),
            title: id.into(),
            artists: vec![Artist {
                name: artist.into(),
                id: None,
            }],
            duration: Some(200),
            heard,
            ..PlayRecord::default()
        }
    }

    /// Weeks start on Monday; months and years step back across the year's turn.
    #[test]
    fn periods_step_back_through_the_calendar() {
        // Saturday 28 November 2026, noon.
        let now = Now(days_from_civil(2026, 11, 28) * DAY + 12 * 3600);
        let ask = |period, back| Ask { period, back };
        let d = days_from_civil;
        assert_eq!(
            range(ask(Period::Week, 0), now, None),
            (d(2026, 11, 23), d(2026, 11, 30))
        );
        assert_eq!(
            range(ask(Period::Month, 11), now, None),
            (d(2025, 12, 1), d(2026, 1, 1))
        );
        assert_eq!(
            range(ask(Period::Year, 1), now, None),
            (d(2025, 1, 1), d(2026, 1, 1))
        );
        let first = Some(d(2026, 10, 3));
        assert_eq!(
            range(ask(Period::All, 0), now, first),
            (d(2026, 10, 3), d(2026, 11, 29))
        );
    }

    /// A record that began today averages over today, not over the whole month so far.
    #[test]
    fn the_daily_average_counts_from_the_records_first_day() {
        // Saturday 28 November 2026, noon; the first play is this morning.
        let today = days_from_civil(2026, 11, 28);
        let now = Now(today * DAY + 12 * 3600);
        let rows = [row("a", today, 9, 600, "A"), row("b", today, 10, 600, "B")];
        let ask = Ask {
            period: Period::Month,
            back: 0,
        };
        assert_eq!(view_of(&rows, ask, now).days_so_far, 1);
    }

    /// The figures, the new songs and artists, the run of days and the bars to come.
    #[test]
    fn a_month_counts_plays_new_songs_and_its_longest_run() {
        let nov = days_from_civil(2026, 11, 1);
        let now = Now((nov + 27) * DAY + 12 * 3600);
        let all = [
            row("old", nov - 40, 9, 200, "X"),
            row("old", nov + 2, 20, 200, "X"),
            row("new", nov + 3, 21, 200, "Y"),
            row("new", nov + 4, 21, 40, "Y"),
            row("skip", nov + 4, 22, 10, "Z"),
        ];
        let v = view_of(&all, Ask::default(), now);
        assert_eq!((v.from, v.to), (nov, nov + 30));
        assert_eq!(v.total.plays, 3);
        assert_eq!((v.new_songs, v.new_artists, v.artists_played), (1, 1, 2));
        assert_eq!(v.first_new_artist.as_ref().map(|a| a.0.as_str()), Some("Y"));
        assert_eq!(v.streak, Some((nov + 2, 3)));
        assert_eq!(
            v.songs
                .iter()
                .map(|t| t.record.id.as_str())
                .collect::<Vec<_>>(),
            ["new", "old"]
        );
        assert_eq!(v.slots.len(), 30);
        assert_eq!(v.slots[4].heard, 50);
        assert!(v.slots[28].future && !v.slots[27].future);
        assert_eq!(v.steps(v.ask, v.from), [true, false]);
        let first = Ask { back: 2, ..v.ask };
        assert_eq!(
            v.steps(first, range(first, now, v.first_day).0),
            [false, true]
        );
        assert_eq!(v.peak_hour, Some(20));
    }

    /// All time over three years and more is one bar a year.
    #[test]
    fn all_time_past_three_years_is_years() {
        let now = Now(days_from_civil(2026, 11, 28) * DAY);
        let all = [row("a", days_from_civil(2022, 6, 1), 9, 200, "X")];
        let v = view_of(
            &all,
            Ask {
                period: Period::All,
                back: 0,
            },
            now,
        );
        assert_eq!(v.slots.len(), 5);
        assert!(v.slots.iter().all(|s| s.unit == Unit::Year));
        assert_eq!(v.slots[0].heard, 200);
    }

    #[test]
    fn streaming_view_matches_compute_and_trim_cache_preserves_index() {
        let dir = crate::test_home("stats-stream");
        let nov = days_from_civil(2026, 11, 1);
        let now = Now((nov + 27) * DAY + 12 * 3600);
        let all = vec![
            row("old", nov - 40, 9, 200, "X"),
            row("old", nov + 2, 20, 200, "X"),
            row("new", nov + 3, 21, 200, "Y"),
            row("new", nov + 4, 21, 40, "Y"),
            row("skip", nov + 4, 22, 10, "Z"),
        ];
        save(&dir, &all).expect("save");
        for period in [Period::Week, Period::Month, Period::Year, Period::All] {
            let ask = Ask { period, back: 0 };
            let expected = view_of(&all, ask, now);
            let actual = view(&dir, ask, now);
            assert_eq!(actual, expected, "period {period:?}");
        }
        // `trim_cache` clears month rows while keeping the all-time index intact.
        trim_cache();
        assert_eq!(
            counts_now(CountOf::Song, "new").flatten().map(|s| s.plays),
            Some(2)
        );
        let rebuilt = view(&dir, Ask::default(), now);
        assert_eq!(rebuilt, view_of(&all, Ask::default(), now));
    }

    /// `warm` builds the index, so `counts_now` answers without reading the files.
    #[test]
    fn warm_lets_counts_now_answer() {
        let dir = crate::test_home("stats-warm");
        let day = days_from_civil(2026, 11, 1);
        save(
            &dir,
            &[row("a", day, 9, 200, "X"), row("a", day + 1, 9, 200, "X")],
        )
        .expect("save");
        CACHE.lock_or_recover().cache = None;
        assert_eq!(counts_now(CountOf::Song, "a"), None);
        warm(&dir);
        assert_eq!(
            counts_now(CountOf::Song, "a").flatten().map(|s| s.plays),
            Some(2)
        );
    }

    /// A play's `save` goes through while the index is being built, and the build counts it.
    #[test]
    fn save_does_not_wait_for_the_index_build() {
        let dir = crate::test_home("stats-build");
        let day = days_from_civil(2026, 11, 1);
        save(&dir, &[row("a", day, 9, 200, "X")]).expect("save");
        CACHE.lock_or_recover().cache = None;
        let build = BUILD.lock_or_recover();
        let warming = std::thread::spawn({
            let dir = dir.to_path_buf();
            move || warm(&dir)
        });
        save(&dir, &[row("a", day + 1, 9, 200, "X")]).expect("save");
        drop(build);
        warming.join().expect("warm");
        assert_eq!(
            counts_now(CountOf::Song, "a").flatten().map(|s| s.plays),
            Some(2)
        );
    }

    /// The song a crash left playing gets its line once, whatever moment the end came at.
    #[test]
    fn a_song_cut_short_is_added_once() {
        let dir = crate::test_home("cut-short").join("stats");
        let r = row("a", days_from_civil(2026, 12, 23), 9, 120, "A");
        let rows = || stats::load(&dir, i64::MIN, i64::MAX);
        assert!(!recover(&dir).unwrap());

        stats::keep_playing(&dir, &r).unwrap();
        assert!(recover(&dir).unwrap());
        assert_eq!(rows(), std::slice::from_ref(&r));
        assert!(!recover(&dir).unwrap());

        // Ended between the song's own line and the kept one's removal.
        stats::keep_playing(&dir, &r).unwrap();
        assert!(!recover(&dir).unwrap());
        assert_eq!((rows().len(), stats::playing(&dir)), (1, None));

        // Left as usual: one line, the last word on it, and nothing kept.
        let next = |heard| row("b", days_from_civil(2026, 12, 23), 10, heard, "B");
        stats::keep_playing(&dir, &next(20)).unwrap();
        left(&dir, &next(31)).unwrap();
        assert!(!recover(&dir).unwrap());
        assert_eq!(rows(), [r.clone(), next(31)]);

        // A song named late doesn't take the one playing by then along.
        stats::keep_playing(&dir, &r).unwrap();
        left(&dir, &next(31)).unwrap();
        assert_eq!(stats::playing(&dir), Some(r));
    }

    /// The start waits for another program that has the kept song open. One that doesn't let
    /// go costs nothing either: the song stays for the next start, and no other replaces it.
    #[cfg(windows)]
    #[test]
    fn a_song_cut_short_waits_for_another_program() {
        use std::os::windows::fs::OpenOptionsExt;

        let home = crate::test_home("cut-short-held");
        let r = |id| row(id, days_from_civil(2026, 12, 23), 9, 120, "A");
        let hold = |dir: &Path| {
            stats::keep_playing(dir, &r("a")).unwrap();
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(dir.join("playing.json"))
                .unwrap()
        };
        let rows = |dir: &Path| stats::load(dir, i64::MIN, i64::MAX);

        let dir = home.join("a-moment");
        let open = hold(&dir);
        let let_go = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(open);
        });
        assert!(recover(&dir).unwrap());
        assert_eq!(rows(&dir), [r("a")]);
        let_go.join().unwrap();

        let dir = home.join("longer");
        let open = hold(&dir);
        assert!(recover(&dir).is_err());
        drop(open);
        stats::keep_playing(&dir, &r("b")).unwrap();
        left(&dir, &r("b")).unwrap();
        assert_eq!(stats::playing(&dir), Some(r("a")));
        assert_eq!(rows(&dir), [r("b")]);
    }
}
