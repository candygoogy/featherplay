//! Requests and provider ranking stay off the UI thread. A matching line-timed
//! recording is the reference even when a faster word-timed source arrives first.
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use featherplay_controller::{catalog::Source, task};
use featherplay_core::{
    i18n,
    model::{Track, TrackId, VideoType},
};
use featherplay_lyrics::{
    Line, Lyrics as Text, Part, WordLine, agree, enrich,
    lrc::MAX_LINE,
    lrclib::{self, LrcLib, Record},
    lyrictified,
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
/// How long such a version may show nothing before the words that came show without times.
/// LRCLIB mostly answers a request within half a second, but may take its whole time limit.
const WORDS_WAIT: Duration = Duration::from_secs(4);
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

    /// Its words to read while nobody knows whose times it has.
    fn untimed(&self) -> Self {
        Self {
            plain: self.lines.iter().map(|line| line.text.clone()).collect(),
            companion: self.companion.clone(),
            credit: self.credit.clone(),
            url: self.url.clone(),
            by: self.by.clone(),
            ..Self::default()
        }
    }

    fn library(
        (text, companion): (Text, Option<Companion>),
        id: Option<u64>,
        file: Option<&str>,
        words: bool,
    ) -> Self {
        let credit = featherplay_core::tr!("Lyrics from LRCLIB").to_string();
        let mut sheet = match text {
            Text::Synced(lines) => {
                if words
                    && let Some(parts) = file.and_then(featherplay_lyrics::words::parse_lyricsfile)
                    && !loses_script(&lines, parts.iter().map(|l| l.text.as_str()))
                {
                    let mut timed = Self::timed(parts, credit);
                    timed.companion = companion.and_then(|c| c.for_lines(&lines, &timed.lines));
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
    mut show: impl FnMut(Arc<Sheet>, bool),
) {
    if let Some(selected) = chosen(pick, &key) {
        show(Arc::new(selected), true);
        return;
    }
    if let Source::Fixtures(f) = &*source {
        let f = f.clone();
        let sheet = match task::blocking(move || f.demo_lyrics(&track.id)).await {
            Ok(Ok(Some((lines, credit)))) => Sheet {
                lines,
                credit,
                record: Some(DEMO_RECORD),
                ..Sheet::default()
            },
            Ok(Ok(None)) => Sheet::default(),
            _ => Sheet::failed(),
        };
        show(Arc::new(sheet), true);
        return;
    }
    // A probe never reaches any HTTP client, even if its catalog changes.
    if !online(&source) {
        show(Arc::new(Sheet::failed()), true);
        return;
    }
    if !key.words {
        show(Arc::new(reference(&source, &track, &key).await), true);
        return;
    }
    let a = lyrictified(&track);
    let b = unison(&track);
    let c = reference(&source, &track, &key);
    let another_speed = lrclib::at_another_speed(&track.display_title());
    show_best(a, b, c, another_speed, show).await;
}

/// Shows the best of the word providers' answers and the reference as they come.
async fn show_best(
    a: impl Future<Output = Option<Sheet>>,
    b: impl Future<Output = Option<Sheet>>,
    c: impl Future<Output = Sheet>,
    another_speed: bool,
    mut show: impl FnMut(Arc<Sheet>, bool),
) {
    let wait = async { tokio::time::sleep(WORDS_WAIT).await };
    tokio::pin!(a, b, c, wait);
    let mut pending = [true; 3];
    let mut answers = [None, None, None];
    let mut showing = None;
    let mut waiting = another_speed;
    loop {
        let (rank, answer) = tokio::select! {
            result = &mut a, if pending[0] => (0, result),
            result = &mut b, if pending[1] => (1, result),
            result = &mut c, if pending[2] => (2, Some(result)),
            () = &mut wait, if waiting => (3, None),
        };
        if rank < 3 {
            pending[rank] = false;
            answers[rank] = answer.map(Arc::new);
        }
        waiting &= rank < 2;
        if waiting {
            continue;
        }
        // Its lines may have the original's times: only the reference can say so.
        let untimed = another_speed && pending[2];
        let Some(best) = winner(&answers, another_speed) else {
            continue;
        };
        let sheet = answers[best].as_ref().unwrap();
        let done = !pending.contains(&true)
            || (!pending[2] && !sheet.words.is_empty() && !pending[..best].contains(&true));
        let view = Some((best, untimed));
        if done || (showing != view && (!sheet.lines.is_empty() || !sheet.plain.is_empty())) {
            let mut sheet = if untimed {
                Arc::new(sheet.untimed())
            } else {
                sheet.clone()
            };
            if best != 2
                && sheet.companion.is_none()
                && let Some(reference) = &answers[2]
                && let Some(other) = &reference.companion
                && let Some(other) = other.for_lines(&reference.lines, &sheet.lines)
            {
                Arc::make_mut(&mut sheet).companion = Some(other);
            }
            show(sheet, done);
            showing = view;
        }
        if done {
            break;
        }
    }
}

/// A word source can contain just the pronunciation. Agreement deliberately
/// accepts different scripts, but taking only Latin letters would lose the
/// original even with Romanize off.
fn loses_script<'a>(reference: &[Line], mut candidate: impl Iterator<Item = &'a str>) -> bool {
    if candidate.any(enrich::has_non_latin) {
        return false;
    }
    let mut native = 0;
    let mut sung = 0;
    for line in reference.iter().filter(|l| !l.text.trim().is_empty()) {
        native += usize::from(enrich::has_non_latin(&line.text));
        sung += 1;
    }
    native >= 4 && native * 5 >= sung * 4
}

/// The best answer so far. At `another_speed` a reference with the original's times stands
/// alone: what is tapped on its lines fits no others.
fn winner(answers: &[Option<Arc<Sheet>>; 3], another_speed: bool) -> Option<usize> {
    let reference = answers[2].as_ref();
    answers
        .iter()
        .enumerate()
        .filter_map(|(rank, answer)| {
            let answer = answer.as_ref()?;
            if rank != 2
                && let Some(r) = reference
                && ((!r.lines.is_empty()
                    && (loses_script(&r.lines, answer.lines.iter().map(|l| l.text.as_str()))
                        || !agree::agrees(&answer.lines, &r.lines)))
                    || (!r.copied.is_empty()
                        && (another_speed || lrclib::same_timing(&r.copied, &answer.lines))))
            {
                return None;
            }
            Some((answer.words.is_empty(), rank))
        })
        .min()
        .map(|(_, rank)| rank)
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
    } else {
        sheet.lines = lines;
    }
    sheet
}

/// What LRCLIB has for the song. An error when it doesn't answer.
async fn library(client: Option<&LrcLib>, track: &Track, words: bool) -> Result<Option<Sheet>, ()> {
    let artist = track.artists.first();
    let query = lrclib::Query {
        title: track.display_title().into_owned(),
        artist: artist.map(|a| a.name.clone()).unwrap_or_default(),
        album: track.album.as_ref().map(|a| a.title.clone()),
        duration: track.duration,
    };
    let found = client.ok_or(())?.find(&query).await.map_err(drop)?;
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
    let mut sheet = Sheet::library((lyrics, companion), id, lyricsfile.as_deref(), words);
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
) -> Result<Option<Sheet>, ()> {
    tokio::time::sleep(AGAIN).await;
    library(client, track, words).await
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

/// LRCLIB answers again. Words that show only make way for ones with times.
pub(super) fn came_back(s: &mut State, found: Option<Sheet>) {
    let Some(old) = &s.lyrics.sheet else { return };
    let found = found.filter(|sheet| !sheet.lines.is_empty() || old.plain.is_empty());
    let sheet = found.unwrap_or_else(|| old.settled());
    super::install(s, sheet.into(), true);
}

async fn reference(source: &Source, track: &Track, key: &Request) -> Sheet {
    let mut fallback = None;
    let mut failed = false;
    if key.library {
        match library(LIBRARY.as_ref(), track, key.words).await {
            Ok(Some(sheet)) if !sheet.lines.is_empty() => return sheet,
            Ok(sheet) => fallback = sheet,
            Err(()) => failed = true,
        }
    }
    match source.lyrics(&track.id).await {
        Ok(Some(SongLyrics::Timed(t))) => {
            let line = |line: TimedLine| Line {
                start: line.start,
                text: line.text,
            };
            let lines = t.lines.into_iter().map(line).collect();
            let library = LIBRARY.as_ref().filter(|_| key.library);
            let credit = t.source.unwrap_or_default();
            own_lines(lines, credit, track, library, failed).await
        }
        result => fallback.unwrap_or_else(|| without_times(result.ok(), failed)),
    }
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

async fn lyrictified(track: &Track) -> Option<Sheet> {
    static CLIENT: LazyLock<Option<lyrictified::Lyrictified>> =
        LazyLock::new(|| lyrictified::Lyrictified::new().ok());
    let query = lyrictified::Query {
        song: track.display_title().into_owned(),
        artists: track.artists.iter().map(|a| a.name.clone()).collect(),
    };
    let lookup = CLIENT.as_ref()?.find(&query);
    let lyrictified::Lookup::Found { lines, .. } =
        tokio::time::timeout(Duration::from_secs(15), lookup)
            .await
            .ok()?
            .ok()?
    else {
        return None;
    };
    let mut sheet = Sheet::timed(
        lines,
        featherplay_core::tr!("Lyrics from Lyrictified").to_string(),
    );
    sheet.url = Some("https://api.lyrictified.xyz/".into());
    Some(sheet)
}

async fn unison(track: &Track) -> Option<Sheet> {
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
    let lookup = CLIENT.as_ref()?.find_track(&track.id.0, song.as_ref());
    let unison::Lookup::Words {
        lines,
        video,
        submitter,
        curator,
        ..
    } = tokio::time::timeout(Duration::from_secs(12), lookup)
        .await
        .ok()?
        .ok()?
    else {
        return None;
    };
    let mut sheet = Sheet::timed(
        lines,
        featherplay_core::tr!("Lyrics from Unison").to_string(),
    );
    sheet.url = unison::song_page(video.as_deref().unwrap_or(&track.id.0));
    sheet.by = submitter.map(|name| (name, curator.as_deref().and_then(unison::curator_page)));
    Some(sheet)
}

/// What stands under a line: its translation into a language, or how it is read
/// in Latin letters.
type Language = Option<&'static str>;
pub(super) type Rows = Arc<[Option<String>]>;
/// Answers by the text of their line. An empty one had nothing useful.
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
    ) {
        let at = self.answers.iter().position(|(id, _)| id == song);
        let old = at.and_then(|at| self.answers.remove(at));
        let mut kinds = old.map(|(_, kinds)| kinds).unwrap_or_default();
        let known: &mut Known = kinds.entry(kind).or_default();
        let asked = asked.iter().zip(answers);
        known.extend(
            asked
                .filter(|(line, _)| !line.is_empty())
                .map(|(line, answer)| (same_text(line), answer)),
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
    fn lacks(&self, song: &TrackId, kind: Language, lines: &[String]) -> Option<Vec<String>> {
        let known = self.known(song, kind);
        let asks = |line: &str| {
            !line.trim().is_empty()
                && (kind.is_some() || enrich::has_non_latin(line))
                && known.is_none_or(|known| !known.contains_key(&same_text(line)))
        };
        lines.iter().any(|line| asks(line)).then(|| {
            let ask = |line: &String| {
                if asks(line) {
                    line.clone()
                } else {
                    String::new()
                }
            };
            lines.iter().map(ask).collect()
        })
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
        let found = |kind: Language| -> Option<Rows> {
            if kind.is_none()
                && let Some(local) = &sheet.companion
            {
                return Some(local.rows.clone());
            }
            let known = self.known(song, kind)?;
            let rows = lines.iter().map(|line| known.get(&same_text(line)));
            let rows: Vec<_> = rows.collect();
            let any = rows.iter().any(Option::is_some);
            any.then(|| rows.into_iter().map(|row| row.cloned().flatten()).collect())
        };
        let kept = || Some((self.said, found(Some(self.said?))?));
        let (said, translated) = target
            .and_then(|_| found(target).map(|rows| (target, rows)).or_else(kept))
            .unwrap_or_default();
        let romanized = romanize.then(|| found(None)).flatten().unwrap_or_default();
        if (&translated, &romanized) != (&self.translated, &self.romanized) {
            self.revision = self.revision.wrapping_add(1);
        }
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
    if let Some(local) = &l.sheet.as_ref()?.companion {
        return local.rows.get(index)?.as_deref();
    }
    l.extra
        .known(&l.request.as_ref()?.id, None)?
        .get(&same_text(original))?
        .as_deref()
}

/// Translations are only requested for visible lines. Discord romanization
/// is an independent opt-in and never requests a translation.
pub(super) fn wanted(s: &State) -> Option<(Language, bool)> {
    let (target, romanize) = chosen_kinds(s);
    let l = &s.lyrics;
    let sheet = l.sheet.as_ref()?;
    // A provisional word provider can precede the reference carrying the
    // reading. Lay known rows immediately, but wait before sending any text.
    if l.loading.is_some() && l.request.as_ref().is_some_and(|k| k.words) {
        return None;
    }
    let visible = super::added_visible(s);
    let target = target.filter(|_| visible);
    let discord = super::discord::enabled(s)
        && s.settings.discord_options.romanize_lyrics
        && l.karaoke_ready();
    let romanize = ((romanize && visible) || discord) && sheet.companion.is_none();
    let any = sheet.rank() > 0 || !l.lines().is_empty();
    let asks = any && (target.is_some() || romanize);
    asks.then_some((target, romanize))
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
    let lines: Vec<String> = if synced {
        let lines = sheet.tappable().iter();
        lines.map(|line| line.text.clone()).collect()
    } else {
        sheet.plain.clone()
    };
    l.extra.trim(&song, &lines);
    l.extra.lay(&song, sheet, &lines, target, romanize);
    l.extra.laid = laid;
    if target.is_none() || !matches!(l.extra.jobs.get(&target), Some((_, None))) {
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
        let Some(asked) = l.extra.lacks(&song, kind, &lines) else {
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
        extra.jobs.remove(&kind);
        extra.learn(&key.id, kind, asked, answer.lines);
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
        if fell_back {
            let failed = Message::new(s.tr("Couldn't translate the lyrics."))
                .failed()
                .topic(Topic::Translation)
                .act(s.tr("Try again"), move |s| retry_translation(s, kind, id));
            s.tell(failed);
        }
    }
    decorate(s);
}

fn retry_translation(s: &mut State, kind: Language, id: u64) {
    let extra = &mut s.lyrics.extra;
    if matches!(extra.jobs.get(&kind), Some((at, None)) if *at == id) {
        extra.jobs.remove(&kind);
        extra.laid = None;
        decorate(s);
    }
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
    l.extra.learn(&song, kind, &lines, answers);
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
    if already_in_target(batch.detected_language.as_deref(), target) {
        batch.lines = vec![None; lines.len()];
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

/// The lines up to and including the `FIRST_CHUNK`th non-blank one.
fn first_chunk_len(lines: &[String]) -> usize {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .nth(FIRST_CHUNK - 1)
        .map_or(lines.len(), |(index, _)| index + 1)
}

/// Whether the language Google detected is already `target`: the same language, unless
/// both name a region or script and those differ (`pt-PT` isn't `pt-BR`, `zh-TW` isn't
/// `zh-CN`). A bare `pt` counts for `pt-BR`: a Portuguese song needs no Portuguese line under
/// each line, so it sends no more than the first chunk, as an English song does for `en`.
fn already_in_target(detected: Option<&str>, target: &str) -> bool {
    let Some(detected) = detected else {
        return false;
    };
    let (language, detail) = detected.split_once(['-', '_']).unwrap_or((detected, ""));
    let (want, want_detail) = target.split_once(['-', '_']).unwrap_or((target, ""));
    language.eq_ignore_ascii_case(want)
        && (detail.is_empty() || want_detail.is_empty() || detail.eq_ignore_ascii_case(want_detail))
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
            let lines = lyrictified::parse_lyrics("elrc", &file).unwrap();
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

    /// The answer is kept with the pick, shown while the song plays, and never put on
    /// another pick.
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
        time_pick(&mut s, song, 7, FILE.into());
        assert_eq!(kept(&s).as_deref(), Some(FILE));
        let sheet = s.lyrics.sheet.as_ref().unwrap();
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
    fn asks(s: &mut State, kind: Language) -> u64 {
        let job = task::boxed_on(&s.transport.runtime, std::future::pending());
        let extra = &mut s.lyrics.extra;
        extra.count += 1;
        extra.jobs.insert(kind, (extra.count, Some(Job(job))));
        extra.count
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
        let lacks = |s: &State, kind| s.lyrics.extra.lacks(&song, kind, &lines);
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

    /// A word answer that is there at once, or after six seconds, and a reference that takes
    /// twenty: an LRCLIB that failed, so it isn't searched again, then YouTube Music's lines.
    #[tokio::test(start_paused = true)]
    async fn words_wait_four_seconds_for_a_versions_reference_and_then_show_untimed() {
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", silent.local_addr().unwrap());
        let client = LrcLib::with_base(&base).unwrap();
        let mut track = sped_up();
        track.duration = Some(Duration::from_secs(130));
        // When, how many plain and timed lines, whether by the word, and whether that is all.
        let untimed = |at| (at, 8, 0, false, false);
        let timed = |at| (at, 0, 8, true, true);
        for (another_speed, answered, want) in [
            (true, 0, [untimed(4), timed(20)]),
            (true, 6, [untimed(6), timed(20)]),
            (false, 0, [(0, 0, 8, true, false), timed(20)]),
        ] {
            let start = tokio::time::Instant::now();
            let words = async {
                tokio::time::sleep(Duration::from_secs(answered)).await;
                Some(Sheet {
                    lines: lines(0),
                    words: vec![Vec::new(); 8],
                    credit: "Words".into(),
                    ..Sheet::default()
                })
            };
            let reference = async {
                tokio::time::sleep_until(start + Duration::from_secs(20)).await;
                own_lines(lines(0), "Source".into(), &track, Some(&client), true).await
            };
            let mut shown = Vec::new();
            let none = std::future::pending();
            show_best(words, none, reference, another_speed, |sheet, done| {
                assert_eq!((&sheet.credit[..], sheet.record), ("Words", None));
                shown.push((
                    start.elapsed().as_secs(),
                    sheet.plain.len(),
                    sheet.lines.len(),
                    !sheet.words.is_empty(),
                    done,
                ));
            })
            .await;
            assert_eq!(
                shown, want,
                "another speed {another_speed}, at {answered} s"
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
            Arc::new(Sheet {
                words: if words {
                    lines.iter().map(parts).collect()
                } else {
                    Vec::new()
                },
                lines,
                ..Sheet::default()
            })
        };
        let mut answers = [
            Some(make("Aoi kozutsumi", true)),
            None,
            Some(make("青い小包", false)),
        ];
        assert_eq!(winner(&answers, false), Some(2));
        answers[1] = Some(make("青い小包", true));
        assert_eq!(winner(&answers, false), Some(1));
    }

    #[test]
    fn reference_overrules_a_faster_answer_for_another_recording() {
        let early = Arc::new(Sheet {
            lines: lines(100),
            ..Sheet::default()
        });
        let mut answers = [Some(early.clone()), None, None];
        assert_eq!(winner(&answers, false), Some(0));
        answers[2] = Some(Arc::new(Sheet {
            lines: lines(60_000),
            ..Sheet::default()
        }));
        assert_eq!(winner(&answers, false), Some(2));
        answers[2] = Some(Arc::new(Sheet {
            copied: early.lines.clone(),
            ..Sheet::default()
        }));
        assert_eq!(winner(&answers, false), Some(2));
        // Another timing beats copied lines, but not for a slowed or sped-up version.
        answers[0] = Some(Arc::new(Sheet {
            lines: lines(60_000),
            ..Sheet::default()
        }));
        assert_eq!(winner(&answers, true), Some(2));
        assert_eq!(winner(&answers, false), Some(0));
        let mut lyrics = Lyrics {
            sheet: answers[2].clone(),
            ..Lyrics::default()
        };
        assert_eq!(lyrics.active(4_100), None);
        lyrics.taps = Some(Vec::new());
        assert_eq!(lyrics.active(4_100), Some(1));
    }
}
