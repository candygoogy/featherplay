//! Where a pick leads or a queue came from. The window knows how to open each place.

use featherplay_core::model::{AlbumId, ArtistId, PlaylistId};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Album(AlbumId),
    /// `"LM"` is Liked songs.
    Playlist(PlaylistId),
    Artist(ArtistId),
    /// The listening history.
    History,
    /// Library songs saved separately from the Liked songs playlist.
    SavedSongs,
}
