//! Requests and provider ranking stay off the UI thread. A matching line-timed
//! recording is the reference even when a faster word-timed source arrives first.
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use tokio::sync::oneshot;

use featherplay_controller::{catalog::Source, task};
use featherplay_core::{
    i18n,
    model::{Track, TrackId, VideoType},
};
use featherplay_lyrics::{
    Line, Lyrics as Text, Part, WordLine, agree, enrich,
    enrich::already_in_target,
    lrc::MAX_LINE,
    lrclib::{self, LrcLib, Record},
    parallel::{self, Companion},
    unison,
};
use featherplay_store::LyricsPick;
use featherplay_ytm::{SongLyrics, TimedLine};

use super::{Job, Request, online};
use crate::State;
use crate::messages::{Message, Topic};

pub(super) static LIBRARY: LazyLock<Option<LrcLib>> = LazyLock::new(|| LrcLib::new().ok());
pub(super) const DEMO_RECORD: u64 = 1;
/// How long YouTube Music's lines for a slowed or sped-up version may wait for LRCLIB to say
/// whose times they have. After it they show as they are.
const VERSION_CHECK: Duration = Duration::from_secs(5);
/// Limit Unison's own requests, never the check of an answer in hand.
const UNISON_WAIT: Duration = Duration::from_secs(6);
/// Once we can show lyrics, wait only this much longer for word timing.
const WORD_GRACE: Duration = Duration::from_secs(2);
/// YouTube Music gets a second opinion only after LRCLIB. If there are
/// already playable words, a late opinion must not replace them mid-song.
const SONG_CHECK: Duration = Duration::from_secs(5);
/// How long after an outage LRCLIB is asked once more.
const AGAIN: Duration = Duration::from_secs(60);

#[derive(Clone, Default)]
pub(super) struct Sheet {
    pub lines: Vec<Line>,
    pub plain: Vec<String>,
    copied: Vec<Line>,
    pub words: Vec<Vec<Part>>,
    /// From the file, never put in the service's per-song answer cache.
    pub companion: Option<Companion>,
    pub credit: String,
    pub url: Option<String>,
    pub by: Option<(String, Option<String>)>,
    pub record: Option<u64>,
    pub from_song: bool,
    pub picked: bool,
    pub failed: bool,
    /// It failed because LRCLIB didn't answer, though the song's own service did.
    pub outage: bool,
    /// A provider failed or ran out of time. Ask again on the next play.
    pub retry_words: bool,
}

impl Sheet {
    pub fn failed() -> Self {
        Self {
            failed: true,
            ..Self::default()
        }
    }

    /// Its words, once everyone has answered and nobody has better ones.
    pub fn settled(&self) -> Self {
        Self {
            failed: false,
            outage: false,
            ..self.clone()
        }
    }

    /// 2 with times, 1 without, 0 with no words.
    pub fn rank(&self) -> u8 {
        if self.lines.is_empty() {
            u8::from(!self.plain.is_empty())
        } else {
            2
        }
    }

    pub fn tappable(&self) -> &[Line] {
        if self.lines.is_empty() {
            &self.copied
        } else {
            &self.lines
        }
    }

    /// Only pronunciations verified by the parallel-text parser. A translation
    /// on the same clock is a separate line and leaves this slot empty.
    pub(super) fn local_reading(&self, index: usize) -> Option<&str> {
        self.companion
            .as_ref()?
            .rows
            .get(index)?
            .as_deref()
            .filter(|s| !s.trim().is_empty())
    }

    // Word sources give us playback times. An offset or an early first
    // word can put two distinct lines at the same time. Keep both.
    fn timed(lines: Vec<WordLine>, credit: String) -> Self {
        let timed = featherplay_lyrics::words::has_words(&lines);
        let (lines, words) = lines
            .into_iter()
            .map(|line| {
                (
                    Line {
                        start: line.start,
                        text: line.text,
                    },
                    line.parts,
                )
            })
            .unzip();
        Self {
            lines,
            words: if timed { words } else { Vec::new() },
            credit,
            ..Self::default()
        }
    }

    fn library(
        (text, companion): (Text, Option<Companion>),
        id: Option<u64>,
        file: Option<&str>,
        words: bool,
        length: Option<Duration>,
    ) -> Self {
        let credit = featherplay_core::tr!("Lyrics from LRCLIB").to_string();
        let mut sheet = match text {
            Text::Synced(lines) => {
                let lines_script = enrich::Script::of(lines.iter().map(|l| l.text.as_str()));
                if (words || file.is_some_and(enrich::has_non_latin))
                    && let Some(mut timed) = file
                        .and_then(featherplay_lyrics::words::parse_lyricsfile)
                        .map(|parts| Self::timed(parts, credit.clone()))
                    && (words
                        || enrich::Script::of(timed.lines.iter().map(|l| l.text.as_str()))
                            .more_native_than(lines_script))
                    && lrclib::plausible_timing(&timed.lines, length)
                    && agree::same_words(&timed.lines, &lines)
                    && !loses_script(lines.iter().map(|l| l.text.as_str()), &timed.lines)
                {
                    if !words {
                        timed.words.clear();
                        timed.companion = companion
                            .and_then(|c| c.for_lines(&lines, &timed.lines))
                            .or_else(|| parallel::separate(&mut timed.lines));
                    } else {
                        timed.companion = companion.and_then(|c| c.for_lines(&lines, &timed.lines));
                    }
                    timed
                } else {
                    Self {
                        lines,
                        companion,
                        credit,
                        ..Self::default()
                    }
                }
            }
            Text::Plain(text) => Self {
                plain: plain(&text),
                companion,
                credit,
                ..Self::default()
            },
        };
        sheet.record = id;
        sheet
    }
}

/// The lines of a plain text. One longer than a song's is cut into pieces of that length: laid
/// out whole, it would keep the window busy.
fn plain(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for mut line in text.lines() {
        while let Some((at, _)) = line.char_indices().nth(MAX_LINE) {
            lines.push(line[..at].into());
            line = &line[at..];
        }
        lines.push(line.into());
    }
    lines
}

/// The record picked for the song, when its word timing is wanted and wasn't asked for yet.
pub(super) fn unasked(pick: Option<&LyricsPick>, key: &Request) -> Option<u64> {
    match pick? {
        LyricsPick::Lrclib {
            id,
            synced: Some(_),
            lyricsfile: None,
            ..
        } if key.library && key.words && key.online => Some(*id),
        _ => None,
    }
}

/// The record's word timing, empty when LRCLIB has none; `None` when it didn't answer.
pub(super) async fn word_file(client: &LrcLib, record: u64) -> Option<Arc<str>> {
    let record = client.record(record).await.ok()?;
    Some(record.and_then(|r| r.lyricsfile).unwrap_or_default())
}

pub(super) fn chosen(pick: Option<LyricsPick>, key: &Request) -> Option<Sheet> {
    match pick? {
        LyricsPick::None => Some(Sheet {
            picked: true,
            ..Sheet::default()
        }),
        LyricsPick::Lrclib {
            id,
            synced,
            plain,
            lyricsfile,
        } if key.library => {
            let record = Record {
                synced_lyrics: synced,
                plain_lyrics: plain,
                ..Record::default()
            };
            let mut selected = Sheet::library(
                record.with_companion()?,
                Some(id),
                lyricsfile.as_deref(),
                key.words,
                None,
            );
            selected.picked = true;
            Some(selected)
        }
        _ => None,
    }
}

pub(super) async fn fetch(
    source: Arc<Source>,
    track: Track,
    key: Request,
    pick: Option<LyricsPick>,
) -> Sheet {
    if let Some(selected) = chosen(pick, &key) {
        return selected;
    }
    if let Source::Fixtures(f) = &*source {
        let f = f.clone();
        return match task::blocking(move || f.demo_lyrics(&track.id)).await {
            Ok(Ok(Some((lines, credit)))) => Sheet {
                lines,
                credit,
                record: Some(DEMO_RECORD),
                ..Sheet::default()
            },
            Ok(Ok(None)) => Sheet::default(),
            _ => Sheet::failed(),
        };
    }
    // A probe never reaches any HTTP client, even if its catalog changes.
    if !online(&source) {
        return Sheet::failed();
    }
    let another_speed = lrclib::at_another_speed(&track.display_title());
    best(
        key.words.then(|| unison(&track)),
        |waiting| reference(&source, &track, &key, waiting),
        another_speed,
        track.duration,
    )
    .await
}

/// Return one decision. Only playable words can shorten the second opinion.
async fn best<R: Future<Output = Sheet>>(
    words: Option<impl Future<Output = Result<Option<Sheet>, ()>>>,
    reference: impl FnOnce(oneshot::Receiver<()>) -> R,
    another_speed: bool,
    length: Option<Duration>,
) -> Sheet {
    let (ready, waiting) = oneshot::channel();
    let reference = reference(waiting);
    let Some(words) = words else {
        drop(ready);
        return reference.await;
    };
    let words = async {
        let answer = tokio::time::timeout(UNISON_WAIT, words)
            .await
            .unwrap_or(Err(()))
            .map(|w| w.filter(|w| lrclib::plausible_timing(&w.lines, length)));
        if matches!(answer, Ok(Some(_))) {
            let _ = ready.send(());
        } else {
            drop(ready);
        }
        answer
    };
    tokio::pin!(words, reference);
    let (words, reference) = tokio::select! {
        result = &mut reference => {
            let words = if result.rank() > 0 {
                tokio::time::timeout(WORD_GRACE, words).await.unwrap_or(Err(()))
            } else {
                words.await
            };
            (words, result)
        }
        result = &mut words => (result, reference.await),
    };
    let Ok(words) = words else {
        return Sheet {
            failed: reference.failed || reference.rank() == 0,
            retry_words: true,
            ..reference
        };
    };
    let Some(mut sheet) = words.filter(|w| matches_reference(w, &reference, another_speed)) else {
        return reference;
    };
    sheet.retry_words = reference.retry_words;
    if sheet.companion.is_none()
        && let Some(other) = &reference.companion
        && let Some(other) = other.for_lines(&reference.lines, &sheet.lines)
    {
        sheet.companion = Some(other);
    }
    sheet
}

/// Keep the original script even when a pronunciation has matching starts.
/// Compare native letter counts first so a different line wrap still matches.
fn loses_script<'a>(reference: impl Iterator<Item = &'a str> + Clone, candidate: &[Line]) -> bool {
    let original = enrich::Script::of(reference.clone());
    let lines = candidate.iter().map(|l| l.text.as_str());
    let offered = enrich::Script::of(lines.clone());
    if !original.more_native_than(offered) {
        return false;
    }
    if original.native_lines * 2 > original.sung_lines {
        return true;
    }

    // A mostly Latin song can have extra translations. Dropping them adds
    // no Latin words. A reading adds at least one per missing original line.
    // Count repeats, ignoring line breaks, punctuation and case.
    fn latin_words(line: &str) -> impl Iterator<Item = String> + '_ {
        line.split(|c: char| !c.is_alphabetic())
            .filter(|word| !word.is_empty() && !enrich::has_non_latin(word))
            .map(str::to_lowercase)
    }
    let mut known = HashMap::<_, usize>::new();
    for word in reference.flat_map(latin_words) {
        *known.entry(word).or_default() += 1;
    }
    let missing = original
        .native_lines
        .saturating_sub(offered.native_lines)
        .max(1);
    let mut added = 0;
    for word in lines.flat_map(latin_words) {
        if let Some(count) = known.get_mut(&word)
            && *count > 0
        {
            *count -= 1;
        } else {
            added += 1;
            if added >= missing {
                return true;
            }
        }
    }
    false
}

/// A slowed or sped-up version with copied times stands alone. A timing
/// tapped on those lines would not fit another set of words.
fn matches_reference(words: &Sheet, reference: &Sheet, another_speed: bool) -> bool {
    if !reference.copied.is_empty()
        && (another_speed || lrclib::same_timing(&reference.copied, &words.lines))
    {
        return false;
    }
    let timed = reference.lines.iter().map(|l| l.text.as_str());
    let plain = reference.plain.iter().map(String::as_str);
    !loses_script(timed, &words.lines)
        && !loses_script(plain, &words.lines)
        && agree::agrees(&words.lines, &reference.lines)
}

/// The song's own timed lines from YouTube Music, or their words when the times are those of
/// the original it is a slowed or sped-up version of. The lines behind the words stay the same:
/// they are what a saved fit was tapped on. An LRCLIB that just `failed` isn't asked again.
async fn own_lines(
    mut lines: Vec<Line>,
    credit: String,
    track: &Track,
    library: Option<&LrcLib>,
    failed: bool,
) -> Sheet {
    let companion = parallel::separate(&mut lines);
    if !lines.iter().any(|line| !line.text.trim().is_empty()) {
        return Sheet::default();
    }
    let artists: Vec<String> = track.artists.iter().map(|a| a.name.clone()).collect();
    let copied = LrcLib::copied_times(
        library.filter(|_| !failed),
        &track.display_title(),
        &artists,
        track.duration,
        &lines,
        tokio::time::sleep(VERSION_CHECK),
    )
    .await;
    let mut sheet = Sheet {
        companion,
        credit,
        from_song: true,
        ..Sheet::default()
    };
    if copied {
        sheet.plain = lines.iter().map(|line| line.text.clone()).collect();
        sheet.copied = lines;
    } else if lrclib::plausible_timing(&lines, track.duration) {
        sheet.lines = lines;
    } else {
        sheet.plain = lines.into_iter().map(|line| line.text).collect();
    }
    sheet
}

/// What LRCLIB has for the song. An error when it doesn't answer.
async fn library(
    client: Option<&LrcLib>,
    track: &Track,
    words: bool,
    retry: impl FnOnce() -> bool,
) -> Result<Option<Sheet>, lrclib::Error> {
    let artist = track.artists.first();
    let query = lrclib::Query {
        title: track.display_title().into_owned(),
        artist: artist.map(|a| a.name.clone()).unwrap_or_default(),
        album: track.album.as_ref().map(|a| a.title.clone()),
        duration: track.duration,
    };
    let found = client
        .ok_or_else(|| lrclib::Error::Network("client unavailable".into()))?
        .find_with_retry(&query, retry)
        .await?;
    let lrclib::Lookup::Found {
        lyrics,
        companion,
        id,
        lyricsfile,
        copied_timing,
        ..
    } = found
    else {
        return Ok(None);
    };
    let mut sheet = Sheet::library(
        (lyrics, companion),
        id,
        lyricsfile.as_deref(),
        words,
        track.duration,
    );
    if sheet.lines.is_empty() {
        sheet.copied = copied_timing.unwrap_or_default();
    }
    Ok(Some(sheet))
}

/// Ask an LRCLIB that was out once more, after a while.
async fn library_later(
    client: Option<&LrcLib>,
    track: &Track,
    words: bool,
) -> Result<Option<Sheet>, lrclib::Error> {
    tokio::time::sleep(AGAIN).await;
    library(client, track, words, || true).await
}

/// The song that shows tries LRCLIB once more by itself, and nothing else.
pub(super) fn again_later(s: &mut State) {
    let source = s.source();
    let (Some(key), Some(track)) = (&s.lyrics.request, s.current()) else {
        return;
    };
    let (words, track, post) = (key.words, track.clone(), s.post());
    let generation = s.lyrics.generation;
    s.lyrics.later = Some(Job(task::boxed_on(&s.transport.runtime, async move {
        let client = LIBRARY.as_ref().filter(|_| online(&source));
        let Ok(found) = library_later(client, &track, words).await else {
            return;
        };
        post.send(move |s: &mut State| {
            if s.lyrics.generation == generation {
                came_back(s, found);
            }
        });
    })));
}

/// A retry can fill an empty panel, never replace lyrics already shown.
pub(super) fn came_back(s: &mut State, found: Option<Sheet>) {
    let Some(old) = &s.lyrics.sheet else { return };
    if old.rank() == 0 {
        let sheet = found.unwrap_or_else(|| old.settled());
        super::install(s, sheet.into(), true);
    }
}

/// The five seconds start when the song lookup starts. Without Unison,
/// even a slow answer is worth waiting for. Drop a late request when
/// the check ends so it cannot change the lyrics after they appear.
async fn second_opinion(
    waiting: oneshot::Receiver<()>,
    song: impl Future<Output = Sheet>,
) -> Option<Sheet> {
    tokio::pin!(song);
    let deadline = tokio::time::Instant::now() + SONG_CHECK;
    let answer = tokio::time::timeout_at(deadline, &mut song).await;
    // The timer and the answer may both be ready after a delayed poll.
    // Even then a late answer is useful only without playable words.
    if (answer.is_err() || tokio::time::Instant::now() > deadline) && waiting.await.is_ok() {
        return None;
    }
    Some(match answer {
        Ok(sheet) => sheet,
        Err(_) => song.await,
    })
}

async fn reference(
    source: &Source,
    track: &Track,
    key: &Request,
    waiting: oneshot::Receiver<()>,
) -> Sheet {
    let mut fallback = None;
    let mut failure = None;
    if key.library {
        match library(LIBRARY.as_ref(), track, key.words, || waiting.is_empty()).await {
            Ok(Some(sheet)) if !sheet.lines.is_empty() => return sheet,
            Ok(sheet) => fallback = sheet,
            Err(error) => failure = Some(error),
        }
    }
    let failed = failure.is_some();
    let mut sheet = second_opinion(waiting, async {
        match source.lyrics(&track.id).await {
            Ok(Some(SongLyrics::Timed(t))) => {
                let line = |line: TimedLine| Line {
                    start: line.start,
                    text: line.text,
                };
                let lines = t.lines.into_iter().map(line).collect();
                let library = LIBRARY.as_ref().filter(|_| key.library);
                let credit = t.source.unwrap_or_default();
                let own = own_lines(lines, credit, track, library, failed).await;
                if own.rank() == 0 {
                    fallback
                        .take()
                        .unwrap_or_else(|| without_times(Some(None), failed))
                } else {
                    own
                }
            }
            result => fallback
                .take()
                .unwrap_or_else(|| without_times(result.ok(), failed)),
        }
    })
    .await
    .or(fallback)
    .unwrap_or_default();
    if matches!(failure, Some(lrclib::Error::RateLimited)) {
        // Never start the visible panel's one-minute outage retry on a 429.
        sheet.outage = false;
        sheet.retry_words = true;
    }
    sheet
}

/// What is left when nobody has timed lines: what the song's own service
/// answered, if it did, and whether LRCLIB was `out`.
fn without_times(own: Option<Option<SongLyrics>>, out: bool) -> Sheet {
    let mut sheet = match own {
        Some(Some(SongLyrics::Plain(p))) => Sheet {
            plain: plain(&p.text),
            credit: p.source.unwrap_or_default(),
            from_song: true,
            ..Sheet::default()
        },
        Some(None) => Sheet::default(),
        _ => return Sheet::failed(),
    };
    (sheet.failed, sheet.outage) = (out, out);
    sheet
}

async fn unison(track: &Track) -> Result<Option<Sheet>, ()> {
    static CLIENT: LazyLock<Option<unison::Unison>> = LazyLock::new(|| unison::Unison::new().ok());
    let song = track
        .artists
        .first()
        .filter(|_| track.video_type == VideoType::MusicVideo)
        .map(|artist| unison::SongQuery {
            song: featherplay_core::scrobble::clean_title(&track.title, track.video_type),
            artist: artist.name.clone(),
            album: track.album.as_ref().map(|a| a.title.clone()),
            duration: track.duration,
        });
    let lookup = CLIENT
        .as_ref()
        .ok_or(())?
        .find_track(&track.id.0, song.as_ref());
    unison_sheet(&track.id.0, lookup.await)
}

fn unison_sheet(
    id: &str,
    lookup: Result<unison::Lookup, unison::Error>,
) -> Result<Option<Sheet>, ()> {
    let unison::Lookup::Words {
        lines,
        video,
        submitter,
        curator,
        ..
    } = lookup.map_err(drop)?
    else {
        return Ok(None);
    };
    let mut sheet = Sheet::timed(
        lines,
        featherplay_core::tr!("Lyrics from Unison").to_string(),
    );
    sheet.url = unison::song_page(video.as_deref().unwrap_or(id));
    sheet.by = submitter.map(|name| (name, curator.as_deref().and_then(unison::curator_page)));
    Ok(Some(sheet))
}

/// What stands under a line: its translation into a language, or how it is read
/// in Latin letters.
type Language = Option<&'static str>;
pub(super) type Rows = Arc<[Option<String>]>;
/// Answers by line text. An empty answer is cached only when confirmed.
type Known = HashMap<String, Option<String>>;

/// Translations and romanizations have nothing to do with each other: each has
/// a request of its own, and the rows are always laid from the answers so far.
#[derive(Default)]
pub(super) struct Decorations {
    pub revision: u64,
    pub readings: u64,
    pub translated: Rows,
    pub romanized: Rows,
    /// What the rows were laid for, and whether what lacked was asked for then.
    laid: Option<(bool, Wanted, Option<Wanted>)>,
    /// The language of the translations that show.
    said: Language,
    /// What is asked for now, or failed and isn't asked again for these lines.
    /// Each has a number, and only its own answer counts.
    jobs: HashMap<Language, (u64, Option<Job>)>,
    /// One short notice per song. After a second failure the same button
    /// must still let the listener turn the setting off.
    notified: bool,
    retried: HashSet<Language>,
    unchanged: bool,
    /// None until there is an answer. One usable reading keeps the switch
    /// available even if a later request missed some of the other lines.
    has_reading: Option<bool>,
    #[cfg(feature = "probe")]
    pub(super) preview_pause: bool,
    count: u64,
    /// The last one that was asked for before the lines changed.
    turned: u64,
    answers: VecDeque<(TrackId, HashMap<Language, Known>)>,
}

type Wanted = (Language, bool);

impl Decorations {
    /// Another song, or no one sees it. What was answered is kept.
    pub fn clear(&mut self) {
        *self = Self {
            revision: self.revision.wrapping_add(1),
            answers: std::mem::take(&mut self.answers),
            count: self.count,
            ..Self::default()
        };
    }

    /// Other lines for this song.
    pub fn turn(&mut self) {
        self.retried.clear();
        self.unchanged = false;
        self.has_reading = None;
        self.revision = self.revision.wrapping_add(1);
        (self.laid, self.translated, self.romanized) = Default::default();
        self.turned = self.count;
        self.jobs.retain(|_, (_, job)| job.is_some());
    }

    pub fn forget(&mut self) {
        self.answers.clear();
    }

    fn known(&self, song: &TrackId, kind: Language) -> Option<&Known> {
        let (_, kinds) = self.answers.iter().find(|(id, _)| id == song)?;
        kinds.get(&kind)
    }

    pub fn learn(
        &mut self,
        song: &TrackId,
        kind: Language,
        asked: &[String],
        answers: Vec<Option<String>>,
        unresolved: &[usize],
    ) {
        let at = self.answers.iter().position(|(id, _)| id == song);
        let old = at.and_then(|at| self.answers.remove(at));
        let mut kinds = old.map(|(_, kinds)| kinds).unwrap_or_default();
        let known: &mut Known = kinds.entry(kind).or_default();
        known.extend(
            asked
                .iter()
                .zip(answers)
                .enumerate()
                .filter(|(i, (line, _))| !line.is_empty() && unresolved.binary_search(i).is_err())
                .map(|(_, (line, answer))| (same_text(line), answer)),
        );
        if self.answers.len() >= 64 {
            self.answers.pop_front();
        }
        self.answers.push_back((song.clone(), kinds));
        if kind.is_none() {
            self.readings = self.readings.wrapping_add(1);
        }
        self.laid = None;
    }

    /// The lines without an answer, with the others blank. None if there are none.
    fn lacks(
        &self,
        song: &TrackId,
        kind: Language,
        sheet: &Sheet,
        lines: &[String],
    ) -> Option<Vec<String>> {
        let known = self.known(song, kind);
        let asks = |(i, line): (usize, &String)| {
            !line.trim().is_empty()
                && (kind.is_some()
                    || (sheet.local_reading(i).is_none() && enrich::has_non_latin(line)))
                && known.is_none_or(|known| !known.contains_key(&same_text(line)))
        };
        lines.iter().enumerate().any(asks).then(|| {
            let ask = |(i, line): (usize, &String)| {
                if asks((i, line)) {
                    line.clone()
                } else {
                    String::new()
                }
            };
            lines.iter().enumerate().map(ask).collect()
        })
    }

    fn reading<'a>(
        &'a self,
        song: &TrackId,
        sheet: &'a Sheet,
        i: usize,
        line: &str,
    ) -> Option<&'a str> {
        Self::matched(self.known(song, None), sheet, i, line).flatten()
    }

    /// An empty answer is different from a line no one has looked up yet.
    fn matched<'a>(
        readings: Option<&'a Known>,
        sheet: &'a Sheet,
        i: usize,
        line: &str,
    ) -> Option<Option<&'a str>> {
        sheet
            .local_reading(i)
            .map(Some)
            .or_else(|| Some(readings?.get(&same_text(line))?.as_deref()))
    }

    /// The versions of one song share a store. This drops the lines of others
    /// before they pile up.
    fn trim(&mut self, song: &TrackId, lines: &[String]) {
        const MOST: usize = 1000;
        let kinds = self.answers.iter_mut().filter(|(id, _)| id == song);
        for known in kinds.flat_map(|(_, kinds)| kinds.values_mut()) {
            if known.len() > MOST {
                let lines: HashSet<_> = lines.iter().map(|line| same_text(line)).collect();
                known.retain(|line, _| lines.contains(line));
            }
        }
    }

    /// Lay the rows for these lines. Those in another language stay until this
    /// one has an answer.
    fn lay(
        &mut self,
        song: &TrackId,
        sheet: &Sheet,
        lines: &[String],
        target: Language,
        romanize: bool,
    ) {
        let found = |kind: Language| -> Option<(Rows, bool)> {
            let known = self.known(song, kind)?;
            let (mut matched, mut changed) = (false, false);
            let rows = lines
                .iter()
                .map(|line| {
                    let answer = known.get(&same_text(line))?;
                    matched = true;
                    changed |= answer.is_some();
                    answer.clone()
                })
                .collect();
            matched.then_some((rows, !changed))
        };
        let kept = || Some((self.said, found(Some(self.said?))?));
        let (said, (translated, unchanged)) = target
            .and_then(|_| found(target).map(|rows| (target, rows)).or_else(kept))
            .unwrap_or_default();
        let readings = self.known(song, None);
        let (mut blank, mut read) = (false, false);
        let romanized = if romanize && (sheet.companion.is_some() || readings.is_some()) {
            lines
                .iter()
                .enumerate()
                .map(|(i, line)| {
                    let row = Self::matched(readings, sheet, i, line)?;
                    blank |= row.is_none();
                    read |= row.is_some();
                    row.map(str::to_owned)
                })
                .collect()
        } else {
            Rows::default()
        };
        if (&translated, &romanized) != (&self.translated, &self.romanized) {
            self.revision = self.revision.wrapping_add(1);
        }
        self.unchanged = unchanged && said == target;
        self.has_reading = (blank || read).then_some(read);
        (self.said, self.translated, self.romanized) = (said, translated, romanized);
    }
}

/// A line as it is matched across versions: in lower case, with single spaces.
fn same_text(line: &str) -> String {
    let words: Vec<_> = line.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

pub(crate) fn language(target: &str) -> &'static str {
    let supported = |code: &str| {
        i18n::languages()
            .iter()
            .map(|l| l.code)
            .find(|&lang| lang != "qps-ploc" && lang == code)
    };
    if target == "en" {
        "en"
    } else {
        supported(target)
            .or_else(|| supported(i18n::selected()))
            .unwrap_or("en")
    }
}

/// The language for translations and whether to romanize, as the settings say.
fn chosen_kinds(s: &State) -> (Language, bool) {
    let set = &s.settings;
    let target =
        (set.lyrics && set.lyrics_translation).then(|| language(&set.lyrics_translation_target));
    (target, set.lyrics && set.lyrics_romanization)
}

/// Read the same cache without adding romanized rows to the local player.
pub(super) fn reading<'a>(s: &'a State, index: usize, original: &str) -> Option<&'a str> {
    let l = &s.lyrics;
    l.extra
        .reading(&l.request.as_ref()?.id, l.sheet.as_ref()?, index, original)
}

/// Translations are only requested for visible lines. Discord romanization
/// is an independent opt-in and never requests a translation.
pub(super) fn wanted(s: &State) -> Option<(Language, bool)> {
    let (target, romanize) = chosen_kinds(s);
    let l = &s.lyrics;
    let sheet = l.sheet.as_ref()?;
    // Keep an existing reading during a fresh lookup. Wait for the
    // decision before sending any text.
    if l.loading.is_some() && l.request.as_ref().is_some_and(|k| k.words)
        || crate::preferences::applying_file(s)
    {
        return None;
    }
    let visible = super::added_visible(s);
    let target = target.filter(|_| visible);
    let discord = super::discord::enabled(s)
        && s.settings.discord_options.romanize_lyrics
        && l.karaoke_ready();
    let romanize = ((romanize && visible) || discord) && l.needs_reading;
    let any = sheet.rank() > 0 || !l.lines().is_empty();
    let asks = any && (target.is_some() || romanize);
    asks.then_some((target, romanize))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Progress {
    Idle,
    Waiting,
    Retry(u64),
    Unavailable,
    Unchanged,
}

/// Read only the state of this switch. A Discord request is not an
/// indication that local Romanize was turned on.
pub(super) fn progress(s: &State, kind: Language) -> Progress {
    let (target, romanize) = chosen_kinds(s);
    if !kind.map_or(romanize, |_| target == kind) {
        return Progress::Idle;
    }
    let extra = &s.lyrics.extra;
    if kind.is_none() && extra.has_reading == Some(true) {
        return Progress::Idle;
    }
    match extra.jobs.get(&kind) {
        Some((_, Some(_))) => Progress::Waiting,
        Some((_, None)) if extra.retried.contains(&kind) => Progress::Unavailable,
        Some((id, None)) => Progress::Retry(*id),
        None if kind.is_some() && extra.unchanged => Progress::Unchanged,
        None if kind.is_none() && extra.has_reading == Some(false) => Progress::Unchanged,
        None => Progress::Idle,
    }
}

/// Lay what is known under the lines, and ask for what isn't.
pub(super) fn decorate(s: &mut State) {
    let (target, romanize) = chosen_kinds(s);
    let wanted = wanted(s);
    let asks = wanted.is_some() && online(&s.source());
    let post = s.post();
    let l = &mut s.lyrics;
    // Hidden or switched off cancels. A language that was left may be chosen again.
    l.extra.jobs.retain(|&kind, (_, job)| match kind {
        Some(_) if job.is_some() => wanted.is_some_and(|(target, _)| target.is_some()),
        Some(_) => wanted.is_some_and(|(target, _)| target == kind),
        None => wanted.is_some_and(|(_, romanize)| romanize),
    });
    let (Some(key), Some(sheet)) = (&l.request, &l.sheet) else {
        return;
    };
    let synced = !l.lines().is_empty();
    let laid = Some((synced, (target, romanize), wanted.filter(|_| asks)));
    // Every update of the player comes by here.
    if l.extra.laid == laid {
        return;
    }
    let song = key.id.clone();
    let sheet = sheet.clone();
    let lines: Vec<String> = if synced {
        let lines = sheet.tappable().iter();
        lines.map(|line| line.text.clone()).collect()
    } else {
        sheet.plain.clone()
    };
    l.extra.trim(&song, &lines);
    l.extra.lay(&song, &sheet, &lines, target, romanize);
    l.extra.laid = laid;
    l.extra
        .retried
        .retain(|kind| kind.map_or(romanize, |_| target == *kind));
    if !romanize || !matches!(l.extra.jobs.get(&None), Some((_, None))) {
        s.withdraw_of(Topic::Romanization);
    }
    if target.is_none() || !matches!(s.lyrics.extra.jobs.get(&target), Some((_, None))) {
        s.withdraw_of(Topic::Translation);
    }
    let Some((target, romanize)) = wanted.filter(|_| asks) else {
        return;
    };
    let l = &mut s.lyrics;
    for kind in [target.map(Some), romanize.then_some(None)] {
        let Some(kind) = kind.filter(|kind| !l.extra.jobs.contains_key(kind)) else {
            continue;
        };
        let Some(asked) = l.extra.lacks(&song, kind, &sheet, &lines) else {
            continue;
        };
        l.extra.count += 1;
        let id = l.extra.count;
        let (post, lines) = (post.clone(), lines.clone());
        let job = Job(task::boxed_on(&s.transport.runtime, async move {
            let answer = match (enrich::Client::new(), kind) {
                (Ok(client), Some(code)) => translate_song(&client, &asked, code).await,
                (Ok(client), None) => client.romanize(&asked, &lines).await,
                (Err(e), _) => Err(e),
            };
            if kind.is_none() {
                let sent = asked.iter().filter(|line| !line.is_empty()).count();
                let missing = answer.as_ref().map_or(sent, |batch| batch.unresolved.len());
                if missing > 0 {
                    featherplay_controller::log!(
                        "lyrics: romanization missed {missing} of {sent} rows"
                    );
                }
            }
            post.send(move |s: &mut State| {
                if kind.is_none() {
                    super::discord::received(s);
                }
                answered(s, id, kind, &asked, answer.ok());
            });
        }));
        l.extra.jobs.insert(kind, (id, Some(job)));
    }
}

/// One of the two was answered, or not. Lines that came since are asked for then.
fn answered(
    s: &mut State,
    id: u64,
    kind: Language,
    asked: &[String],
    answer: Option<enrich::Batch>,
) {
    let (target, _) = chosen_kinds(s);
    let l = &mut s.lyrics;
    let extra = &mut l.extra;
    // It may have been cancelled, and asked for again, since it was sent here.
    let (Some(key), Some((at, job))) = (&l.request, extra.jobs.get_mut(&kind)) else {
        return;
    };
    if *at != id || job.is_none() {
        return;
    }
    if kind.is_some() && kind != target {
        extra.jobs.remove(&kind);
        return;
    }
    *job = None;
    if let Some(answer) = answer {
        // Keep a failed job for this visit only, even when some lines came
        // back. Otherwise learning those lines would ask again on every reply.
        if answer.unresolved.is_empty() || id <= extra.turned {
            extra.jobs.remove(&kind);
        }
        extra.learn(&key.id, kind, asked, answer.lines, &answer.unresolved);
    } else if id <= extra.turned {
        extra.jobs.remove(&kind);
        extra.laid = None;
    } else if kind.is_some() {
        // The last language was useful only while the new one was on its way.
        let fell_back = extra.said.is_some()
            && extra.said != kind
            && extra
                .translated
                .iter()
                .flatten()
                .any(|text| !text.trim().is_empty());
        extra.said = None;
        extra.laid = None;
        // Its lines vanish. A song that had none would say so at every song
        // for as long as the service is down.
        if fell_back && !paused(s) {
            let failed = Message::new(s.tr("Couldn't translate the lyrics."))
                .failed()
                .topic(Topic::Translation)
                .act(s.tr("Try again"), move |s| retry_translation(s, kind, id));
            s.tell(failed);
        }
    }
    decorate(s);
    explain_failure(s, kind, id);
}

/// A first failure is brief. Reserve the existing persistent retry card for
/// the case where a language change took a useful translation away.
fn explain_failure(s: &mut State, kind: Language, id: u64) {
    if s.hidden
        || s.lyrics.extra.notified
        || !(super::on_page(s) || super::on_side(s))
        || s.tells_of(Topic::Translation)
    {
        return;
    }
    match progress(s, kind) {
        Progress::Unchanged if kind.is_none() => {
            s.lyrics.extra.notified = true;
            s.mention(
                Message::new(s.tr("No pronunciation available for these lyrics."))
                    .topic(Topic::Romanization),
            );
            return;
        }
        Progress::Retry(at) if at == id => {}
        _ => return,
    }
    s.lyrics.extra.notified = true;
    if paused(s) {
        explain_pause(s, kind, id);
        return;
    }
    let (why, topic) = if kind.is_some() {
        (s.tr("Couldn't translate the lyrics."), Topic::Translation)
    } else {
        (s.tr("Couldn't get the pronunciation."), Topic::Romanization)
    };
    s.mention(
        Message::new(why)
            .topic(topic)
            .act(s.tr("Try again"), move |s| retry_translation(s, kind, id)),
    );
}

pub(super) fn paused(_s: &State) -> bool {
    #[cfg(feature = "probe")]
    if _s.lyrics.extra.preview_pause {
        return true;
    }
    enrich::rate_limited()
}

/// Keep the same retry for when the pause ends. The notice offers a way
/// to switch off immediately without making another request.
fn explain_pause(s: &mut State, kind: Language, id: u64) {
    let (topic, off) = if kind.is_some() {
        (Topic::Translation, s.tr("Turn off Translate"))
    } else {
        (Topic::Romanization, s.tr("Turn off Romanize"))
    };
    s.withdraw_of(topic);
    s.mention(
        Message::new(s.tr("Google Translate is limiting requests. Try again later."))
            .topic(topic)
            .act(off, move |s| {
                if progress(s, kind) == Progress::Retry(id) {
                    if kind.is_some() {
                        super::menu::translate(s);
                    } else {
                        super::menu::romanize(s);
                    }
                }
            }),
    );
}

pub(super) fn retry_translation(s: &mut State, kind: Language, id: u64) {
    if progress(s, kind) == Progress::Retry(id) {
        if paused(s) {
            // Its message comes under an open More.
            super::menu::close(s);
            explain_pause(s, kind, id);
            return;
        }
        let extra = &mut s.lyrics.extra;
        extra.retried.insert(kind);
        extra.jobs.remove(&kind);
        extra.laid = None;
        decorate(s);
    }
}

#[cfg(feature = "probe")]
pub(super) fn preview_request(s: &mut State, kind: Language, failed: bool) {
    let id = asks(s, kind);
    if failed {
        answered(s, id, kind, &[], None);
    }
}

#[cfg(feature = "probe")]
fn asks(s: &mut State, kind: Language) -> u64 {
    let job = task::boxed_on(&s.transport.runtime, std::future::pending());
    let extra = &mut s.lyrics.extra;
    extra.count += 1;
    extra.jobs.insert(kind, (extra.count, Some(Job(job))));
    extra.count
}

/// Answers for every line of this song, as if they had been asked for.
#[cfg(feature = "probe")]
pub(super) fn answer(s: &mut State, kind: Language, of: impl Fn(usize) -> Option<String>) {
    let l = &mut s.lyrics;
    let (Some(key), Some(sheet)) = (&l.request, &l.sheet) else {
        return;
    };
    let lines: Vec<String> = if sheet.tappable().is_empty() {
        sheet.plain.clone()
    } else {
        let lines = sheet.tappable().iter();
        lines.map(|line| line.text.clone()).collect()
    };
    let answers = (0..lines.len()).map(of).collect();
    let song = key.id.clone();
    l.extra.learn(&song, kind, &lines, answers, &[]);
    decorate(s);
}

const FIRST_CHUNK: usize = 8;

/// Probe the first lines before sending the rest of a song in the target language.
async fn translate_song(
    client: &enrich::Client,
    lines: &[String],
    target: &str,
) -> Result<enrich::Batch, enrich::Error> {
    let split = first_chunk_len(lines);
    let mut batch = client.translate(&lines[..split], target).await?;
    if finish_opening(&mut batch, lines, target) {
        return Ok(batch);
    }
    if split < lines.len() {
        // A chorus already asked in the first request isn't sent again: it goes blank
        // here and takes the first answer for its text.
        let known: HashMap<&str, Option<String>> = lines[..split]
            .iter()
            .map(|line| line.trim())
            .zip(batch.lines.iter().cloned())
            .collect();
        let rest: Vec<String> = lines[split..]
            .iter()
            .map(|line| {
                if known.contains_key(line.trim()) {
                    String::new()
                } else {
                    line.clone()
                }
            })
            .collect();
        let answered = client.translate(&rest, target).await?;
        batch.lines.extend(
            lines[split..]
                .iter()
                .zip(answered.lines)
                .map(|(line, answer)| known.get(line.trim()).cloned().unwrap_or(answer)),
        );
    }
    Ok(batch)
}

/// Detection controls only what leaves the PC next. Keep useful answers
/// from the opening, including on later repeats of those same lines.
fn finish_opening(batch: &mut enrich::Batch, lines: &[String], target: &str) -> bool {
    if !already_in_target(batch.detected_language.as_deref(), target) {
        return false;
    }
    let split = batch.lines.len();
    let known: HashMap<_, _> = lines
        .iter()
        .zip(&batch.lines)
        .filter_map(|(line, answer)| answer.as_ref().map(|text| (same_text(line), text.clone())))
        .collect();
    if known.is_empty() {
        batch.lines.resize(lines.len(), None);
    } else {
        // Match the cache key so a later repeat cannot overwrite a useful answer.
        batch.lines.extend(
            lines[split..]
                .iter()
                .map(|line| known.get(&same_text(line)).cloned()),
        );
    }
    true
}

/// The lines up to and including the `FIRST_CHUNK`th non-blank one.
fn first_chunk_len(lines: &[String]) -> usize {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .nth(FIRST_CHUNK - 1)
        .map_or(lines.len(), |(index, _)| index + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::Lyrics;
    use featherplay_lyrics::tap::Timing;

    fn lines(delay: u64) -> Vec<Line> {
        (0..8)
            .map(|i| Line {
                start: Duration::from_millis(delay + 4_000 * i),
                text: format!("Sung line number {i}"),
            })
            .collect()
    }

    #[test]
    fn coincident_word_starts_do_not_turn_a_reply_into_a_reading() {
        let pairs = "[0:01]かばん\n[0:01]Kaban\n[0:02]たまご\n[0:02]Tamago\n\
                     [0:03]さくら\n[0:03]Sakura\n[0:04]ひかり\n[0:04]Hikari";
        // An offset clamps both starts to zero, or the first word is early.
        for (offset, word) in [(250, 240), (0, 100)] {
            let file = format!(
                "[offset:{offset}]\n[0:00.100]<0:00.100>今なら\n[0:00.240]<0:00.{word}>Sayonara\n{pairs}"
            );
            let lines = featherplay_lyrics::words::parse_enhanced_lrc(&file).unwrap();
            assert_eq!(lines[0].start, lines[1].start);
            let sheet = Sheet::timed(lines, String::new());
            assert_eq!((sheet.lines.len(), sheet.words.len()), (10, 10));
            assert!(sheet.companion.is_none());
        }
    }

    /// A record picked before its word timing was kept is asked about, once: not when words
    /// aren't wanted, not offline, and not when the answer is there already.
    #[test]
    fn a_pick_is_asked_for_its_word_timing_until_it_is_known() {
        let pick = |synced: Option<&str>, file: Option<&str>| LyricsPick::Lrclib {
            id: 7,
            synced: synced.map(String::from),
            plain: Some("One".into()),
            lyricsfile: file.map(Arc::from),
        };
        let line = Some("[00:01.00]One");
        let key = |library, words, online| Request {
            id: featherplay_core::model::TrackId("a".into()),
            library,
            words,
            online,
            fixture: false,
        };
        let all = key(true, true, true);
        assert_eq!(unasked(Some(&pick(line, None)), &all), Some(7));
        assert_eq!(unasked(Some(&pick(line, Some(""))), &all), None);
        assert_eq!(unasked(Some(&pick(line, Some("words:"))), &all), None);
        assert_eq!(unasked(Some(&pick(None, None)), &all), None);
        assert_eq!(unasked(Some(&LyricsPick::None), &all), None);
        assert_eq!(unasked(None, &all), None);
        for key in [
            key(false, true, true),
            key(true, false, true),
            key(true, true, false),
        ] {
            assert_eq!(unasked(Some(&pick(line, None)), &key), None);
        }
        // "It has none" shows the picked lines as they were.
        let sheet = chosen(Some(pick(line, Some(""))), &all).unwrap();
        assert_eq!((sheet.lines.len(), sheet.words.len()), (1, 0));
    }

    /// An older pick gains word timing on its next play, never mid-song
    /// or on a different pick.
    #[cfg(feature = "probe")]
    #[test]
    fn word_timing_that_comes_later_is_kept_with_the_pick() {
        use crate::lyrics::time_pick;
        use featherplay_store::LyricsChoice;

        const FILE: &str = "version: '1.0'\nlines:\n  - text: One two\n    start_ms: 1000\n    end_ms: 2000\n    words:\n      - text: One\n        start_ms: 1000\n        end_ms: 1500\n      - text: ' two'\n        start_ms: 1500\n        end_ms: 2000\n";
        let mut s = crate::probe::start("lyrics", true).unwrap();
        let key = s.lyrics.request.as_mut().unwrap();
        (key.library, key.words) = (true, true);
        let song = key.id.clone();
        let pick = |id| LyricsPick::Lrclib {
            id,
            synced: Some("[00:01.00]One two".into()),
            plain: None,
            lyricsfile: None,
        };
        let choose = |s: &mut crate::State, id| {
            s.lyrics.save(LyricsChoice {
                pick: Some(pick(id)),
                ..LyricsChoice::default()
            });
        };
        let kept = |s: &crate::State| match s.lyrics.choice().pick {
            Some(LyricsPick::Lrclib { lyricsfile, .. }) => lyricsfile,
            _ => panic!("the pick is gone"),
        };
        choose(&mut s, 8);
        time_pick(&mut s, song.clone(), 7, FILE.into());
        assert_eq!(kept(&s), None, "another pick since");

        choose(&mut s, 7);
        time_pick(&mut s, song.clone(), 7, "".into());
        assert_eq!(kept(&s).as_deref(), Some(""));

        choose(&mut s, 7);
        let shown =
            Arc::new(chosen(s.lyrics.choice().pick, s.lyrics.request.as_ref().unwrap()).unwrap());
        crate::lyrics::install(&mut s, shown.clone(), true);
        time_pick(&mut s, song, 7, FILE.into());
        assert_eq!(kept(&s).as_deref(), Some(FILE));
        assert!(Arc::ptr_eq(&shown, s.lyrics.sheet.as_ref().unwrap()));
        let sheet = chosen(s.lyrics.choice().pick, s.lyrics.request.as_ref().unwrap()).unwrap();
        assert!(sheet.picked);
        assert_eq!(sheet.words[0].len(), 2);
    }

    #[test]
    fn a_plain_line_longer_than_a_songs_is_cut_and_nothing_is_lost() {
        let long = "é".repeat(2 * MAX_LINE + 1);
        let lines = plain(&format!("First\n\n{long}\nLast"));
        let lengths: Vec<_> = lines.iter().map(|l| l.chars().count()).collect();
        assert_eq!(lengths, [5, 0, MAX_LINE, MAX_LINE, 1, 4]);
        assert_eq!(lines[2..5].concat(), long);
        assert_eq!(plain(&"é".repeat(MAX_LINE)).len(), 1);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_saved_second_edition_is_local_and_belongs_only_to_its_pick() {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.lyrics_translation_target = "en".into();
        s.settings.lyrics_translation = false;
        s.settings.lyrics_romanization = false;
        let key = s.lyrics.request.as_mut().unwrap();
        key.library = true;
        key.words = true;
        let key = key.clone();
        let pick = |extra: &str| {
            let synced: String = (1..=6)
                .map(|i| format!("[0:{i}]青い小包です {i}\n[0:{i}]{extra} {i}\n"))
                .collect();
            let pick = LyricsPick::Lrclib {
                id: 95,
                synced: Some(synced),
                plain: None,
                lyricsfile: None,
            };
            Arc::new(chosen(Some(pick), &key).unwrap())
        };
        let saved = pick("Aoi kozutsumi desu");
        assert!(saved.picked);
        assert_eq!(saved.record, Some(95));
        crate::lyrics::install(&mut s, saved.clone(), true);
        s.lyrics.tapped = true;
        s.lyrics.timing = Timing {
            offset_ms: 750,
            speed: 1.,
        };
        assert_eq!(s.lyrics.active(2_740), Some(0));
        assert_eq!(s.lyrics.lines().len(), 6);
        assert!(s.lyrics.extra.romanized.is_empty());
        assert!(s.lyrics.extra.translated.is_empty());
        s.settings.lyrics_romanization = true;
        answer(&mut s, None, |_| Some("Old answer".to_owned()));
        assert_eq!(
            s.lyrics.extra.romanized[0].as_deref(),
            Some("Aoi kozutsumi desu 1")
        );
        assert_eq!(wanted(&s), None);
        s.settings.lyrics_translation = true;
        decorate(&mut s);
        assert_eq!(wanted(&s), Some((Some("en"), false)));
        let translated = pick("My blue parcel");
        assert_eq!(translated.lines.len(), 12);
        assert!(translated.companion.is_none());
        // A late answer cannot change the lines of a saved fit.
        crate::lyrics::install(&mut s, translated.clone(), true);
        assert!(s.lyrics.tapped);
        assert_eq!(s.lyrics.lines().len(), 6);
        s.lyrics.tapped = false;
        s.lyrics.timing = Timing::default();
        s.lyrics.show(translated, true);
        decorate(&mut s);
        assert_eq!(s.lyrics.lines().len(), 12);
        assert!(s.lyrics.extra.translated.is_empty());
        assert_eq!(s.lyrics.extra.romanized[0].as_deref(), Some("Old answer"));
        assert_eq!(wanted(&s), Some((Some("en"), true)));
        s.settings.lyrics_romanization = false;
        decorate(&mut s);
        assert_eq!(wanted(&s), Some((Some("en"), false)));
        s.settings.lyrics_translation_target = "pt-BR".into();
        decorate(&mut s);
        assert_eq!(wanted(&s), Some((Some("pt-BR"), false)));
        // A shared word in a Spanish reply mustn't suppress the Portuguese request.
        let spanish = pick("Para mi casa");
        assert_eq!(spanish.lines.len(), 12);
        s.lyrics.show(spanish, true);
        decorate(&mut s);
        assert_eq!(s.lyrics.lines().len(), 12);
        assert!(s.lyrics.extra.translated.is_empty());
        assert_eq!(wanted(&s), Some((Some("pt-BR"), false)));
        s.settings.lyrics_translation_target = "en".into();
        s.lyrics.show(saved, true);
        decorate(&mut s);
        assert!(s.lyrics.extra.translated.is_empty());
        assert_eq!(wanted(&s), Some((Some("en"), false)));
    }

    #[test]
    fn a_mixed_opening_keeps_its_translation_without_sending_the_rest() {
        let mut lines: Vec<_> = (0..12).map(|i| format!("Label {i}")).collect();
        lines[2] = "駅".into();
        lines[9] = " 駅 ".into();
        lines[10] = "港".into();
        let mut result = enrich::Batch {
            lines: vec![None; first_chunk_len(&lines)],
            detected_language: Some("en".into()),
            unresolved: Vec::new(),
        };
        result.lines[2] = Some("Station".into());
        assert!(finish_opening(&mut result, &lines, "en"));
        assert_eq!(result.lines.len(), lines.len());
        assert_eq!(result.lines[2].as_deref(), Some("Station"));
        assert_eq!(result.lines[9], result.lines[2]);
        assert_eq!(result.lines.iter().flatten().count(), 2);
    }

    #[test]
    fn translation_checks_eight_sung_lines_and_respects_regional_targets() {
        let mut lines: Vec<_> = (0..12).map(|i| format!("Verse {i}")).collect();
        lines.insert(1, String::new());
        lines.insert(4, "  ".into());
        assert_eq!(first_chunk_len(&lines), 10);
        assert_eq!(first_chunk_len(&lines[..5]), 5);
        assert!(already_in_target(Some("pt"), "pt-BR"));
        assert!(already_in_target(Some("PT_br"), "pt-BR"));
        assert!(!already_in_target(Some("pt-PT"), "pt-BR"));
        assert!(!already_in_target(None, "en"));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn romanization_fills_only_missing_readings_in_a_partial_edition() {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.lyrics_romanization = true;
        s.settings.lyrics_translation = true;
        s.settings.lyrics_translation_target = "en".into();
        // Four pronunciations, then an English translation on the same clock.
        let record = Record {
            synced_lyrics: Some(
                "[0:01]かばん\n[0:01]Kaban\n[0:04]たまご\n[0:04]Tamago\n\
                 [0:07]さくら\n[0:07]Sakura\n[0:10]ひかり\n[0:10]Hikari\n\
                 [0:13]つくえ　つくえ\n[0:13]Desk, desk\n[0:16]♪\n[0:18]"
                    .into(),
            ),
            ..Record::default()
        };
        let sheet = Sheet::library(record.with_companion().unwrap(), None, None, false, None);
        assert_eq!(sheet.companion.as_ref().unwrap().rows[4], None);
        assert_eq!(sheet.lines[5].text, "Desk, desk");
        let lines: Vec<_> = sheet.lines.iter().map(|line| line.text.clone()).collect();
        let song = &s.lyrics.request.as_ref().unwrap().id;
        let asked = s.lyrics.extra.lacks(song, None, &sheet, &lines).unwrap();
        assert_eq!(asked.iter().filter(|s| !s.is_empty()).count(), 1);
        assert_eq!(asked[4], lines[4]);
        crate::lyrics::install(&mut s, sheet.into(), true);
        assert_eq!(wanted(&s), Some((Some("en"), true)));
        answer(&mut s, Some("en"), |_| Some("Desk".into()));
        answer(&mut s, None, |i| (i == 4).then(|| "Tsukue tsukue".into()));
        let rows = &s.lyrics.extra.romanized;
        assert_eq!(rows[0].as_deref(), Some("Kaban"));
        assert_eq!(rows[4].as_deref(), Some("Tsukue tsukue"));
        assert!(rows[5..].iter().all(Option::is_none));
        assert_eq!(s.lyrics.extra.translated[4].as_deref(), Some("Desk"));
        assert_eq!(reading(&s, 4, "つくえ　つくえ"), rows[4].as_deref());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn incomplete_romanization_retries_only_the_gap_on_reopening() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.nowplaying_side_open = false;
        s.settings.lyrics_romanization = true;
        s.settings.lyrics_translation = true;
        s.settings.lyrics_translation_target = "en".into();
        let lines = ["かばん", "つくえ", "まど"].map(String::from);
        let sheet = Sheet {
            plain: lines.to_vec(),
            ..Sheet::default()
        };
        crate::lyrics::install(&mut s, sheet.into(), true);
        let id = asks(&mut s, None);
        let batch = enrich::Batch {
            lines: vec![Some("Kaban".into()), None, None],
            detected_language: Some("ja".into()),
            unresolved: vec![1],
        };
        answered(&mut s, id, None, &lines, Some(batch));
        // A translation arriving second must neither drop the reading nor
        // start another request for the gap.
        answer(&mut s, Some("en"), |i| {
            Some(["Bag", "Desk", "Window"][i].into())
        });
        assert_eq!(s.lyrics.extra.translated[1].as_deref(), Some("Desk"));
        for _ in 0..10 {
            decorate(&mut s);
        }
        assert_eq!(s.lyrics.extra.romanized[0].as_deref(), Some("Kaban"));
        assert!(matches!(s.lyrics.extra.jobs.get(&None), Some((_, None))));
        assert_eq!(progress(&s, None), Progress::Idle);
        assert!(s.said().is_none());
        let mut rt = crate::probe::mount(s, (1100., 800.));
        rt.frame(0.5);
        rt.click("lyrics-romanization-toggle");
        rt.frame(0.5);
        assert!(!rt.state.settings.lyrics_romanization);
        rt.click("lyrics-romanization-toggle");
        rt.frame(0.5);
        let s = &rt.state;
        assert!(s.settings.lyrics_romanization);
        let song = &s.lyrics.request.as_ref().unwrap().id;
        assert!(!s.lyrics.extra.jobs.contains_key(&None));
        assert_eq!(
            s.lyrics
                .extra
                .lacks(song, None, s.lyrics.sheet.as_ref().unwrap(), &lines),
            Some(vec![String::new(), "つくえ".into(), String::new()])
        );
    }

    #[cfg(feature = "probe")]
    fn failed_switch(previous: Option<&str>) -> State {
        let mut s = crate::probe::start("mini-player", true).unwrap();
        s.settings.mini_lyrics = true;
        s.settings.lyrics = true;
        s.settings.lyrics_translation = true;
        s.settings.lyrics_translation_target = "en".into();
        crate::lyrics::sync(&mut s);
        let sheet = Sheet {
            lines: lines(0),
            ..Sheet::default()
        };
        crate::lyrics::install(&mut s, Arc::new(sheet), true);
        answer(&mut s, Some("en"), |_| previous.map(str::to_owned));
        s.settings.lyrics_translation_target = "pt-BR".into();
        decorate(&mut s);
        assert_eq!(s.lyrics.extra.translated[0].as_deref(), previous);
        let target = Some("pt-BR");
        let id = asks(&mut s, target);
        answered(&mut s, id, target, &[], None);
        s
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_confirmed_empty_reading_is_explained_without_a_retry() {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.nowplaying_side_open = false;
        crate::lyrics::preview_words(&mut s, "reading-wait");
        let id = s.lyrics.extra.jobs[&None].0;
        let lines: Vec<_> = s
            .lyrics
            .lines()
            .iter()
            .map(|line| line.text.clone())
            .collect();
        let answer = enrich::Batch {
            lines: vec![None; lines.len()],
            detected_language: None,
            unresolved: Vec::new(),
        };
        answered(&mut s, id, None, &lines, Some(answer));
        assert_eq!(progress(&s, None), Progress::Unchanged);
        assert!(s.tells_of(Topic::Romanization));
        assert!(s.lyrics.extra.jobs.is_empty());
        assert!(s.lyrics.extra.translated.iter().any(Option::is_some));
        // A replay uses the cached result without repeating the notice.
        s.lyrics.extra.clear();
        decorate(&mut s);
        assert_eq!(progress(&s, None), Progress::Unchanged);
        assert!(s.lyrics.extra.jobs.is_empty());
        assert!(!s.tells_of(Topic::Romanization));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_settings_file_sends_no_lines_before_it_is_saved() {
        use featherplay_controller::controller::UiEvent;

        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.nowplaying_side_open = false;
        crate::lyrics::preview_words(&mut s, "reading-wait");
        let _actions = s.transport.capture_actions();
        s.lyrics.extra.clear();
        s.settings.lyrics_translation = false;
        s.settings.lyrics_romanization = false;
        let sheet = s.lyrics.sheet.clone().unwrap();
        let mut next = s.settings.clone();
        next.lyrics_romanization = true;
        for (saved, then) in [(false, None), (true, Some((None, true)))] {
            assert_eq!(wanted(&s), None);
            crate::preferences::try_file(&mut s, &next);
            // An answer that was on its way lays its lines without waiting for the file.
            crate::lyrics::install(&mut s, sheet.clone(), true);
            assert!(s.settings.lyrics_romanization);
            assert_eq!(wanted(&s), None);
            s.event(UiEvent::SettingsApplied(saved));
            assert_eq!(wanted(&s), then);
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_late_or_background_failure_does_not_interrupt_playback() {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.nowplaying_side_open = false;
        crate::lyrics::preview_words(&mut s, "reading-wait");
        let first = s.lyrics.extra.jobs[&None].0;
        let second = asks(&mut s, None);
        answered(&mut s, first, None, &[], None);
        assert_eq!(progress(&s, None), Progress::Waiting);
        assert!(s.said().is_none());
        s.settings.discord = true;
        s.settings.discord_options.live_lyrics = true;
        s.settings.discord_options.romanize_lyrics = true;
        s.hidden = true;
        assert_eq!(wanted(&s), Some((None, true)));
        answered(&mut s, second, None, &[], None);
        assert!(s.said().is_none());
        s.hidden = false;
        retry_translation(&mut s, None, first);
        assert_eq!(progress(&s, None), Progress::Retry(second));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_blank_previous_translation_does_not_raise_a_failure_card() {
        for blank in [None, Some("  ")] {
            let s = failed_switch(blank);
            assert!(s.said().is_none());
            assert!(matches!(
                s.lyrics.extra.jobs.get(&Some("pt-BR")),
                Some((_, None))
            ));
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn changing_the_app_language_retires_the_translation_failure_card() {
        let mut s = failed_switch(Some("English"));
        assert!(s.said().unwrap().contains("translate"));
        let change = featherplay_controller::controller::Change::Language("pt-BR".into());
        assert!(crate::preferences::save(&mut s, change));
        assert!(s.said().is_none());
        assert!(matches!(
            s.lyrics.extra.jobs.get(&Some("pt-BR")),
            Some((_, None))
        ));
    }

    /// The two have nothing to do with each other, and nothing that was answered
    /// goes away or is asked for twice.
    #[cfg(feature = "probe")]
    #[test]
    fn translations_and_romanizations_come_and_stay_apart() {
        use crate::lyrics::install;

        let mut s = crate::probe::start("mini-player", true).unwrap();
        (s.settings.mini_lyrics, s.settings.lyrics) = (true, true);
        (
            s.settings.lyrics_translation,
            s.settings.lyrics_romanization,
        ) = (true, true);
        s.settings.lyrics_translation_target = "en".into();
        crate::lyrics::sync(&mut s);
        let sheet = |texts: &[&str]| {
            let line = |(at, text): (u64, &&str)| Line {
                start: Duration::from_secs(at),
                text: (*text).into(),
            };
            Arc::new(Sheet {
                lines: (0..).zip(texts).map(line).collect(),
                ..Sheet::default()
            })
        };
        let first = ["あさの うた", "One more line", "Onemore line"];
        install(&mut s, sheet(&first), true);
        let song = s.lyrics.request.as_ref().unwrap().id.clone();
        let (en, pt) = (Some("en"), Some("pt-BR"));
        let runs = |s: &State| {
            let jobs = &s.lyrics.extra.jobs;
            [None, en, pt].map(|kind| jobs.get(&kind).is_some_and(|job| job.1.is_some()))
        };
        let rows = |s: &State| {
            let of = |rows: &Rows| rows.first().cloned().flatten().unwrap_or_default();
            [&s.lyrics.extra.romanized, &s.lyrics.extra.translated].map(of)
        };

        // One is refused. The other's rows come all the same.
        asks(&mut s, None);
        let id = asks(&mut s, en);
        let asked = first.map(String::from);
        answered(&mut s, id, en, &asked, None);
        assert_eq!(runs(&s), [true, false, false]);
        assert!(s.lyrics.extra.jobs.contains_key(&en), "asked again at once");
        assert!(s.said().is_none(), "no translation was showing");
        // Not for other lines, whether they came before it failed or after.
        s.lyrics.extra.turn();
        assert!(!s.lyrics.extra.jobs.contains_key(&en));
        let id = asks(&mut s, en);
        s.lyrics.extra.turn();
        answered(&mut s, id, en, &asked, None);
        assert_eq!(runs(&s), [true, false, false]);
        assert!(!s.lyrics.extra.jobs.contains_key(&en));
        // What was cancelled says nothing about what was asked since.
        let (old, new) = (asks(&mut s, en), asks(&mut s, en));
        let batch = || enrich::Batch {
            lines: vec![Some("late".into()); 3],
            detected_language: None,
            unresolved: Vec::new(),
        };
        answered(&mut s, old, en, &asked, None);
        answered(&mut s, old, en, &asked, Some(batch()));
        assert_eq!((runs(&s), rows(&s)[1].as_str()), ([true, true, false], ""));
        answered(&mut s, new, en, &asked, Some(batch()));
        assert_eq!(
            (runs(&s), rows(&s)[1].as_str()),
            ([true, false, false], "late")
        );
        answer(&mut s, None, |i| (i == 0).then(|| "asa no uta".into()));
        assert_eq!(rows(&s), ["asa no uta", "late"]);
        let line = |text: &'static str| move |i| (i < 2).then(|| text.to_owned());
        answer(&mut s, en, line("in English"));
        assert_eq!(rows(&s), ["asa no uta", "in English"]);
        let other = &s.lyrics.extra.translated[1..];
        assert_eq!(other, [Some("in English".to_owned()), None], "other words");

        // Another language: the rows stay until it has some, and are there at
        // once on the way back.
        s.lyrics.extra.jobs.clear();
        let earlier = asks(&mut s, en);
        s.settings.lyrics_translation_target = "pt-BR".into();
        decorate(&mut s);
        assert_eq!(rows(&s)[1], "in English");
        assert_eq!(runs(&s), [false, true, false]);
        let id = asks(&mut s, pt);
        answered(&mut s, id, pt, &asked, None);
        assert_eq!(rows(&s), ["asa no uta", ""]);
        assert_eq!(s.lyrics.lines()[0].text, first[0]);
        let failed = s.said().unwrap();
        assert!(failed.contains("translate"));
        answered(&mut s, earlier, en, &asked, Some(batch()));
        for _ in 0..100 {
            decorate(&mut s);
        }
        assert_eq!(rows(&s), ["asa no uta", ""]);
        assert_eq!(s.said(), Some(failed));
        assert!(matches!(s.lyrics.extra.jobs.get(&pt), Some((at, None)) if *at == id));
        retry_translation(&mut s, pt, id);
        assert!(s.said().is_none());
        assert!(!s.lyrics.extra.jobs.contains_key(&pt));
        let retry = asks(&mut s, pt);
        answered(&mut s, id, pt, &asked, None);
        assert_eq!(runs(&s), [false, false, true]);
        let translated = enrich::Batch {
            lines: vec![Some("em português".into()); 3],
            detected_language: None,
            unresolved: Vec::new(),
        };
        answered(&mut s, retry, pt, &asked, Some(translated));
        assert_eq!(rows(&s)[1], "em português");
        s.settings.lyrics_translation_target = "en".into();
        decorate(&mut s);
        assert_eq!(rows(&s), ["asa no uta", "in English"]);

        // A corrected match only asks for its new lines.
        install(&mut s, sheet(&["あさの  うた", "Another line"]), true);
        assert_eq!(rows(&s), ["asa no uta", "in English"]);
        let lines = ["あさの  うた", "Another line"].map(String::from);
        let lacks = |s: &State, kind| {
            s.lyrics
                .extra
                .lacks(&song, kind, s.lyrics.sheet.as_ref().unwrap(), &lines)
        };
        assert_eq!(lacks(&s, None), None);
        assert_eq!(lacks(&s, en), Some(vec![String::new(), lines[1].clone()]));

        // Switched off or hidden it is not waited for, and what came is kept.
        asks(&mut s, None);
        asks(&mut s, en);
        s.settings.lyrics_translation = false;
        decorate(&mut s);
        assert_eq!(runs(&s), [true, false, false]);
        assert_eq!(rows(&s), ["asa no uta", ""]);
        s.settings.mini_lyrics = false;
        crate::lyrics::sync(&mut s);
        assert_eq!(runs(&s), [false; 3]);
        (s.settings.mini_lyrics, s.settings.lyrics_translation) = (true, true);
        crate::lyrics::sync(&mut s);
        install(&mut s, sheet(&first), true);
        assert_eq!(rows(&s), ["asa no uta", "in English"]);
    }

    /// An outage is no word on whether the song has lyrics. LRCLIB alone is
    /// asked again, once, after a minute.
    #[tokio::test(start_paused = true)]
    async fn an_outage_asks_the_library_once_more_after_a_minute() {
        let states = [(Some(None), true), (Some(None), false), (None, true)];
        let states = states.map(|(own, out)| without_times(own, out));
        let states = states.map(|sheet| (sheet.failed, sheet.outage));
        assert_eq!(states, [(true, true), (false, false), (true, false)]);

        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        silent.set_nonblocking(true).unwrap();
        let base = format!("http://{}/", silent.local_addr().unwrap());
        let client = LrcLib::with_base(&base).unwrap();
        let track = sped_up();
        let ask = library_later(Some(&client), &track, true);
        tokio::pin!(ask);
        let early = tokio::time::timeout(AGAIN - Duration::from_secs(1), &mut ask).await;
        assert!(early.is_err() && silent.accept().is_err(), "too early");
        assert!(ask.await.is_err());
        assert!(silent.accept().is_ok(), "it was not asked");
    }

    #[cfg(feature = "probe")]
    #[test]
    fn copied_timing_reverts_on_done_unless_the_user_tapped() {
        use crate::lyrics::{MiniLines, finish_taps, install, tap_line};

        let mut s = crate::probe::start("lyrics", true).unwrap();
        let copied = lines(1000);
        let sheet = Sheet {
            plain: copied.iter().map(|line| line.text.clone()).collect(),
            copied,
            ..Sheet::default()
        };
        install(&mut s, Arc::new(sheet), true);
        assert!(!MiniLines::new(&s).synced);
        s.lyrics.taps = Some(Vec::new());
        assert!(MiniLines::new(&s).synced);
        finish_taps(&mut s);
        assert!(!MiniLines::new(&s).synced);
        s.lyrics.taps = Some(Vec::new());
        s.position_ms = 1500;
        let lyric = s.lyrics.lines()[0].start;
        tap_line(&mut s, lyric);
        finish_taps(&mut s);
        assert!(s.lyrics.choice().tapped);
        assert_eq!(s.lyrics.active(1500), Some(0));
        assert_eq!(s.lyrics.active(1499), None);
        s.lyrics.immersive = true;
        s.lyrics.karaoke = true;
        s.lyrics.set_timing(Timing::default(), false);
        assert!(!MiniLines::new(&s).synced);
        assert!(!s.lyrics.karaoke);
        assert!(s.lyrics.immersive);
    }

    #[test]
    fn nudging_across_zero_does_not_destroy_original_starts_or_speed() {
        let mut lyrics = Lyrics {
            sheet: Some(Arc::new(Sheet {
                lines: lines(100),
                ..Sheet::default()
            })),
            timing: Timing {
                speed: 1.1,
                offset_ms: 0,
            },
            ..Lyrics::default()
        };
        lyrics.nudge(-1);
        assert_eq!(lyrics.active(0), Some(0));
        assert_eq!(lyrics.active(4_009), Some(0));
        assert_eq!(lyrics.active(4_010), Some(1));
        lyrics.nudge(1);
        assert_eq!(lyrics.active(109), None);
        assert_eq!(lyrics.active(110), Some(0));
        assert_eq!(lyrics.active(4_510), Some(1));
    }

    fn sped_up() -> Track {
        let mut track = featherplay_controller::fixtures::Fixtures::load()
            .unwrap()
            .radio()
            .unwrap()
            .remove(0);
        track.video_type = VideoType::Song;
        track.title = "Song - Sped Up".into();
        track.artists = vec![track.artists[0].clone(); 3];
        track
    }

    #[test]
    fn a_bad_word_file_leaves_the_good_line_timing() {
        let file = "version: 1.0
lines:
- text: Paper
  start_ms: 210000
  words:
  - text: Paper
    start_ms: 210000
- text: Bird
  start_ms: 211000
- text: Lantern
  start_ms: 212000";
        let synced =
            featherplay_lyrics::lrc::parse("[03:30]Paper\n[03:31]Bird\n[03:32]Lantern").unwrap();
        let sheet = |length, lines| {
            Sheet::library(
                (Text::Synced(lines), None),
                Some(1),
                Some(file),
                true,
                Some(Duration::from_secs(length)),
            )
        };
        assert!(!sheet(300, synced.clone()).words.is_empty());
        assert!(sheet(200, synced).words.is_empty());
        assert_eq!(sheet(200, lines(0)).lines, lines(0));
        assert_eq!(sheet(300, lines(0)).lines, lines(0));
    }

    #[tokio::test]
    async fn impossible_song_times_leave_the_text_without_a_false_reference() {
        let mut track = sped_up();
        track.title = "Song".into();
        track.duration = Some(Duration::from_secs(200));
        let own = own_lines(lines(210_000), "Source".into(), &track, None, false).await;
        assert!(own.lines.is_empty() && own.copied.is_empty());
        assert_eq!(own.plain.len(), 8);
        let words = Sheet {
            lines: lines(0),
            ..Sheet::default()
        };
        assert!(matches_reference(&words, &own, false));
    }

    #[tokio::test(start_paused = true)]
    async fn unplayable_words_never_replace_readable_lyrics() {
        let mut track = sped_up();
        track.title = "Song".into();
        track.duration = Some(Duration::from_secs(200));
        let own = own_lines(lines(240_000), "Source".into(), &track, None, false).await;
        for start in [240_000, 10_000] {
            let words = Sheet {
                lines: lines(start),
                credit: "Unison".into(),
                ..Sheet::default()
            };
            let sheet = best(
                Some(async { Ok(Some(words)) }),
                |_| async { own.clone() },
                false,
                track.duration,
            )
            .await;
            if start == 240_000 {
                assert!(sheet.lines.is_empty() && sheet.plain == own.plain);
            } else {
                assert_eq!(sheet.credit, "Unison");
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn one_decision_in_either_order() {
        let timed = |start| Sheet {
            lines: lines(start),
            ..Sheet::default()
        };
        let words = || Sheet {
            credit: "Words".into(),
            ..timed(0)
        };
        let plain = || Sheet {
            plain: vec!["Paper".into()],
            ..Sheet::default()
        };
        let different = || {
            let mut sheet = words();
            sheet.lines[2].text = "Paper".into();
            sheet
        };
        let empty = Sheet::default;
        // Arrival times, answers, then the single decision's time, source and retry.
        for (u, r, candidate, reference, at, won, retry) in [
            (100, 400, Some(words()), timed(0), 400, true, false),
            (100, 400, Some(words()), Sheet::failed(), 400, true, false),
            (100, 6400, Some(words()), timed(60_000), 6400, false, false),
            (100, 9000, Some(words()), timed(60_000), 9000, false, false),
            (400, 100, Some(words()), timed(0), 400, true, false),
            (400, 100, Some(different()), timed(0), 400, true, false),
            (400, 100, Some(words()), plain(), 400, true, false),
            (2400, 100, Some(different()), timed(0), 2100, false, true),
            (2400, 100, Some(words()), empty(), 2400, true, false),
            (400, 100, None, timed(0), 400, false, false),
            (7000, 8000, Some(words()), timed(0), 8000, false, true),
            (0, 8000, None, timed(0), 8000, false, false),
        ] {
            let start = tokio::time::Instant::now();
            let unison = async {
                tokio::time::sleep(Duration::from_millis(u)).await;
                Ok(candidate)
            };
            let answer = best(
                (u != 0).then_some(unison),
                |_| async {
                    tokio::time::sleep(Duration::from_millis(r)).await;
                    reference
                },
                false,
                Some(Duration::from_secs(200)),
            )
            .await;
            assert_eq!(
                (
                    start.elapsed().as_millis(),
                    answer.credit == "Words",
                    answer.retry_words
                ),
                (at, won, retry),
                "Unison {u}, reference {r}"
            );
            assert_eq!(answer.lines.len(), 8);
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_queued_answer_cannot_replace_the_next_songs_lyrics() {
        use crate::lyrics::{pick, sync};
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.lyrics_word_timed = true;
        pick(&mut s, Some(LyricsPick::None));
        // Let the first lookup post its answer, then change songs before the UI reads it.
        let job = &mut s.lyrics.loading.as_mut().unwrap().0;
        s.transport.runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), job)
                .await
                .expect("first lookup did not finish")
                .unwrap();
        });
        let mut next = s.lyrics.request.clone().unwrap();
        next.id = TrackId("next-song".into());
        let cached = Arc::new(Sheet {
            lines: lines(0),
            ..Sheet::default()
        });
        s.lyrics.cache.push_back((next.clone(), cached.clone()));
        s.player.as_mut().unwrap().current.as_mut().unwrap().id = next.id;
        sync(&mut s);
        s.drain();
        assert!(Arc::ptr_eq(s.lyrics.sheet.as_ref().unwrap(), &cached));
    }

    /// LRCLIB refuses at once, has nothing, or never responds. In all
    /// cases YouTube Music needs twenty more seconds to answer.
    #[tokio::test(start_paused = true)]
    async fn only_playable_waiting_words_limit_the_second_opinion() {
        use featherplay_core::model::{AlbumId, AlbumRef};
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", silent.local_addr().unwrap());
        let client = LrcLib::with_base(&base).unwrap();
        let mut track = sped_up();
        track.album = Some(AlbumRef {
            id: AlbumId("album".into()),
            title: "Album".into(),
        });
        track.duration = Some(Duration::from_secs(130));
        let (ready, waiting) = oneshot::channel();
        let late = second_opinion(waiting, async {
            tokio::time::sleep(Duration::from_millis(5300)).await;
            Sheet::failed()
        });
        let words = async {
            tokio::time::sleep(Duration::from_millis(5700)).await;
            let _ = ready.send(());
        };
        assert!(tokio::join!(late, words).0.is_none());
        // LRCLIB delay (None for a silent server), Unison, final time, source.
        for (delay, words_at, at, winner) in [
            (Some(0), Some(0), 5, "Words"),
            (Some(0), Some(6), 6, "Words"),
            (Some(2), Some(1), 7, "Words"),
            (None, Some(1), 15, "Words"),
            (None, None, 40, "Source"),
        ] {
            let start = tokio::time::Instant::now();
            let words = async {
                let Some(seconds) = words_at else {
                    return Ok(None);
                };
                tokio::time::sleep(Duration::from_secs(seconds)).await;
                Ok(Some(Sheet {
                    lines: lines(0),
                    words: vec![Vec::new(); 8],
                    credit: "Words".into(),
                    ..Sheet::default()
                }))
            };
            let reference = |waiting: oneshot::Receiver<()>| async {
                match delay {
                    Some(secs) => tokio::time::sleep(Duration::from_secs(secs)).await,
                    None => assert!(
                        library(Some(&client), &track, true, || waiting.is_empty())
                            .await
                            .is_err()
                    ),
                }
                second_opinion(waiting, async {
                    tokio::time::sleep(Duration::from_secs(20)).await;
                    own_lines(lines(0), "Source".into(), &track, Some(&client), true).await
                })
                .await
                .unwrap_or_default()
            };
            let sheet = best(Some(words), reference, true, track.duration).await;
            assert!(sheet.plain.is_empty());
            assert_eq!(sheet.lines.len(), 8);
            assert_eq!(!sheet.words.is_empty(), winner == "Words");
            assert_eq!(
                (start.elapsed().as_secs(), sheet.credit.as_str()),
                (at, winner),
                "{delay:?}, {words_at:?}"
            );
        }
    }

    /// The times of a sped-up song of 103 s that carries the original's, up to 119 s
    /// (2026-12-26): known without LRCLIB, and what was tapped on them still fits. Lines that
    /// could be the version's own wait for LRCLIB once, not once for each artist.
    #[tokio::test(start_paused = true)]
    async fn a_versions_lines_show_as_words_to_tap_only_when_known_to_be_copied() {
        let mut track = sped_up();
        track.duration = Some(Duration::from_secs(103));
        let copy: Vec<Line> = (0..18)
            .map(|i| Line {
                start: Duration::from_secs(7 * i),
                text: format!("Sung line number {i}"),
            })
            .collect();
        let ask = async |track: &Track, library: Option<&LrcLib>| {
            own_lines(copy.clone(), "Source".into(), track, library, false).await
        };
        let sheet = ask(&track, None).await;
        assert!(sheet.lines.is_empty() && sheet.from_song);
        assert_eq!((sheet.plain.len(), sheet.tappable()), (18, &copy[..]));
        let lyrics = Lyrics {
            sheet: Some(Arc::new(sheet)),
            timing: Timing {
                speed: 0.8,
                offset_ms: 0,
            },
            tapped: true,
            ..Lyrics::default()
        };
        assert_eq!(lyrics.active(78_399), Some(13));
        assert_eq!(lyrics.active(78_400), Some(14));

        // An LRCLIB that takes the searches and never answers.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", silent.local_addr().unwrap());
        let client = LrcLib::with_base(&base).unwrap();
        track.duration = Some(Duration::from_secs(130));
        let asked = tokio::time::Instant::now();
        assert_eq!(ask(&track, Some(&client)).await.lines, copy);
        assert!((VERSION_CHECK..VERSION_CHECK * 2).contains(&asked.elapsed()));
        // No other speed in the title: not asked about.
        track.title = "Song".into();
        track.duration = Some(Duration::from_secs(103));
        assert_eq!(ask(&track, Some(&client)).await.lines, copy);
        assert!(asked.elapsed() < VERSION_CHECK * 2);
    }

    #[test]
    fn a_word_timed_reading_cannot_take_the_place_of_the_original() {
        let make = |text: &str, words: bool| {
            let mut lines = lines(0);
            for line in &mut lines {
                line.text = text.to_owned();
            }
            let parts = |l: &Line| {
                vec![Part {
                    text: l.text.clone(),
                    start: l.start,
                    end: l.start + Duration::from_secs(2),
                    spaced: false,
                }]
            };
            Sheet {
                words: if words {
                    lines.iter().map(parts).collect()
                } else {
                    Vec::new()
                },
                lines,
                ..Sheet::default()
            }
        };
        let original = make("青い小包", false);
        assert!(!matches_reference(
            &make("Aoi kozutsumi", true),
            &original,
            false
        ));
        assert!(matches_reference(&make("青い小包", true), &original, false));
        assert!(!matches_reference(
            &make("Aoi kozutsumi", true),
            &Sheet {
                plain: original.lines.iter().map(|l| l.text.clone()).collect(),
                ..Sheet::default()
            },
            false
        ));
    }

    #[test]
    fn another_cut_cannot_win_by_changing_script_or_shortening_the_reference() {
        let song = |start, native: usize, count| {
            let mut lines = lines(start);
            lines.truncate(count);
            for (i, line) in lines.iter_mut().take(native).enumerate() {
                line.text = format!("달빛 우편함 파란 소포 {i}");
            }
            Sheet {
                lines,
                ..Sheet::default()
            }
        };
        let mut early = song(4_000, 0, 8);
        let mut accepted = Vec::new();
        for native in 1..=8 {
            let reference = song(64_000, native, 8);
            early.lines[native - 1].text = format!("dalbit upyeonham paran sopo {}", native - 1);
            if matches_reference(&early, &reference, false) {
                accepted.push(native);
            }
        }
        assert!(!matches_reference(&early, &song(4_000, 6, 8), false));
        assert!(!matches_reference(&early, &song(4_000, 4, 8), false));
        // The same words on more lines are still the original.
        let mut wrapped = song(4_000, 5, 8);
        wrapped.lines.extend(song(40_000, 0, 3).lines);
        assert!(matches_reference(&wrapped, &song(4_000, 5, 8), false));
        early.lines[0].text.push_str(" (달)");
        let stray =
            [64_000, 4_000].map(|start| matches_reference(&early, &song(start, 8, 8), false));
        let latin =
            [6, 5].map(|n| matches_reference(&song(4_000, 0, 8), &song(64_000, 0, n), false));
        assert_eq!((accepted, stray, latin), (vec![], [false; 2], [false; 2]));
        assert!(!matches_reference(&early, &song(4_000, 6, 8), false));
        assert!(matches_reference(
            &song(64_000, 0, 5),
            &song(64_000, 0, 5),
            false
        ));
    }

    #[test]
    fn a_partly_romanized_sheet_cannot_beat_native_lyrics() {
        let song = |native_kept: usize, native: usize, count: usize| {
            let lines: Vec<Line> = (0..count)
                .map(|i| Line {
                    start: Duration::from_secs(6 + 4 * i as u64),
                    text: if i < native_kept {
                        format!("달빛 우편함 파란 소포 {i}")
                    } else if i < native {
                        format!("dalbit upyeonham paran sopo {i}")
                    } else {
                        format!("Sung line number {i}")
                    },
                })
                .collect();
            Sheet {
                lines,
                ..Sheet::default()
            }
        };
        // Even a minority of original lines can be replaced at the same starts.
        let mixed = song(4, 4, 10);
        let accepted = [2, 0].map(|kept| matches_reference(&song(kept, 4, 10), &mixed, false));
        assert_eq!(accepted, [false; 2]);

        // Removing extra translations leaves the same sung words.
        let english = song(0, 0, 10);
        let mut translated = english.clone();
        translated.lines.extend_from_slice(&mixed.lines[..4]);
        translated.lines.sort_by_key(|l| l.start);
        assert!(matches_reference(&english, &translated, false));

        // A line break in the middle of those words is harmless too.
        let mut rewrapped = english.clone();
        rewrapped.lines[0].text = "Sung line".into();
        rewrapped.lines.insert(
            1,
            Line {
                start: Duration::from_secs(8),
                text: "number 0".into(),
            },
        );
        assert!(matches_reference(&rewrapped, &translated, false));

        let make = |kept| song(kept, 12, 20);
        let reference = make(12);
        assert!(!matches_reference(&make(6), &reference, false));
        assert!(!matches_reference(&make(9), &reference, false));
        assert!(matches_reference(&make(12), &reference, false));

        // Splitting 6 surviving native lines into 12 half-lines still loses half the script.
        let mut split_half = make(6);
        for i in 0..6 {
            let start = split_half.lines[i].start;
            split_half.lines[i].text = format!("달빛 우편함 {i}");
            split_half.lines.push(Line {
                start: start + Duration::from_millis(500),
                text: format!("파란 소포 {i}"),
            });
        }
        split_half.lines.sort_by_key(|l| l.start);
        assert!(!matches_reference(&split_half, &reference, false));

        // Wrapping a Latin line in a bilingual sheet keeps all native text.
        let mut bilingual = reference.clone();
        bilingual.lines.truncate(19);
        bilingual.lines[10].text = "Sung line number 10".into();
        bilingual.lines[11].text = "Sung line number 11".into();
        let mut wrapped = bilingual.clone();
        let last = wrapped.lines.last().unwrap().start;
        wrapped.lines.push(Line {
            start: last + Duration::from_secs(2),
            text: "Sung line number 19".into(),
        });
        assert!(matches_reference(&wrapped, &bilingual, false));
    }

    #[test]
    fn merged_native_lines_still_match_a_native_reference() {
        let reference = Sheet {
            lines: (0..40)
                .map(|i| Line {
                    start: Duration::from_secs(4 + 2 * i as u64),
                    text: format!("青い小包を運ぶ {i}"),
                })
                .collect(),
            ..Sheet::default()
        };
        // Merge 9 adjacent pairs (40 -> 31 lines) while keeping every native character.
        let mut merged_lines = Vec::new();
        let mut i = 0;
        while i < reference.lines.len() {
            if i < 18 {
                merged_lines.push(Line {
                    start: reference.lines[i].start,
                    text: format!(
                        "{} {}",
                        reference.lines[i].text,
                        reference.lines[i + 1].text
                    ),
                });
                i += 2;
            } else {
                merged_lines.push(reference.lines[i].clone());
                i += 1;
            }
        }
        assert_eq!(merged_lines.len(), 31);
        let merged = Sheet {
            lines: merged_lines,
            ..Sheet::default()
        };
        assert!(matches_reference(&merged, &reference, false));
    }

    #[test]
    fn word_by_word_off_still_uses_a_native_word_file_over_romanized_lines() {
        let lyricsfile = |items: &[(u64, &str)]| {
            let mut out = String::from("version: 1.0\nlines:\n");
            for &(ms, text) in items {
                out.push_str(&format!("- text: \"{text}\"\n  start_ms: {ms}\n  words:\n"));
                for (j, word) in text.split_whitespace().enumerate() {
                    let at = ms + j as u64 * 200;
                    out.push_str(&format!("  - text: \"{word}\"\n    start_ms: {at}\n"));
                }
            }
            out
        };
        // Mixed Korean + English (like a K-pop record whose syncedLyrics are romanized
        // while its lyricsfile is in Hangul + English).
        let mixed_romanized = [
            (1000, "Placeholder morning over the harbour"),
            (5000, "dalbit sopo"),
            (9000, "Every light along the water"),
            (13000, "Keep the window open"),
            (17000, "Paper boats are drifting slowly"),
            (21000, "paran bada"),
            (25000, "Nobody counts the hours"),
            (29000, "Sing it back across the river"),
        ];
        let mixed_native = [
            (1000, "Placeholder morning over the harbour"),
            (5000, "달빛 소포"),
            (9000, "Every light along the water"),
            (13000, "Keep the window open"),
            (17000, "Paper boats are drifting slowly"),
            (21000, "파란 바다"),
            (25000, "Nobody counts the hours"),
            (29000, "Sing it back across the river"),
        ];
        let to_lines = |items: &[(u64, &str)]| -> Vec<Line> {
            items
                .iter()
                .map(|&(ms, text)| Line {
                    start: Duration::from_millis(ms),
                    text: text.into(),
                })
                .collect()
        };
        let mixed_file = lyricsfile(&mixed_native);
        let sheet = Sheet::library(
            (Text::Synced(to_lines(&mixed_romanized)), None),
            Some(2118076),
            Some(&mixed_file),
            false,
            Some(Duration::from_secs(200)),
        );
        assert!(sheet.words.is_empty(), "Word by word is off");
        assert!(
            sheet.lines.iter().any(|l| enrich::has_non_latin(&l.text)),
            "should recover native lines from lyricsfile when syncedLyrics are romanized"
        );
        assert_eq!(sheet.lines[1].text, "달빛 소포");

        // Pure Korean (no shared English lines): phonetic matching still rescues native lines.
        let pure_romanized = [
            (1000, "dalbit sopo"),
            (5000, "paran bada"),
            (9000, "haneul gureum"),
            (13000, "baram norae"),
            (17000, "maeum sarang"),
            (21000, "sigan byeolbit"),
        ];
        let pure_native = [
            (1000, "달빛 소포"),
            (5000, "파란 바다"),
            (9000, "하늘 구름"),
            (13000, "바람 노래"),
            (17000, "마음 사랑"),
            (21000, "시간 별빛"),
        ];
        let pure_file = lyricsfile(&pure_native);
        let pure_sheet = Sheet::library(
            (Text::Synced(to_lines(&pure_romanized)), None),
            Some(42),
            Some(&pure_file),
            false,
            Some(Duration::from_secs(200)),
        );
        assert!(pure_sheet.words.is_empty());
        assert_eq!(pure_sheet.lines[0].text, "달빛 소포");

        // Control: an unrelated non-Latin translation in lyricsfile must NOT replace English lines.
        let english = [
            (1000, "Placeholder morning over the harbour"),
            (5000, "Every light along the water"),
            (9000, "Keep the window open tonight"),
            (13000, "Paper boats are drifting slowly"),
            (17000, "Nobody counts the hours here"),
            (21000, "Sing it back across the river"),
        ];
        let unrelated_file = lyricsfile(&pure_native);
        let kept = Sheet::library(
            (Text::Synced(to_lines(&english)), None),
            Some(99),
            Some(&unrelated_file),
            false,
            Some(Duration::from_secs(200)),
        );
        assert!(kept.words.is_empty());
        assert!(!kept.lines.iter().any(|l| enrich::has_non_latin(&l.text)));
    }

    #[tokio::test(start_paused = true)]
    async fn early_unison_failure_does_not_cache_a_miss() {
        for error in [
            unison::Error::RateLimited,
            unison::Error::Network("status 503".into()),
            unison::Error::Network("connection dropped".into()),
        ] {
            let words = async { unison_sheet("harbourVid1", Err(error)) };
            let answer = best(
                Some(words),
                |_| async {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    Sheet::default()
                },
                false,
                None,
            )
            .await;
            assert_eq!(answer.rank(), 0);
            assert!(answer.failed && answer.retry_words && !answer.outage);
        }
        let miss = async { unison_sheet("harbourVid1", Ok(unison::Lookup::Missed)) };
        let answer = best(Some(miss), |_| async { Sheet::default() }, false, None).await;
        assert!(!answer.failed && !answer.retry_words);
    }

    #[test]
    fn reference_overrules_a_faster_answer_for_another_recording() {
        let early = Sheet {
            lines: lines(100),
            ..Sheet::default()
        };
        let later = Sheet {
            lines: lines(60_000),
            ..Sheet::default()
        };
        assert!(!matches_reference(&early, &later, false));
        let copied = Sheet {
            copied: early.lines.clone(),
            ..Sheet::default()
        };
        assert!(!matches_reference(&early, &copied, false));
        // Another timing beats copied lines, but not for a slowed or sped-up version.
        assert!(!matches_reference(&later, &copied, true));
        assert!(matches_reference(&later, &copied, false));
        let mut lyrics = Lyrics {
            sheet: Some(Arc::new(copied)),
            ..Lyrics::default()
        };
        assert_eq!(lyrics.active(4_100), None);
        lyrics.taps = Some(Vec::new());
        assert_eq!(lyrics.active(4_100), Some(1));
    }
}
