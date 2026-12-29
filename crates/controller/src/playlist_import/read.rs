//! `read`: which form a file has, and the songs it names.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;

use super::csv::Rows;
use super::{Import, LeftOut, List, Song, Unreadable};
use crate::link::id_chars;

pub const MAX_BYTES: usize = 10 * 1024 * 1024;
/// Rows that are no songs count too.
pub const MAX_SONGS: usize = 10_000;
/// In a title, the artists, an album or a list's name.
pub const MAX_LETTERS: usize = 500;

/// How many rows are looked at to tell a file's form.
const SAMPLE: usize = 20;
/// Of the rows that are no song, so many are kept, and so many letters of each.
const LINES: usize = 20;
const LINE: usize = 120;
/// Of the columns that can be the artist's, so many are asked about.
const ASKS: usize = 3;
/// The files of songs, by the ends of their names.
const SOUNDS: [&str; 11] = [
    "mp3", "flac", "m4a", "ogg", "opus", "wav", "wma", "aac", "aiff", "alac", "ape",
];

/// The lists in a file: CSV by the names of its columns, tabs, Google Takeout, Spotify's data
/// file, M3U, or lines of "artist - title". `file_name` names a list the file doesn't.
pub fn read(bytes: &[u8], file_name: &str) -> Result<Import, Unreadable> {
    if bytes.len() > MAX_BYTES {
        return Err(Unreadable::TooLarge);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return Err(Unreadable::Packed);
    }
    let text = decode(bytes);
    let text = text.trim_matches([' ', '\r', '\n']);
    // A line for Excel, which names the separator.
    let text = match text.get(..4) {
        Some(sep) if sep.eq_ignore_ascii_case("sep=") => text
            .find(['\r', '\n'])
            .map_or("", |at| text[at..].trim_start()),
        _ => text,
    };
    if text.is_empty() {
        return Err(Unreadable::NoSongs);
    }
    if text.contains('\0') || text.starts_with("<?xml") || text.starts_with("<playlist") {
        return Err(Unreadable::NotAList);
    }
    let mut found = Found::new(file_name);
    let manifest = lines(text).any(|line| line.starts_with("#EXT-X-"));
    let table = header(text);
    let names_artists = table.as_ref().is_some_and(|(_, c)| c.artist.is_some());
    if text.starts_with('{') || is_json_list(text) {
        found.json(text)?;
    } else if manifest || is_m3u(text, file_name) {
        found.m3u(text, manifest)?;
    } else if !names_artists && is_takeout(text) {
        found.takeout(text)?;
    } else if let Some((separator, columns)) = table {
        let asks = if columns.artist.is_none() && columns.title.is_some() && columns.id.is_none() {
            columns.unnamed(text, separator)
        } else {
            Vec::new()
        };
        found.table(text, separator, &columns, (true, &asks))?;
    } else if mostly_two_sides(text) {
        found.lines(text)?;
    } else if let Some(separator) = bare_table(text) {
        found.sides_guessed = true;
        found.table(
            text,
            separator,
            &bare_columns(text, separator),
            (false, &[]),
        )?;
    } else {
        return Err(Unreadable::NotAList);
    }
    let artists = found.artists();
    found.lists.retain(|l| !l.songs.is_empty());
    if found.lists.is_empty() {
        return Err(Unreadable::NoSongs);
    }
    Ok(Import {
        lists: found.lists,
        left_out: found.left_out,
        sides_guessed: found.sides_guessed,
        artists,
    })
}

/// UTF-8, also with a broken letter in it, UTF-16 with its mark, else Windows-1252.
fn decode(bytes: &[u8]) -> Cow<'_, str> {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = rest.as_chunks::<2>().0.iter().map(|&b| unit(b));
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
    };
    if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        return Cow::Owned(utf16(rest, u16::from_le_bytes));
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        return Cow::Owned(utf16(rest, u16::from_be_bytes));
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => {
            let text = String::from_utf8_lossy(bytes);
            let broken = |c: &char| *c == char::REPLACEMENT_CHARACTER;
            let others = text.chars().filter(|c| !c.is_ascii());
            let (broken, whole): (Vec<char>, Vec<char>) = others.partition(broken);
            if whole.len() > broken.len() {
                return Cow::Owned(text.into_owned());
            }
            Cow::Owned(bytes.iter().map(|&b| windows_1252(b)).collect())
        }
    }
}

fn windows_1252(byte: u8) -> char {
    /// 0x80 to 0x9F; the rest is Latin-1.
    const HIGH: [char; 32] = [
        '€', '\u{FFFD}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{FFFD}', 'Ž',
        '\u{FFFD}', '\u{FFFD}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ',
        '\u{FFFD}', 'ž', 'Ÿ',
    ];
    match byte {
        0x80..=0x9F => HIGH[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

/// The headings of the columns, their letters only: "Artist Name(s)" is `artistnames`. As
/// exports write them in the languages they have, and other tools in the usual ones. The
/// first that is there counts.
const TITLE: &[&str] = &[
    "trackname",
    "tracktitle",
    "songname",
    "title",
    "song",
    "name",
    "titel",
    "songtitel",
    "liedname",
    "lied",
    "nomdutitre",
    "titre",
    "nomdelachanson",
    "chanson",
    "morceau",
    "nombredelacanción",
    "título",
    "canción",
    "nombre",
    "nomedafaixa",
    "faixa",
    "música",
    "nome",
    "nomedellatraccia",
    "titolo",
    "brano",
    "canzone",
    "traccia",
    "nummernaam",
    "låtensnamn",
    "låttitel",
    "låt",
    "sangtitel",
    "sang",
    "tittel",
    "kappale",
    "nimi",
    "nazwautworu",
    "tytuł",
    "utwór",
    "název",
    "skladba",
    "cím",
    "titlu",
    "parçaadı",
    "şarkıadı",
    "şarkı",
    "başlık",
    "названиетрека",
    "название",
    "песня",
    "трек",
    "назва",
    "пісня",
    "όνομακομματιού",
    "τίτλος",
    "όνομα",
    "اسمالأغنية",
    "العنوان",
    "שםהשיר",
    "כותרת",
    "トラック名",
    "曲名",
    "タイトル",
    "曲",
    "제목",
    "곡명",
    "노래",
    "곡",
    "曲目名称",
    "曲目名稱",
    "歌名",
    "歌曲名称",
    "歌曲名稱",
    "歌曲",
    "标题",
    "標題",
    "tênbàihát",
    "bàihát",
    "judul",
    "lagu",
    "nummer",
];
const ARTIST: &[&str] = &[
    "artistnames",
    "artistname",
    "artists",
    "artist",
    "künstlernamen",
    "künstlername",
    "künstler",
    "interpret",
    "interpreten",
    "nomsdelartiste",
    "artiste",
    "artistes",
    "interprète",
    "nombresdelartista",
    "artista",
    "artistas",
    "nomesdoartista",
    "nomedellartista",
    "artisti",
    "naamvanartiest",
    "artiest",
    "artiesten",
    "artistensnamn",
    "artister",
    "kunstner",
    "esittäjä",
    "wykonawca",
    "artysta",
    "umělec",
    "előadó",
    "sanatçıadı",
    "sanatçı",
    "исполнитель",
    "артист",
    "виконавець",
    "όνοματακαλλιτέχνη",
    "καλλιτέχνης",
    "أسماءالفنانين",
    "الفنان",
    "אמן",
    "アーティスト名",
    "アーティスト",
    "歌手",
    "아티스트",
    "가수",
    "艺人名称",
    "藝人名稱",
    "artist名",
    "艺人",
    "藝人",
    "nghệsĩ",
    "artis",
    "penyanyi",
];
const ALBUM: &[&str] = &[
    "albumname",
    "albumtitle",
    "album",
    "albumtitel",
    "nomdelalbum",
    "nombredelálbum",
    "álbum",
    "nomedoálbum",
    "nomedellalbum",
    "naamvanalbum",
    "albumetsnamn",
    "albümadı",
    "albüm",
    "альбом",
    "όνομαάλμπουμ",
    "άλμπουμ",
    "اسمالألبوم",
    "الألبوم",
    "אלבום",
    "アルバム名",
    "アルバム",
    "앨범",
    "专辑名称",
    "專輯名稱",
    "專輯名",
    "专辑",
    "專輯",
];
const LIST: &[&str] = &[
    "playlistname",
    "playlist",
    "wiedergabeliste",
    "listedelecture",
    "listadereproducción",
    "плейлист",
    "プレイリスト",
    "플레이리스트",
    "播放列表",
    "播放清單",
];
const LENGTH: &[&str] = &[
    "trackdurationms",
    "durationms",
    "duration",
    "length",
    "time",
    "trackdauerms",
    "dauer",
    "spieldauer",
    "länge",
    "zeit",
    "duréedutitrems",
    "durée",
    "duracióndelacanciónms",
    "duración",
    "duraçãodafaixams",
    "duração",
    "duratadellatracciams",
    "durata",
    "nummerduurms",
    "duur",
    "tijd",
    "låtlängdms",
    "längd",
    "tid",
    "varighed",
    "varighet",
    "kesto",
    "czastrwania",
    "czas",
    "délka",
    "parçasüresims",
    "süre",
    "длительность",
    "время",
    "тривалість",
    "διάρκειακομματιούms",
    "διάρκεια",
    "مدةالأغنيةبالملليثانية",
    "المدة",
    "トラックの長さミリ秒",
    "長さ",
    "再生時間",
    "時間",
    "재생시간",
    "길이",
    "曲目时长毫秒",
    "曲目時長毫秒",
    "曲目長度毫秒",
    "时长",
    "時長",
];

/// Where a table has what.
#[derive(Default)]
struct Columns {
    title: Option<usize>,
    artist: Option<usize>,
    album: Option<usize>,
    list: Option<usize>,
    isrc: Option<usize>,
    id: Option<usize>,
    /// The column that says song, album or artist.
    kind: Option<usize>,
    length: Option<usize>,
    /// `length` is in milliseconds.
    millis: bool,
}

impl Columns {
    /// By the header's words. The ids and addresses of other services aren't looked at.
    fn named(header: &[String]) -> Self {
        let header: Vec<String> = header
            .iter()
            .map(|h| {
                let letters = h.chars().filter(|c| c.is_alphabetic());
                letters.flat_map(char::to_lowercase).collect()
            })
            .collect();
        let at = |names: &[&str]| {
            names
                .iter()
                .find_map(|name| header.iter().position(|h| h == name))
        };
        let length = at(LENGTH);
        let millis = |at: usize| {
            let name = &header[at];
            name.ends_with("ms")
                || ["毫秒", "ミリ秒", "مللي"]
                    .iter()
                    .any(|ms| name.contains(ms))
        };
        Self {
            title: at(TITLE),
            artist: at(ARTIST),
            album: at(ALBUM),
            list: at(LIST),
            isrc: at(&["isrc"]),
            id: at(&["videoid"]),
            kind: at(&["type", "typ", "tipo", "тип"]),
            length,
            millis: length.is_some_and(millis),
        }
    }

    fn known(&self) -> impl Iterator<Item = usize> {
        [
            self.title,
            self.artist,
            self.album,
            self.list,
            self.isrc,
            self.id,
            self.kind,
            self.length,
        ]
        .into_iter()
        .flatten()
    }

    /// The first few columns of words whose headings say nothing here.
    fn unnamed(&self, text: &str, separator: char) -> Vec<usize> {
        let mut all = word_columns(&sample(text, separator));
        all.retain(|at| self.known().all(|known| known != *at));
        all.truncate(ASKS);
        all
    }
}

/// The table's separator and columns, if its first row names them.
fn header(text: &str) -> Option<(char, Columns)> {
    let mut best: Option<(char, Columns)> = None;
    for separator in [',', ';', '\t', '|'] {
        let Some(row) = rows(text, separator).next() else {
            continue;
        };
        let mut columns = Columns::named(&row);
        // The Music app writes its many columns' names in the person's language.
        if separator == '\t' && row.len() >= 20 && columns.artist.is_none() {
            columns = Columns {
                title: Some(0),
                artist: Some(1),
                album: Some(3),
                length: (row.len() == 31).then_some(11),
                ..Columns::default()
            };
        }
        if (columns.title.is_some() || columns.id.is_some())
            && best
                .as_ref()
                .is_none_or(|(_, b)| columns.known().count() > b.known().count())
        {
            best = Some((separator, columns));
        }
    }
    best
}

/// The rows that hold anything.
fn rows(text: &str, separator: char) -> impl Iterator<Item = Vec<String>> {
    Rows::new(text, separator).filter(|row| row.iter().any(|c| !c.is_empty()))
}

/// The separator of a table without a header: every row has as many columns, two at least.
fn bare_table(text: &str) -> Option<char> {
    ['\t', ';', ','].into_iter().find(|&separator| {
        let mut widths = rows(text, separator).take(SAMPLE).map(|row| row.len());
        let first = widths.next().unwrap_or(0);
        first >= 2 && widths.all(|w| w == first)
    })
}

fn sample(text: &str, separator: char) -> Vec<Vec<String>> {
    rows(text, separator).take(SAMPLE).collect()
}

fn is_time(cell: &str) -> bool {
    cell.contains(':') && seconds(cell, false).is_some()
}

/// Whether every cell of a column is so. The first row can be a header, so it doesn't count.
fn every(sample: &[Vec<String>], at: usize, is: impl Fn(&str) -> bool) -> bool {
    let body = &sample[usize::from(sample.len() > 1)..];
    let mut cells = body.iter().filter_map(|row| row.get(at));
    cells.all(|cell| is(cell))
}

/// The columns that have words. Numbers, times and addresses are none.
fn word_columns(sample: &[Vec<String>]) -> Vec<usize> {
    let is_word = |cell: &str| {
        let number = cell
            .chars()
            .all(|c| c.is_ascii_digit() || ".,#".contains(c));
        !number && !network(cell) && !is_time(cell)
    };
    let width = sample.first().map_or(0, Vec::len);
    let words = (0..width).filter(|&at| !every(sample, at, |cell| !is_word(cell)));
    words.collect()
}

/// Where a table without a known header has its words and its times.
fn bare_columns(text: &str, separator: char) -> Columns {
    let sample = sample(text, separator);
    let width = sample.first().map_or(0, Vec::len);
    let mut words = word_columns(&sample);
    if words.len() < 2 {
        words = (0..width).collect();
    }
    Columns {
        title: words.first().copied(),
        artist: words.get(1).copied(),
        album: words.get(2).copied(),
        length: (0..width).find(|&at| every(&sample, at, is_time)),
        ..Columns::default()
    }
}

/// The id and the time it was added, as Google Takeout lists a playlist's songs. The header is
/// in the person's language, and older files have rows about the playlist above it.
fn takeout_id(row: &[String]) -> Option<&str> {
    let [id, added, ..] = row else { return None };
    let year = added.as_bytes().first_chunk::<5>()?;
    (id.len() == 11 && id_chars(id) && year[..4].iter().all(u8::is_ascii_digit) && year[4] == b'-')
        .then_some(id)
}

fn is_takeout(text: &str) -> bool {
    rows(text, ',')
        .take(SAMPLE)
        .any(|row| takeout_id(&row).is_some())
}

fn is_json_list(text: &str) -> bool {
    text.starts_with('[') && serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok()
}

fn sound(name: &str) -> Option<&str> {
    let (stem, end) = name.rsplit_once('.')?;
    let known = SOUNDS.iter().any(|sound| end.eq_ignore_ascii_case(sound));
    known.then_some(stem)
}

fn scheme(word: &str) -> Option<(&str, &str)> {
    let (name, rest) = word.split_once(':')?;
    let mut bytes = name.bytes();
    (bytes.next()?.is_ascii_alphabetic()
        && bytes.all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b)))
    .then_some((name, rest))
}

/// Look for addresses before taking a filename or splitting an artist and title.
fn network(text: &str) -> bool {
    let text = text.trim();
    // Test each slash, including overlapping pairs in e.g. "Song///radio.example".
    // The host ends before the path. AC//DC and Face//Off are names.
    if text.match_indices('/').any(|(at, _)| {
        let Some(rest) = text[at + 1..].strip_prefix('/') else {
            return false;
        };
        let host = rest
            .split(|c: char| c.is_whitespace() || "/\\?#".contains(c))
            .next()
            .unwrap_or_default();
        let host = host.rsplit('@').next().unwrap_or_default();
        let host = host.strip_suffix('.').unwrap_or(host);
        // "Mr." and "...And" are words.
        host.trim_matches('.').contains('.')
            || host.eq_ignore_ascii_case("localhost")
            || host.starts_with('[') && host.contains(']')
            || host.split_once(':').is_some_and(|(name, port)| {
                !name.is_empty() && port.starts_with(|c: char| c.is_ascii_digit())
            })
    }) {
        return true;
    }
    // A field may join the address to a title with punctuation and no space.
    if ["://", r":\\"].iter().any(|mark| {
        text.split(mark)
            .skip(1)
            .any(|rest| rest.starts_with(|c: char| !c.is_whitespace()))
    }) {
        return true;
    }
    text.split_whitespace().any(|word| {
        let word = word.trim_start_matches(['"', '\'', '(', '[', '<']);
        word.strip_prefix("//")
            .or_else(|| word.strip_prefix(r"\\"))
            .is_some_and(|host| {
                !host.is_empty() && (word == text || host.contains(['.', '/', '\\', ':']))
            })
            || scheme(word).is_some_and(|(name, _)| {
                ["http", "https", "ftp", "rtsp", "spotify"]
                    .iter()
                    .any(|s| name.eq_ignore_ascii_case(s))
            })
    })
}

/// An untitled M3U entry can be a relative stream reference. Only plain disk
/// paths supply names. A Windows drive letter isn't a URI scheme, and no address has a
/// space before its signs, as "Simon & Garfunkel" and "Song #3" do.
fn disk_path(path: &str) -> bool {
    let sign = |(at, _)| !path[..at].ends_with(' ');
    !path.contains(['?', '='])
        && !path.match_indices(['#', '&']).any(sign)
        && !path.starts_with("//")
        && !network(path)
        && scheme(path).is_none_or(|(name, rest)| name.len() == 1 && rest.starts_with(['/', '\\']))
}

/// The place of a file, which nobody else has to know. "AC/DC" is none.
fn is_path(text: &str) -> bool {
    let named = |start: &str| {
        let rest = text.strip_prefix(start);
        rest.is_some_and(|rest| rest.starts_with(char::is_alphanumeric))
    };
    let drive =
        matches!(text.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic());
    let from_top = named("/") && text[1..].contains('/');
    drive
        || from_top
        || text.starts_with("file:")
        || named("\\\\")
        || named("~/")
        || text.contains(['/', '\\']) && sound(text).is_some()
}

/// What the name of a file says of its song: without its folder, its end and its number.
fn file_name(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = sound(name).unwrap_or(name).replace("%20", " ");
    let name = name.trim();
    let words = name.trim_start_matches(|c: char| c.is_ascii_digit());
    let after = [" - ", ". ", "."]
        .iter()
        .find_map(|sign| words.strip_prefix(sign));
    match after {
        Some(rest) if words.len() < name.len() && !rest.is_empty() => rest.trim_start().to_owned(),
        _ => name.to_owned(),
    }
}

/// No folder of this PC is shown or searched for.
fn pathless(text: &str) -> String {
    if network(text) {
        String::new()
    } else if is_path(text) {
        file_name(text)
    } else {
        text.to_owned()
    }
}

fn is_m3u(text: &str, file_name: &str) -> bool {
    let end = file_name.rsplit('.').next().unwrap_or_default();
    ["#EXTM3U", "#EXTINF:", "#PLAYLIST:"]
        .iter()
        .any(|start| text.starts_with(start))
        || ["m3u", "m3u8"]
            .iter()
            .any(|m3u| end.eq_ignore_ascii_case(m3u))
        || lines(text).take(SAMPLE).all(is_path)
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\r', '\n'])
        .map(str::trim)
        .filter(|l| !l.is_empty())
}

/// "Artist - Title", cut at the first dash with a space on both sides, without the number of
/// a numbered list ("12. ").
fn two_sides(line: &str) -> Option<(&str, &str)> {
    let digits = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let line = match digits.strip_prefix(['.', ')']) {
        Some(rest) if digits.len() < line.len() && rest.starts_with(' ') => rest,
        _ => line,
    };
    let (at, dash) = [" - ", " – ", " — "]
        .into_iter()
        .filter_map(|dash| Some((line.find(dash)?, dash)))
        .min()?;
    Some((line[..at].trim(), line[at + dash.len()..].trim()))
}

fn mostly_two_sides(text: &str) -> bool {
    let (mut all, mut with) = (0, 0);
    for line in lines(text) {
        all += 1;
        with += usize::from(two_sides(line).is_some());
    }
    with * 2 > all
}

/// `3:53`, `1:02:07`, `157s`, seconds, or milliseconds: when the column says so, or by the
/// size of the number. Nothing for no time at all and for more than a day.
fn seconds(text: &str, millis: bool) -> Option<u32> {
    let text = text.trim_end_matches(['s', 'S']).trim_end();
    // Some write whole numbers as "269186.0".
    let text = text.split_once('.').map_or(text, |(whole, _)| whole);
    let mut total: u64 = 0;
    let mut parts = 0;
    for part in text.split(':') {
        total = total * 60 + u64::from(part.parse::<u32>().ok()?);
        parts += 1;
        if parts > 3 {
            return None;
        }
    }
    if parts == 1 && (millis || total > 10_000) {
        total = (total + 500) / 1000;
    }
    u32::try_from(total)
        .ok()
        .filter(|s| (1..=86_400).contains(s))
}

/// Two letters of a country, three of the owner, seven digits.
fn isrc(text: &str) -> Option<String> {
    let code: String = text
        .chars()
        .filter(|c| !matches!(c, '-' | ' '))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let bytes = code.as_bytes();
    (bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..5].iter().all(u8::is_ascii_alphanumeric)
        && bytes[5..].iter().all(u8::is_ascii_digit))
    .then_some(code)
}

/// The lists as they fill.
struct Found {
    /// For a list the file doesn't name.
    file: String,
    lists: Vec<List>,
    left_out: LeftOut,
    sides_guessed: bool,
    /// What the columns that can be the artist's have, for each song of each list.
    asked: Vec<Vec<Vec<String>>>,
    /// Songs and what was left out.
    rows: usize,
}

impl Found {
    fn new(file_name: &str) -> Self {
        let stem = Path::new(file_name).file_stem().unwrap_or_default();
        Self {
            file: clean(
                &stem
                    .to_string_lossy()
                    .chars()
                    .take(MAX_LETTERS)
                    .collect::<String>(),
            ),
            lists: Vec::new(),
            left_out: LeftOut::default(),
            sides_guessed: false,
            asked: Vec::new(),
            rows: 0,
        }
    }

    /// A new list. Without a name, or with an endless one, it's named as the file is.
    fn open(&mut self, name: &str) -> usize {
        let mut name = pathless(&clean(name));
        if name.is_empty() || too_long(&name) {
            name.clone_from(&self.file);
        }
        self.lists.push(List {
            name,
            songs: Vec::new(),
        });
        self.lists.len() - 1
    }

    /// The same by column, for all songs in their order.
    fn artists(&mut self) -> Vec<Vec<String>> {
        let mut columns: Vec<Vec<String>> = Vec::new();
        for cells in std::mem::take(&mut self.asked).into_iter().flatten() {
            columns.resize_with(cells.len(), Vec::new);
            for (column, cell) in columns.iter_mut().zip(cells) {
                column.push(cell);
            }
        }
        columns
    }

    fn count_row(&mut self) -> Result<(), Unreadable> {
        self.rows += 1;
        if self.rows > MAX_SONGS {
            return Err(Unreadable::TooManySongs);
        }
        Ok(())
    }

    /// A row that is no song. A person is told what it says.
    fn leave_out(&mut self, line: &str) {
        self.left_out.count += 1;
        if self.left_out.lines.len() < LINES {
            let line = pathless(line).chars().take(LINE).collect::<String>();
            let line = clean(&line);
            self.left_out.lines.push(line);
        }
    }

    fn add(&mut self, list: usize, song: Song) -> Result<(), Unreadable> {
        self.count_row()?;
        if song.id.is_none() && network(&song.title) {
            self.leave_out(&song.title);
            return Ok(());
        }
        let named = |text: &str| pathless(&clean(text));
        let song = Song {
            title: named(&song.title),
            artist: named(&song.artist),
            album: named(&song.album),
            ..song
        };
        let said = [&song.title, &song.artist, &song.album];
        if song.title.is_empty() && song.id.is_none() || said.iter().any(|s| too_long(s)) {
            let said: Vec<&str> = said.into_iter().map(String::as_str).collect();
            self.leave_out(&joined(&said));
        } else {
            self.lists[list].songs.push(song);
        }
        Ok(())
    }

    fn table(
        &mut self,
        text: &str,
        separator: char,
        columns: &Columns,
        (header, asks): (bool, &[usize]),
    ) -> Result<(), Unreadable> {
        let mut by_name: HashMap<String, usize> = HashMap::new();
        for mut row in rows(text, separator).skip(usize::from(header)) {
            // Without headings a delimiter may belong to the address itself, so what
            // comes after one can't be trusted as a title or an artist either.
            if !header && let Some(at) = row.iter().position(|cell| network(cell)) {
                let after = |column: Option<usize>| column.is_some_and(|c| c >= at);
                if columns.title.is_none() || after(columns.title) || after(columns.artist) {
                    self.count_row()?;
                    self.leave_out(&row[at]);
                    continue;
                }
                row.truncate(at);
            }
            let mut take = |column: Option<usize>| {
                column
                    .and_then(|c| row.get_mut(c))
                    .map(std::mem::take)
                    .unwrap_or_default()
            };
            let kind = take(columns.kind).to_lowercase();
            const NO_SONGS: [&str; 7] = [
                "album", "albums", "artist", "artists", "episode", "podcast", "show",
            ];
            if NO_SONGS.contains(&kind.as_str()) {
                let said = [columns.title, columns.artist].map(take);
                self.leave_out(&joined(&said.each_ref().map(String::as_str)));
                self.count_row()?;
                continue;
            }
            let name = take(columns.list);
            let list = match by_name.get(&name) {
                Some(&list) => list,
                None => {
                    let list = self.open(&name);
                    by_name.insert(name, list);
                    list
                }
            };
            let song = Song {
                title: take(columns.title),
                artist: take(columns.artist),
                album: take(columns.album),
                seconds: seconds(&take(columns.length), columns.millis),
                isrc: isrc(&take(columns.isrc)),
                id: Some(take(columns.id)).filter(|id| id.len() == 11 && id_chars(id)),
            };
            let cells = asks.iter().map(|at| pathless(&clean(&take(Some(*at)))));
            let cells: Vec<String> = cells.collect();
            let before = self.lists[list].songs.len();
            self.add(list, song)?;
            if !asks.is_empty() && self.lists[list].songs.len() > before {
                self.asked.resize_with(self.lists.len(), Vec::new);
                self.asked[list].push(cells);
            }
        }
        Ok(())
    }

    fn takeout(&mut self, text: &str) -> Result<(), Unreadable> {
        if let Some(name) = self.file.strip_suffix("-videos") {
            self.file = name.to_owned();
        }
        let list = self.open("");
        for row in rows(text, ',').skip_while(|row| takeout_id(row).is_none()) {
            let id = takeout_id(&row).map(str::to_owned);
            self.add(
                list,
                Song {
                    id,
                    ..Song::default()
                },
            )?;
        }
        Ok(())
    }

    fn lines(&mut self, text: &str) -> Result<(), Unreadable> {
        self.sides_guessed = true;
        let list = self.open("");
        for line in lines(text) {
            if network(line) {
                self.count_row()?;
                self.leave_out(line);
                continue;
            }
            let line = &pathless(line);
            // A line without two sides has no title to trust.
            let Some((artist, title)) = two_sides(line) else {
                self.leave_out(line);
                self.count_row()?;
                continue;
            };
            self.add(
                list,
                Song {
                    title: title.to_owned(),
                    artist: artist.to_owned(),
                    ..Song::default()
                },
            )?;
        }
        Ok(())
    }

    /// The lines that describe a song. Where there is none, the name of the file is one.
    fn m3u(&mut self, text: &str, manifest: bool) -> Result<(), Unreadable> {
        let name = lines(text).find_map(|l| l.strip_prefix("#PLAYLIST:"));
        let list = self.open(name.unwrap_or_default());
        let mut said: Option<&str> = None;
        for line in lines(text).chain(["#EXTINF:"]) {
            let info = line.strip_prefix("#EXTINF:");
            if info.is_none() && line.starts_with('#') {
                continue;
            }
            let path = if info.is_none() { line } else { "" };
            let before = std::mem::replace(&mut said, info);
            if before.is_none() && path.is_empty() {
                continue;
            }
            let before = before.unwrap_or_default();
            // A quoted attribute such as tvg-logo can itself contain commas.
            let mut quoted = false;
            let separator = |c| {
                if c == '"' {
                    quoted = !quoted;
                }
                c == ',' && !quoted
            };
            let (length, song) = before.split_once(separator).unwrap_or((before, ""));
            let length = length.split(' ').next().unwrap_or_default();
            let song = match song.trim() {
                "" if !manifest && disk_path(path) => file_name(path),
                title if !title.is_empty() && !network(title) => pathless(title),
                _ => {
                    self.count_row()?;
                    // Never retain an address, even as an example of a skipped line.
                    self.leave_out("");
                    continue;
                }
            };
            let (artist, title) = two_sides(&song).unwrap_or(("", &song));
            self.add(
                list,
                Song {
                    title: title.to_owned(),
                    artist: artist.to_owned(),
                    seconds: seconds(length, false),
                    ..Song::default()
                },
            )?;
        }
        Ok(())
    }

    /// Spotify's `Playlist1.json`, `YourLibrary.json` for the liked songs, or a bare list.
    fn json(&mut self, text: &str) -> Result<(), Unreadable> {
        #[derive(Deserialize)]
        struct Data {
            #[serde(default)]
            playlists: Vec<Playlist>,
            #[serde(default)]
            tracks: Vec<Track>,
        }
        #[derive(Deserialize)]
        struct Playlist {
            name: Option<String>,
            #[serde(default)]
            items: Vec<Item>,
        }
        /// An episode or a file of the person's own has no `track`.
        #[derive(Deserialize)]
        struct Item {
            track: Option<Track>,
            episode: Option<Episode>,
            #[serde(rename = "localTrack")]
            own: Option<Own>,
        }
        #[derive(Deserialize)]
        struct Own {
            uri: Option<String>,
        }
        #[derive(Deserialize)]
        struct Episode {
            #[serde(rename = "episodeName")]
            name: Option<String>,
        }
        #[derive(Deserialize)]
        struct Track {
            #[serde(rename = "trackName", alias = "track", alias = "title", alias = "name")]
            title: Option<String>,
            #[serde(rename = "artistName", alias = "artist")]
            artist: Option<String>,
            #[serde(rename = "albumName", alias = "album")]
            album: Option<String>,
        }
        let song = |track: Track| Song {
            title: track.title.unwrap_or_default(),
            artist: track.artist.unwrap_or_default(),
            album: track.album.unwrap_or_default(),
            ..Song::default()
        };

        let data = if text.starts_with('[') {
            serde_json::from_str(text).map(|tracks| Data {
                playlists: Vec::new(),
                tracks,
            })
        } else {
            serde_json::from_str(text)
        };
        let data: Data = data.map_err(|_| Unreadable::NotAList)?;
        for playlist in data.playlists {
            let list = self.open(&playlist.name.unwrap_or_default());
            for item in playlist.items {
                match item.track {
                    Some(track) => self.add(list, song(track))?,
                    None => {
                        let own = item.own.and_then(|own| own_file(&own.uri?));
                        let name = item.episode.and_then(|episode| episode.name).or(own);
                        self.leave_out(&name.unwrap_or_default());
                        self.count_row()?;
                    }
                }
            }
        }
        if !data.tracks.is_empty() {
            let list = self.open("");
            for track in data.tracks {
                self.add(list, song(track))?;
            }
        }
        Ok(())
    }
}

/// A file of the person's own, as Spotify writes it: `spotify:local:artist:album:title:200`.
fn own_file(uri: &str) -> Option<String> {
    let mut parts = uri.strip_prefix("spotify:local:")?.split(':').map(|part| {
        let mut bytes = Vec::new();
        let mut rest = part.as_bytes();
        while let [first, after @ ..] = rest {
            let code = after.first_chunk::<2>().filter(|_| *first == b'%');
            let code = code.and_then(|code| std::str::from_utf8(code).ok());
            let code = code.and_then(|code| u8::from_str_radix(code, 16).ok());
            rest = if code.is_some() { &after[2..] } else { after };
            bytes.push(code.unwrap_or(if *first == b'+' { b' ' } else { *first }));
        }
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let (artist, _, title) = (parts.next()?, parts.next()?, parts.next()?);
    Some(joined(&[&title, &artist]))
}

/// On one line, without control characters.
fn clean(text: &str) -> String {
    text.replace(char::is_control, " ").trim().to_owned()
}

fn joined(parts: &[&str]) -> String {
    let there: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    there.join(" · ")
}

fn too_long(text: &str) -> bool {
    text.len() > MAX_LETTERS && text.chars().count() > MAX_LETTERS
}
