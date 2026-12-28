//! What Find looked for, marked where a row says it.

use std::ops::Range;

use featherplay_core::model::Track;
use featherplay_core::text::{found, holds, plain};

use super::data::{self, Rows};
use crate::State;

type Words = [Vec<char>];

/// A line of a row, and where in it stands what was looked for.
#[derive(Default)]
pub(super) struct Line {
    pub text: String,
    pub found: Vec<Range<usize>>,
}

impl Line {
    pub fn of(text: &str, words: &Words) -> Self {
        Self::default().then("", text, words)
    }

    /// The line with this after it, if it says something. A part that Find does
    /// not read has no `words`.
    pub fn then(mut self, between: &str, text: &str, words: &Words) -> Self {
        if text.is_empty() {
            return self;
        }
        if !self.text.is_empty() {
            self.text.push_str(between);
        }
        let from = self.text.len();
        self.text.push_str(text);
        let places = places(text, words).into_iter();
        self.found
            .extend(places.map(|at| from + at.start..from + at.end));
        self
    }
}

/// What a song's row says.
pub(super) struct Told {
    pub title: Line,
    /// The artists, and the album where nothing else says why the song is here.
    pub by: Line,
    /// Whether that line has something that was looked for.
    pub kept: bool,
}

/// What Find looks for in the list, as the list itself takes it.
#[derive(Default)]
pub(super) struct Sought {
    pub words: Vec<Vec<char>>,
    /// A playlist's also reads the albums, and titles as they were written.
    whole: bool,
    pub show: bool,
}

impl Sought {
    pub fn of(s: &State) -> Self {
        let b = &s.browse;
        let query = b.order.find.text.trim();
        let rows = b.content.groups.first();
        rows.map_or_else(Self::default, |group| Self {
            words: group.rows.words(query),
            whole: !query.is_empty()
                && matches!(group.rows, Rows::Playlist(_))
                && !group.rows.show(),
            show: group.rows.show(),
        })
    }

    pub fn in_albums(&self) -> &Words {
        if self.whole { &self.words } else { &[] }
    }

    /// Whether `text` has a word that none of the texts beside it has.
    pub fn only_in(&self, text: &str, beside: &[&str]) -> bool {
        let missing = |word: &&Vec<char>| !beside.iter().any(|text| holds(text, word));
        self.words.iter().filter(missing).any(|w| holds(text, w))
    }

    /// `column` is whether the row has the album at another place.
    pub fn song(&self, track: &Track, column: bool) -> Told {
        if self.show {
            let date = track
                .episode
                .as_ref()
                .and_then(|e| e.date.as_deref())
                .unwrap_or_default();
            let by = Line::of(date, &self.words);
            return Told {
                title: Line::of(&plain(&track.display_title()), &self.words),
                kept: !by.found.is_empty(),
                by,
            };
        }
        let by = data::artists(&track.artists);
        let by = plain(&by);
        let album = track.album.as_ref().map_or("", |a| &a.title);
        let mut title = track.display_title();
        // The tags of a video, which its title goes without.
        if self.whole && self.only_in(&track.title, &[&title, &by, album]) {
            title = track.title.as_str().into();
        }
        let mut line = Line::of(&by, &self.words);
        if self.whole && !column && self.only_in(album, &[&title, &by]) {
            line = line.then(" · ", &plain(album), &self.words);
        }
        Told {
            title: Line::of(&plain(&title), &self.words),
            kept: !line.found.is_empty(),
            by: line,
        }
    }
}

/// Where the words stand in a text, from its start on: together if they do.
fn places(text: &str, words: &Words) -> Vec<Range<usize>> {
    if let Some(all) = found(text, &words.join(&' ')) {
        return vec![all];
    }
    let mut places: Vec<_> = words.iter().filter_map(|w| found(text, w)).collect();
    places.sort_by_key(|at| at.start);
    places.dedup_by(|next, last| {
        let meets = next.start <= last.end;
        if meets {
            last.end = last.end.max(next.end);
        }
        meets
    });
    places
}
