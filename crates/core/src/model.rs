//! Track and session types shared by every crate.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The longest a song's length may be. A longer one is no length but a damaged answer, and
/// the sums and speeds worked out from a length this long fit a `Duration` with room to spare.
pub const MAX_LENGTH: Duration = Duration::from_secs(7 * 24 * 3600);

/// A finite song for which only the HLS master playlist is available.
pub const HLS_MIME: &str = "application/vnd.apple.mpegurl";

/// `length` if a song can be that long. Every length that comes in from outside goes through
/// here once (a row's text, a stream's answer, a saved file), so nothing past it checks again.
pub fn known_length(length: Duration) -> Option<Duration> {
    (length <= MAX_LENGTH).then_some(length)
}

/// Read the entire optional value before deciding whether to keep it. A
/// type error halfway through a show must not leave the reader inside it.
pub(crate) fn saved_part<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Part<T> {
        Good(T),
        Bad(serde::de::IgnoredAny),
    }
    Ok(match Part::deserialize(d)? {
        Part::Good(value) => Some(value),
        Part::Bad(_) => None,
    })
}

fn saved_length<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Duration>, D::Error> {
    Ok(Option::<Duration>::deserialize(d)?.and_then(known_length))
}

/// The most bytes read of one answer of the music service. The largest page recorded for the
/// tests (an artist's) has 454 KB, a player's script under 3 MB.
pub const MAX_ANSWER: usize = 8 * 1024 * 1024;

/// A YouTube videoId.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TrackId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PlaylistId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AlbumId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArtistId(pub String);

/// The API's `musicVideoType`: ATV, OMV, UGC, PODCAST_EPISODE, anything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoType {
    Song,
    MusicVideo,
    UserVideo,
    /// An active broadcast identified by the service. Recheck before playing.
    Live,
    Episode,
    Other,
    /// A Listen together host's song: what it's called and whose it is are the host's words,
    /// and its kind only the catalogue knows. It plays its own id, so no song version takes
    /// its place. Nothing says it played by the host's words (`take_words`, the controller's
    /// `RoomSongs`).
    Room,
}

// 0.14.0 rejects a whole list for an unknown video type. Keep a station
// readable as a video there, with an extra field for players that know it.
mod saved_video_type {
    use super::{Deserialize, Serialize, VideoType};

    #[derive(Serialize, Deserialize)]
    struct Saved {
        video_type: VideoType,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        live: bool,
    }

    pub fn serialize<S: serde::Serializer>(kind: &VideoType, s: S) -> Result<S::Ok, S::Error> {
        let live = *kind == VideoType::Live;
        Saved {
            video_type: if live { VideoType::UserVideo } else { *kind },
            live,
        }
        .serialize(s)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<VideoType, D::Error> {
        let saved = Saved::deserialize(d)?;
        Ok(if saved.live && saved.video_type == VideoType::UserVideo {
            VideoType::Live
        } else {
            saved.video_type
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LikeStatus {
    Like,
    Dislike,
    Indifferent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistRef {
    pub id: Option<ArtistId>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumRef {
    pub id: AlbumId,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShowRef {
    pub id: PlaylistId,
    pub title: String,
    #[serde(
        default,
        deserialize_with = "saved_part",
        skip_serializing_if = "Option::is_none"
    )]
    pub thumbnail: Option<String>,
}

/// Small enough to travel with a queue entry. Notes stay on the open page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeRef {
    #[serde(default, deserialize_with = "saved_part")]
    pub show: Option<Arc<ShowRef>>,
    #[serde(default, deserialize_with = "saved_part")]
    pub date: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    #[serde(
        default,
        deserialize_with = "saved_part",
        skip_serializing_if = "Option::is_none"
    )]
    pub episode: Option<Arc<EpisodeRef>>,
    pub id: TrackId,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub album: Option<AlbumRef>,
    /// Seven days at most (`known_length`).
    #[serde(default, deserialize_with = "saved_length")]
    pub duration: Option<Duration>,
    #[serde(flatten, with = "saved_video_type")]
    pub video_type: VideoType,
    pub thumbnail: Option<String>,
    pub like: LikeStatus,
    /// The row included a rating. Older copies and sparse rows can say
    /// Indifferent simply because the service didn't supply the button.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub like_known: bool,
    /// The same recording's other version, if known: a `MusicVideo`'s song (ATV), or for
    /// the song that plays in a music video's place (`into_song_version`), that video.
    /// Missing from what earlier versions saved.
    #[serde(default)]
    pub counterpart: Option<Box<Track>>,
    /// The song's place in the account's library, as its row's menu offers it ("Save to
    /// library"). `None` where the row has no such item: signed out, most videos, and what
    /// earlier versions saved. Shared: the tokens are long (two of 120-160 characters, some
    /// 400 bytes a song held), and a copy of the track (a list's play into the queue, the
    /// queue's state for the window, the session) holds the same ones, not another copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<Arc<LibraryToggle>>,
    /// YouTube Music marks the song explicit (its row's `MUSIC_EXPLICIT_BADGE`). False where
    /// the answer carries no badges (Home cards, some top songs) and in what earlier
    /// versions saved.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub explicit: bool,
}

/// Whether a song is in the account's library, and the two feedback tokens its row carries:
/// the one that saves it (`add`) and the one that removes it (`remove`). Each token names
/// the song and the action, so a write sends just the one it needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryToggle {
    pub saved: bool,
    pub add: String,
    pub remove: String,
}

impl LibraryToggle {
    /// The token a click sends now: the removal's when saved, else the save's.
    pub fn token(&self) -> &str {
        if self.saved { &self.remove } else { &self.add }
    }
}

impl Track {
    pub fn is_live(&self) -> bool {
        self.video_type == VideoType::Live
    }

    pub fn allows_lyrics(&self) -> bool {
        !matches!(self.video_type, VideoType::Live | VideoType::Episode)
    }

    /// A show's square cover can stand in for a wide episode still in small tiles.
    pub fn square_thumbnail(&self) -> Option<&str> {
        if self.video_type == VideoType::Episode
            && let Some(show) = self.episode.as_ref().and_then(|e| e.show.as_ref())
            && let Some(url) = show.thumbnail.as_deref().filter(|url| !url.is_empty())
        {
            return Some(url);
        }
        self.thumbnail.as_deref()
    }

    pub fn has_account_data(&self) -> bool {
        self.like != LikeStatus::Indifferent
            || self.like_known
            || self.library.is_some()
            || self
                .counterpart
                .as_deref()
                .is_some_and(Track::has_account_data)
    }

    /// Ratings and library actions belong to one account, including on alternate versions.
    pub fn clear_account_data(&mut self) {
        self.like = LikeStatus::Indifferent;
        self.like_known = false;
        self.library = None;
        if let Some(other) = &mut self.counterpart {
            other.clear_account_data();
        }
    }

    /// Whether the album is known by its page, not only by a name or not at all.
    pub fn has_album(&self) -> bool {
        self.album.as_ref().is_some_and(|a| !a.id.0.is_empty())
    }

    /// A music video's song version, when it has one.
    pub fn song_version(&self) -> Option<&Track> {
        self.counterpart
            .as_deref()
            .filter(|s| self.video_type == VideoType::MusicVideo && s.video_type == VideoType::Song)
    }

    /// The video a song version plays for: what the list it started from shows.
    pub fn video_version(&self) -> Option<&TrackId> {
        self.counterpart
            .as_deref()
            .filter(|v| self.video_type == VideoType::Song && v.video_type == VideoType::MusicVideo)
            .map(|v| &v.id)
    }

    /// A music video with a song version becomes that song, with the video as its
    /// counterpart: the bar, the media card, the lyrics and the scrobble then name the
    /// song that plays. Anything else stays as it is.
    pub fn into_song_version(mut self) -> Track {
        if self.song_version().is_some() {
            self.swap_version();
        }
        self
    }

    /// The other way round: a song version becomes the music video it plays for again,
    /// with the song as its counterpart. Anything else stays as it is.
    pub fn into_video_version(mut self) -> Track {
        if self.video_version().is_some() {
            self.swap_version();
        }
        self
    }

    /// Use the counterpart's existing box to hold this version in its place.
    pub(crate) fn swap_version(&mut self) {
        if let Some(mut other) = self.counterpart.take() {
            std::mem::swap(self, &mut *other);
            self.counterpart = Some(other);
        }
    }

    /// The title as it's shown and scrobbled: a video's without its video tags
    /// (`scrobble::display_title`). `title` stays as YouTube Music has it, for lookups.
    pub fn display_title(&self) -> Cow<'_, str> {
        crate::scrobble::display_title(&self.title, self.video_type)
    }

    /// Whether `take_words` would change this one: a room's song (`VideoType::Room`) that
    /// still says other than `song`, the catalogue's for the same id.
    pub fn wants_words(&self, song: &Track) -> bool {
        self.video_type == VideoType::Room
            && self.id == song.id
            && (self.title != song.display_title()
                || self.artists != song.artists
                || self.album != song.album
                || (song.thumbnail.is_some() && self.thumbnail != song.thumbnail))
    }

    /// The catalogue's words for the host's. It stays a room's song, as long as its stream.
    pub fn take_words(&mut self, song: &Track) {
        self.title = song.display_title().into_owned();
        self.artists.clone_from(&song.artists);
        self.album.clone_from(&song.album);
        if song.thumbnail.is_some() {
            self.thumbnail.clone_from(&song.thumbnail);
        }
    }

    /// The ids this entry stands for: its own, and its counterpart's.
    pub fn ids(&self) -> impl Iterator<Item = &TrackId> {
        std::iter::once(&self.id).chain(self.counterpart.as_deref().map(|c| &c.id))
    }
}

/// Clear a queue or session in one edit. Keep a shared snapshot when nothing changed.
pub fn clear_account_data(tracks: &mut Arc<Vec<Track>>) -> bool {
    if !tracks.iter().any(Track::has_account_data) {
        return false;
    }
    for track in Arc::make_mut(tracks) {
        track.clear_account_data();
    }
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    /// A broadcast has no song end. Leave the saved mode alone for the
    /// next song, but don't offer to repeat the station.
    pub fn for_playback(self, live: bool) -> Self {
        if live && self == Self::One {
            Self::Off
        } else {
            self
        }
    }

    pub fn next_for(self, live: bool) -> Self {
        match self.for_playback(live) {
            Self::Off => Self::All,
            Self::All if !live => Self::One,
            Self::All | Self::One => Self::Off,
        }
    }
}

/// What a list (a queue that isn't a radio) does when it runs out with Repeat off.
/// Repeat All always restarts it, and a radio too, which else continues by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListEnd {
    /// The last track stays current, and Next does nothing.
    #[default]
    Stop,
    /// Near the end, a radio of the last track is fetched once and plays on after it.
    Autoplay,
    /// Next on the last track, and its end, go back to the first track.
    Restart,
}

/// Persisted by the store crate, restored by `Player`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuning: Option<Arc<crate::radio::Tuning>>,
    /// An immutable snapshot shared with the player and Up next. The file still holds an array.
    pub queue: Arc<Vec<Track>>,
    /// Queue positions added by autoplay, so the divider survives a restart. Left out of
    /// the file when there are none, which reads as none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub continued: Vec<usize>,
    /// Queue positions the user put there, and of these the ones Play next keeps ahead of
    /// the rest. An older file has neither, which reads as none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub picked: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub promised: Vec<usize>,
    /// With shuffle on, every queue position in the order the songs were queued, for when it's
    /// turned off. An older file has none: then they stay as they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<usize>,
    pub index: usize,
    pub position_ms: u64,
    pub radio: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

/// What of a `Session` changes in plain playback, the queue aside: saved on its own every
/// few seconds, so a long queue isn't written again each time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionPosition {
    pub index: usize,
    pub position_ms: u64,
    pub radio: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

impl Session {
    pub fn position(&self) -> SessionPosition {
        SessionPosition {
            index: self.index,
            position_ms: self.position_ms,
            radio: self.radio,
            shuffle: self.shuffle,
            repeat: self.repeat,
        }
    }

    pub fn set_position(&mut self, p: SessionPosition) {
        self.index = p.index;
        self.position_ms = p.position_ms;
        self.radio = p.radio;
        self.shuffle = p.shuffle;
        self.repeat = p.repeat;
    }
}
