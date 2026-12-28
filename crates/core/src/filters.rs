//! Listening filters: the artists the user blocked and "Skip explicit songs". Moving on
//! (a song ends, Next, a radio's continuation) passes over the songs they pick, as over
//! disliked ones, and lists show those songs dimmed; one the user starts directly still
//! plays. Blocking an artist picks the songs where they're the main (first) artist only,
//! never a featured credit.

use crate::model::{ArtistRef, Track};
use crate::text::folded;

/// What the filters skip. Cheap to compare; the blocked list is short (a few dozen).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListenFilters {
    /// Blocked artists, oldest first.
    pub artists: Vec<ArtistRef>,
    /// "Skip explicit songs".
    pub skip_explicit: bool,
}

/// Why the filters skip a song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filtered {
    /// Its main artist is blocked.
    Artist,
    /// It's explicit, and "Skip explicit songs" is on.
    Explicit,
}

impl ListenFilters {
    /// Why moving on passes over `t`, if it does. A music video counts as explicit when its
    /// song version is, as either may play.
    pub fn why(&self, t: &Track) -> Option<Filtered> {
        if t.artists.first().is_some_and(|a| self.blocks(a)) {
            return Some(Filtered::Artist);
        }
        let explicit = t.explicit || t.counterpart.as_deref().is_some_and(|c| c.explicit);
        (self.skip_explicit && explicit).then_some(Filtered::Explicit)
    }

    /// Whether `artist` is blocked.
    pub fn blocks(&self, artist: &ArtistRef) -> bool {
        self.blocks_parts(artist.id.as_ref().map(|i| i.0.as_str()), &artist.name)
    }

    /// Whether an artist given by borrowed channel id and name is blocked, without allocating.
    pub fn blocks_parts(&self, id: Option<&str>, name: &str) -> bool {
        self.artists.iter().any(|b| same_artist_parts(b, id, name))
    }

    /// Blocks `artist`; false if it already was.
    pub fn block(&mut self, artist: ArtistRef) -> bool {
        if self.blocks(&artist)
            || (name_chars(&artist.name).next().is_none() && artist.id.is_none())
        {
            return false;
        }
        self.artists.push(artist);
        true
    }

    /// Unblocks `artist` (every entry that names it); false if it wasn't blocked.
    pub fn unblock(&mut self, artist: &ArtistRef) -> bool {
        let before = self.artists.len();
        self.artists.retain(|b| !same_artist(b, artist));
        self.artists.len() != before
    }

    /// Nothing is filtered.
    pub fn is_empty(&self) -> bool {
        self.artists.is_empty() && !self.skip_explicit
    }
}

/// Whether two references name one artist: by channel id when both have one, else by name
/// as a filter compares it (case and styled letters folded, spaces collapsed).
pub fn same_artist(a: &ArtistRef, b: &ArtistRef) -> bool {
    same_artist_parts(a, b.id.as_ref().map(|i| i.0.as_str()), &b.name)
}

/// As [`same_artist`], against a borrowed channel id and name, without allocating.
pub fn same_artist_parts(a: &ArtistRef, id: Option<&str>, name: &str) -> bool {
    match (&a.id, id) {
        (Some(x), Some(y)) => x.0 == y,
        _ => same_name(&a.name, name),
    }
}

/// Whether two artist names match after folding (case and styled letters folded, spaces
/// collapsed) and are non-empty, without allocating.
fn same_name(a: &str, b: &str) -> bool {
    let mut a = name_chars(a);
    let mut b = name_chars(b);
    let Some(first) = a.next() else {
        return false;
    };
    b.next() == Some(first) && a.eq(b)
}

/// `name` folded for comparing: lowercase, plain letters, single spaces, trimmed.
fn name_chars(name: &str) -> impl Iterator<Item = char> + '_ {
    name.split_whitespace()
        .enumerate()
        .flat_map(|(i, word)| (i > 0).then_some(' ').into_iter().chain(folded(word)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ArtistId, LikeStatus, TrackId, VideoType};

    fn artist(id: Option<&str>, name: &str) -> ArtistRef {
        ArtistRef {
            id: id.map(|i| ArtistId(i.into())),
            name: name.into(),
        }
    }

    fn track(artists: Vec<ArtistRef>, explicit: bool) -> Track {
        Track {
            id: TrackId("t".into()),
            title: "Song".into(),
            artists,
            album: None,
            duration: None,
            video_type: VideoType::Song,
            thumbnail: None,
            like: LikeStatus::Indifferent,
            like_known: false,
            episode: None,
            counterpart: None,
            library: None,
            explicit,
        }
    }

    #[test]
    fn the_main_artist_blocks_and_a_featured_one_does_not() {
        let mut f = ListenFilters::default();
        assert!(f.block(artist(Some("UC1"), "Lanterns")));
        assert!(!f.block(artist(Some("UC1"), "The Lanterns")), "same id");
        let main = track(
            vec![artist(Some("UC1"), "Lanterns"), artist(None, "B")],
            false,
        );
        let featured = track(
            vec![artist(Some("UC2"), "B"), artist(Some("UC1"), "Lanterns")],
            false,
        );
        assert_eq!(f.why(&main), Some(Filtered::Artist));
        assert_eq!(f.why(&featured), None);
    }

    #[test]
    fn names_match_when_a_side_has_no_id_but_ids_win_when_both_do() {
        let mut f = ListenFilters::default();
        f.block(artist(Some("UC1"), "Paper  Lanterns"));
        assert!(f.blocks(&artist(None, "paper lanterns")));
        assert!(
            !f.blocks(&artist(Some("UC9"), "Paper Lanterns")),
            "another channel"
        );
        assert!(f.unblock(&artist(None, "PAPER LANTERNS")));
        assert!(f.is_empty());
        assert!(!f.block(artist(None, "  ")), "nameless and idless");
    }

    #[test]
    fn explicit_songs_skip_only_with_the_switch_on() {
        let mut f = ListenFilters::default();
        let e = track(vec![artist(None, "A")], true);
        assert_eq!(f.why(&e), None);
        f.skip_explicit = true;
        assert_eq!(f.why(&e), Some(Filtered::Explicit));
        let mut video = track(vec![artist(None, "A")], false);
        video.counterpart = Some(Box::new(e));
        assert_eq!(f.why(&video), Some(Filtered::Explicit));
    }
}
