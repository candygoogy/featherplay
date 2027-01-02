//! Where pages get their data: the signed-in music API, or the recorded fixtures
//! (`--fixtures`). The controller sets the source in `Catalog` and the window reads it.
//!
//! Every call goes out once; nothing here retries or loops.

use std::ops::ControlFlow;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use featherplay_core::model::{AlbumId, ArtistId, LikeStatus, PlaylistId, Track, TrackId};
use featherplay_core::radio::{RadioChoice, RadioPage};
use featherplay_core::sync::{LockExt, RwLockExt};
use featherplay_store::LibraryCache;
use featherplay_ytm::api::{LibraryRead, SongIds};
use featherplay_ytm::convert::{bare_playlist_id, podcast_playlist};
use featherplay_ytm::{
    AccountIdentity, AccountInfo, Added, Album, AlbumSummary, ApiError, Artist, ArtistSummary,
    BrowseRef, Charts, EntryId, HistoryDay, HomeFeed, HomeShelf, MoodPage, MoodSection, Playlist,
    PlaylistChange, PlaylistDetails, PlaylistMove, PlaylistPart, PlaylistPrivacy, PlaylistRemove,
    PlaylistRest, PlaylistSummary, Releases, SearchFilter, SearchResults, SearchSuggestions,
    SongLyrics, YtMusic,
};
use sha2::{Digest, Sha256};
use tokio::runtime::Handle;

use crate::fixtures::Fixtures;

#[cfg(feature = "fixtures")]
type Offline = Arc<Fixtures>;

// No offline source can be built in the player. Keep one set of match arms for
// all builds and let the compiler discard the fixture readers and their data.
#[cfg(not(feature = "fixtures"))]
#[derive(Clone, Debug)]
pub struct Offline(std::convert::Infallible);

#[cfg(not(feature = "fixtures"))]
impl std::ops::Deref for Offline {
    type Target = Arc<Fixtures>;

    fn deref(&self) -> &Self::Target {
        match self.0 {}
    }
}

/// A snapshot of the data source. Cheap to clone.
#[derive(Clone, Debug)]
pub enum Source {
    /// No session: the catalogue as a visitor (`YtMusic::guest`); what belongs to an
    /// account fails with `ApiError::SignInRequired`.
    SignedOut(YtMusic),
    /// A stored session exists, but connecting with it failed for a network or parse
    /// reason: every call fails with `ApiError::Network`, so pages offer Try again rather
    /// than Sign in. The controller reconnects (`controller/reconnect.rs`).
    Unreachable,
    Live(YtMusic),
    Fixtures(Offline),
}

impl Source {
    pub async fn comments(
        &self,
        video: &str,
        at: Option<&featherplay_ytm::comments::Cursor>,
        parent: Option<&str>,
    ) -> Result<featherplay_ytm::comments::Page, featherplay_ytm::comments::Failure> {
        match self {
            Source::Unreachable => Err(featherplay_ytm::comments::Failure::Offline),
            Source::Fixtures(_) => Ok(crate::fixtures::comments(at, parent)),
            Source::Live(api) | Source::SignedOut(api) => api.comments(video, at, parent).await,
        }
    }

    pub fn signed_in(&self) -> bool {
        !matches!(self, Source::SignedOut(_))
    }

    /// The signed-in account's name and photo. Fixtures give a placeholder account.
    pub async fn account_info(&self) -> Result<AccountInfo, ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.account_info().await,
            Source::Fixtures(f) => f.account_info(),
        }
    }

    /// Every identity the account switcher lists, the active one marked. Fixtures give
    /// placeholder identities.
    pub async fn accounts(&self) -> Result<Vec<AccountIdentity>, ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.accounts().await,
            Source::Fixtures(f) => f.accounts(),
        }
    }

    pub async fn home(&self) -> Result<HomeFeed, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.home().await,
            Source::Fixtures(f) => f.home(),
        }
    }

    /// The Home feed's first page only, before its first continuation arrives.
    pub async fn home_first(&self) -> Result<HomeFeed, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.home_first().await,
            Source::Fixtures(f) => f.home_first(),
        }
    }

    /// The Home feed's next page, from `HomeFeed::more`.
    pub async fn home_more(&self, token: &str) -> Result<HomeFeed, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.home_more(token).await,
            Source::Fixtures(f) => f.home_more(token),
        }
    }

    /// Explore's new releases.
    pub async fn new_releases(&self) -> Result<Vec<HomeShelf>, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.new_releases().await,
            Source::Fixtures(f) => f.new_releases(),
        }
    }

    /// Explore's charts for `country`, or the account's country. Fixtures have one country.
    pub async fn charts(&self, country: Option<&str>) -> Result<Charts, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.charts(country).await,
            Source::Fixtures(f) => f.charts(),
        }
    }

    /// Explore's moods and genres.
    pub async fn moods(&self) -> Result<Vec<MoodSection>, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.moods().await,
            Source::Fixtures(f) => f.moods(),
        }
    }

    /// A mood or genre's playlists. Fixtures have one mood's, for any params.
    pub async fn mood_playlists(&self, params: &str) -> Result<MoodPage, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.mood_playlists(params).await,
            Source::Fixtures(f) => f.mood_playlists(),
        }
    }

    /// The listening history, newest day first.
    pub async fn history(&self) -> Result<Vec<HistoryDay>, ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.history().await,
            Source::Fixtures(f) => f.history(),
        }
    }

    pub async fn library_playlists(&self) -> Result<LibraryRead<Vec<PlaylistSummary>>, ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.library_playlists().await,
            Source::Fixtures(f) => f.library_playlists().map(LibraryRead::complete),
        }
    }

    /// Keep the automatic feeds the account offers first, then its shows in service order.
    pub async fn library_podcasts(&self) -> Result<LibraryRead<Vec<PlaylistSummary>>, ApiError> {
        let mut read = match self {
            Source::SignedOut(_) => return Err(ApiError::SignInRequired),
            Source::Unreachable => return Err(unreachable()),
            Source::Live(api) => api.library_podcasts().await?,
            Source::Fixtures(f) => LibraryRead::complete(f.library_podcasts()?),
        };
        order_podcasts(&mut read.rows);
        Ok(read)
    }

    pub async fn music_podcasts(&self) -> Result<LibraryRead<Vec<PlaylistSummary>>, ApiError> {
        let Source::Live(api) = self else {
            return self.library_podcasts().await;
        };
        let mut read = api.music_podcasts().await?;
        order_podcasts(&mut read.rows);
        Ok(read)
    }

    pub async fn liked_songs(&self) -> Result<LibraryRead<Vec<Track>>, ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.liked_songs().await,
            Source::Fixtures(f) => f.liked_songs().map(LibraryRead::complete),
        }
    }

    /// The first page of the liked videos that aren't among the liked songs, and where they go
    /// on (`YtMusic::liked_videos`). `songs` are all of the liked songs, where they are known.
    pub async fn liked_videos(
        &self,
        songs: Option<SongIds>,
    ) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.liked_videos(songs).await,
            Source::Fixtures(f) => f.liked_videos().map(|list| (list, None)),
        }
    }

    pub async fn library_albums(&self) -> Result<LibraryRead<Vec<AlbumSummary>>, ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.library_albums().await,
            Source::Fixtures(f) => f.library_albums().map(LibraryRead::complete),
        }
    }

    /// The library's artists: the ones the account subscribes to.
    pub async fn library_artists(&self) -> Result<LibraryRead<Vec<ArtistSummary>>, ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.library_subscriptions().await,
            Source::Fixtures(f) => f.library_artists().map(LibraryRead::complete),
        }
    }

    /// The songs saved to the library (its Songs list).
    pub async fn library_songs(&self) -> Result<LibraryRead<Vec<Track>>, ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.library_songs().await,
            Source::Fixtures(f) => f.library_songs().map(LibraryRead::complete),
        }
    }

    /// One fresh header for a confirmed playlist edit.
    pub async fn playlist_head(&self, id: &PlaylistId) -> Result<PlaylistSummary, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Live(api) => api.playlist_head(id).await,
            Source::Fixtures(f) => f.playlist_head(id),
        }
    }

    pub async fn playlist_card(&self, card: &PlaylistSummary) -> Result<Playlist, ApiError> {
        match self {
            Source::Live(api) => api.playlist_card(card).await,
            _ => self.playlist(&card.id).await,
        }
    }

    pub async fn playlist(&self, id: &PlaylistId) -> Result<Playlist, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.playlist(id).await,
            Source::Fixtures(f) => f.playlist(id),
        }
    }

    /// The account that is written to, the same after every sign-in to it, and nothing that
    /// can be read in it. Fails if the service doesn't name it: a file kept by account must
    /// be found again later.
    pub async fn account(&self) -> Result<String, ApiError> {
        account_hash(self.account_id().await, None)
    }

    /// As `account`, but if the service doesn't name it, it's another one after a sign-in.
    pub async fn whose(&self) -> Result<String, ApiError> {
        let session = match self {
            Source::Live(api) => Some(format!("{}/{}", api.session_number(), api.identity().key())),
            _ => None,
        };
        account_hash(self.account_id().await, session)
    }

    async fn account_id(&self) -> Result<String, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Live(api) => api.whose().await,
            Source::Fixtures(_) => Ok("fixtures".to_owned()),
        }
    }

    /// `playlist`'s first page, and where the list goes on, if it does
    /// (`YtMusic::playlist_first`). One request.
    pub async fn playlist_first(
        &self,
        id: &PlaylistId,
    ) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.playlist_first(id).await,
            Source::Fixtures(f) => f.playlist_first(id),
        }
    }

    pub async fn playlist_card_first(
        &self,
        id: &PlaylistId,
        card: Option<&PlaylistSummary>,
    ) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
        match self {
            Source::Live(api) => api.playlist_card_first(id, card).await,
            _ => self.playlist_first(id).await,
        }
    }

    /// The rest of a playlist after `playlist_first`, each page handed to `each` as it's
    /// read (`YtMusic::playlist_rest`). Returns how many pages were read, the first included.
    pub async fn playlist_rest(
        &self,
        rest: PlaylistRest,
        each: impl FnMut(PlaylistPart) -> ControlFlow<()> + Send,
    ) -> Result<usize, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.playlist_rest(rest, each).await,
            Source::Fixtures(f) => f.playlist_rest(rest, each),
        }
    }

    pub async fn show_sorted(
        &self,
        id: &PlaylistId,
        params: &str,
        oldest: bool,
    ) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.show_sorted(id, params, oldest).await,
            Source::Fixtures(f) => f.show_sorted(id, oldest),
        }
    }
    pub async fn show_more(
        &self,
        rest: PlaylistRest,
    ) -> Result<(featherplay_ytm::convert::PageRows, Option<PlaylistRest>), ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.show_more(rest).await,
            Source::Fixtures(f) => f.show_more(rest),
        }
    }
    pub async fn episode(
        &self,
        id: &TrackId,
    ) -> Result<(Track, featherplay_ytm::convert::Notes), ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.episode(id).await,
            Source::Fixtures(f) => f.episode(id),
        }
    }

    pub async fn album(&self, id: &AlbumId) -> Result<Album, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.album(id).await,
            Source::Fixtures(f) => f.album(id),
        }
    }

    pub async fn artist(&self, id: &ArtistId) -> Result<Artist, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.artist(id).await,
            Source::Fixtures(f) => f.artist(),
        }
    }

    /// An artist's discography (`Artist::albums_all`, `singles_all`) or one of its chips or
    /// sort orders, whole (`YtMusic::artist_releases`). An artist's songs and videos
    /// (`songs_all`, `videos_all`) are playlists: `playlist`, or `playlist_first`. Fixtures
    /// have one discography, for any page.
    pub async fn artist_releases(&self, at: &BrowseRef) -> Result<Releases, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.artist_releases(at).await,
            Source::Fixtures(f) => f.artist_releases(),
        }
    }

    pub async fn search(&self, q: &str, filter: SearchFilter) -> Result<SearchResults, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.search(q, filter).await,
            Source::Fixtures(f) => f.search(filter),
        }
    }

    /// Signed-out video search across YouTube (`www.youtube.com`).
    pub async fn search_youtube_videos(&self, q: &str) -> Result<Vec<Track>, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.search_youtube_videos(q).await,
            Source::Fixtures(f) => f.search_youtube_videos(),
        }
    }

    /// What the top bar suggests while `q` is typed. Fixtures have the one recording (for
    /// "daft pu"), whatever is typed; the demo set has none.
    pub async fn search_suggestions(&self, q: &str) -> Result<SearchSuggestions, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.search_suggestions(q).await,
            Source::Fixtures(f) => f.search_suggestions(q),
        }
    }

    pub async fn radio_page(&self, seed: &TrackId) -> Result<RadioPage, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.radio_page(seed).await,
            Source::Fixtures(f) => f.radio_page(),
        }
    }

    pub async fn tune_radio(
        &self,
        choice: &RadioChoice,
        token: Option<String>,
    ) -> Result<RadioPage, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.tune_radio(choice, token).await,
            Source::Fixtures(f) => f.radio_page(),
        }
    }

    pub async fn radio(&self, seed: &TrackId) -> Result<Vec<Track>, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.radio(seed).await,
            Source::Fixtures(f) => f.radio(),
        }
    }

    /// One track by its id (a pasted link), or `None` when it doesn't play. Fixtures know
    /// the tracks of their radio recordings.
    pub async fn track(&self, id: &TrackId) -> Result<Option<Track>, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.track(id).await,
            Source::Fixtures(f) => f.track(id),
        }
    }

    /// As `track`, distinguishing an ended broadcast from an unknown link.
    pub async fn linked_track(
        &self,
        id: &TrackId,
    ) -> Result<featherplay_ytm::LinkedTrack, ApiError> {
        use featherplay_ytm::LinkedTrack;
        match self {
            Source::Live(api) | Source::SignedOut(api) => api.linked_track(id).await,
            _ => Ok(self
                .track(id)
                .await?
                .map_or(LinkedTrack::Missing, |t| LinkedTrack::Track(Box::new(t)))),
        }
    }

    /// The track's own lyrics from its Lyrics tab: timed when YouTube Music has them, else
    /// plain. Fixtures have none.
    pub async fn lyrics(&self, id: &TrackId) -> Result<Option<SongLyrics>, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.lyrics(id).await,
            Source::Fixtures(_) => Ok(None),
        }
    }

    /// A live write. Fixtures accept it and change nothing.
    pub async fn rate(&self, id: &TrackId, status: LikeStatus) -> Result<(), ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.rate(id, status).await,
            Source::Fixtures(_) => Ok(()),
        }
    }

    /// The first batch of a playlist's radio. Fixtures give the radio recording.
    pub async fn playlist_radio(&self, id: &PlaylistId) -> Result<Vec<Track>, ApiError> {
        Ok(self.playlist_radio_page(id).await?.tracks)
    }

    pub async fn playlist_radio_page(&self, id: &PlaylistId) -> Result<RadioPage, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) | Source::SignedOut(api) => api.playlist_radio_page(id).await,
            Source::Fixtures(_) if podcast_playlist(&id.0) => Ok(RadioPage::default()),
            Source::Fixtures(f) => f.radio_page(),
        }
    }

    /// A new playlist called `title`, with `tracks` in it (none makes an empty one), seen
    /// by whom `privacy` says: a live write, one request, the songs included. The library's
    /// list doesn't have it until it's fetched again, as after a rename (the app's
    /// `playlist_menu::changed`). Fixtures accept it and change nothing; the id they give
    /// opens the recorded playlist.
    pub async fn create_playlist(
        &self,
        title: &str,
        tracks: &[TrackId],
        privacy: PlaylistPrivacy,
    ) -> Result<PlaylistId, ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.create_playlist(title, tracks, privacy).await,
            Source::Fixtures(_) => Ok(PlaylistId(CREATED_FIXTURE.into())),
        }
    }

    /// Songs moved within one of the account's own playlists (`playlist_edit::move_rows`
    /// makes the moves): a live write, all of them in one request. Fixtures accept it and
    /// change nothing.
    pub async fn move_in_playlist(
        &self,
        id: &PlaylistId,
        moves: &[PlaylistMove],
    ) -> Result<(), ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.move_in_playlist(id, moves).await,
            Source::Fixtures(_) => Ok(()),
        }
    }

    /// Songs removed from one of the account's own playlists (`playlist_edit::remove_rows`
    /// prepares them): a live write, all of them in one request. Fixtures accept it and
    /// change nothing.
    pub async fn remove_from_playlist(
        &self,
        id: &PlaylistId,
        items: &[PlaylistRemove],
    ) -> Result<(), ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.remove_from_playlist(id, items).await.map(drop),
            Source::Fixtures(f) => {
                f.take_out(id, items);
                Ok(())
            }
        }
    }

    /// For each of `tracks`, the account's playlists that have it (`YtMusic::playlists_with`):
    /// one read each, a few side by side. The first that fails ends it, as nothing can be said
    /// of all of them then. Fixtures know of those that were added.
    pub async fn playlists_with(
        &self,
        tracks: &[TrackId],
    ) -> Result<Vec<Vec<PlaylistId>>, ApiError> {
        const SIDE_BY_SIDE: usize = 4;
        let api = match self {
            Source::SignedOut(_) => return Err(ApiError::SignInRequired),
            Source::Unreachable => return Err(unreachable()),
            Source::Fixtures(f) => return Ok(tracks.iter().map(|t| f.holding(t)).collect()),
            Source::Live(api) => api,
        };
        let mut found = vec![Vec::new(); tracks.len()];
        let mut left = tracks.iter().cloned().enumerate();
        // Dropped with the first failure, and the reads under way with it.
        let mut reads = tokio::task::JoinSet::new();
        loop {
            while reads.len() < SIDE_BY_SIDE
                && let Some((i, id)) = left.next()
            {
                let api = api.clone();
                reads.spawn(async move { (i, api.playlists_with(&id).await) });
            }
            let Some(read) = reads.join_next().await else {
                return Ok(found);
            };
            let (i, lists) = read.map_err(|_| ApiError::Network("a read was ended".into()))?;
            found[i] = lists?;
        }
    }

    /// Adds `tracks` to one of the account's own playlists: a live write, all of them in one
    /// request. Returns their entries, which `remove_from_playlist` takes out again. Fixtures
    /// only keep count of them (`Fixtures::added`).
    pub async fn add_to_playlist(
        &self,
        id: &PlaylistId,
        tracks: &[TrackId],
    ) -> Result<Added, ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.add_to_playlist(id, tracks).await,
            Source::Fixtures(f) => f.add(id, tracks),
        }
    }

    /// The same with songs that it has already (`YtMusic::append_to_playlist`). Returns how
    /// many entries came. Fixtures accept it and change nothing.
    pub async fn append_to_playlist(
        &self,
        id: &PlaylistId,
        tracks: &[TrackId],
    ) -> Result<usize, ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.append_to_playlist(id, tracks).await,
            Source::Fixtures(_) => Ok(tracks.len()),
        }
    }

    pub async fn playlist_details(&self, id: &PlaylistId) -> Result<PlaylistDetails, ApiError> {
        match self {
            Source::Unreachable => Err(unreachable()),
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Live(api) => api.playlist_details(id).await,
            Source::Fixtures(f) => f.playlist_details(id),
        }
    }

    pub async fn update_playlist(
        &self,
        id: &PlaylistId,
        change: &PlaylistChange,
    ) -> Result<(), ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.update_playlist(id, change).await,
            Source::Fixtures(f) => f.update_playlist(id, change),
        }
    }

    /// A live write that can't be undone. Fixtures accept it and change nothing.
    pub async fn delete_playlist(&self, id: &PlaylistId) -> Result<(), ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.delete_playlist(id).await,
            Source::Fixtures(_) => Ok(()),
        }
    }

    /// Saves someone else's playlist, or an album by its audio playlist, to the library: a
    /// live write. Fixtures accept it and change nothing.
    pub async fn save_to_library(&self, id: &PlaylistId) -> Result<(), ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.save_playlist_to_library(id).await,
            Source::Fixtures(_) => Ok(()),
        }
    }

    /// Saves a song to the library or removes it, with the token its row gave for that: a
    /// live write. Fixtures accept it and change nothing.
    pub async fn song_library(&self, token: &str) -> Result<(), ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.song_library(token).await,
            Source::Fixtures(_) => Ok(()),
        }
    }

    /// Subscribes to an artist's channel, or unsubscribes: a live write. Fixtures accept it
    /// and change nothing.
    pub async fn subscribe(&self, channel: &ArtistId, on: bool) -> Result<(), ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.subscribe(channel, on).await,
            Source::Fixtures(_) => Ok(()),
        }
    }

    /// Removes someone else's playlist, or an album by its audio playlist, from the library:
    /// a live write. Fixtures accept it and change nothing.
    pub async fn remove_playlist_from_library(&self, id: &PlaylistId) -> Result<(), ApiError> {
        match self {
            Source::SignedOut(_) => Err(ApiError::SignInRequired),
            Source::Unreachable => Err(unreachable()),
            Source::Live(api) => api.remove_playlist_from_library(id).await,
            Source::Fixtures(_) => Ok(()),
        }
    }
}

/// The playlist the fixtures say they made (`Source::create_playlist`).
const CREATED_FIXTURE: &str = "PLfixturecreated";

fn order_podcasts(rows: &mut Vec<PlaylistSummary>) {
    // A continuation can repeat a show from anywhere on an earlier page.
    let mut seen = std::collections::HashSet::with_capacity(rows.len());
    rows.retain(|row| seen.insert(row.id.clone()));
    rows.sort_by_key(|row| match row.id.0.as_str() {
        "RDPN" => 0,
        "SE" => 1,
        _ => 2,
    });
}

/// What every call says while the stored session can't connect.
fn unreachable() -> ApiError {
    ApiError::Network("the stored session couldn't connect yet".into())
}

/// A playlist removal's id, its playlist's bare id and the entries it takes out.
type Removal = (u64, String, Vec<EntryId>);

/// Bind offline folders and Premium status to the credential restored or saved.
/// A renewed credential will verify the owner again on the next connection.
pub(crate) fn login_cache(paths: &featherplay_store::Paths, header: &str) -> LibraryCache {
    let mut hash = Sha256::new();
    hash.update(b"featherplay/folder-login/v1\0");
    hash.update(header.as_bytes());
    LibraryCache::for_login(paths, hash.finalize().into())
}

#[derive(Default)]
struct Session {
    /// None means signed out. The visitor client is built on demand.
    source: Option<Source>,
    /// A reconnect can restore the same identity. A new login or channel
    /// needs its own playback attempts, even if it shares the cookies.
    owner: Option<(u64, featherplay_ytm::Identity)>,
    generation: u64,
    /// Only a persisted login may use the per-identity files.
    cache: Option<LibraryCache>,
    /// Credentials are being replaced. The UI cannot use this handle until
    /// the controller publishes the matching result.
    pending: Option<LibraryCache>,
}

impl Session {
    fn set_source(&mut self, source: Source) {
        match &source {
            Source::Live(api) => self.set_owner((api.session_number(), api.identity().clone())),
            Source::Fixtures(set) => {
                self.set_owner((Arc::as_ptr(set) as usize as u64, Default::default()));
            }
            Source::Unreachable => {}
            Source::SignedOut(_) => self.owner = None,
        }
        self.source = Some(source);
    }

    fn set_owner(&mut self, owner: (u64, featherplay_ytm::Identity)) {
        if self.owner.as_ref() != Some(&owner) {
            self.generation += 1;
            self.owner = Some(owner);
        }
    }

    fn matches(&self, source: &Source) -> bool {
        match (source, &self.source) {
            (Source::Live(a), Some(Source::Live(b))) => {
                a.session_number() == b.session_number() && a.identity() == b.identity()
            }
            (Source::Unreachable, Some(Source::Unreachable)) | (Source::SignedOut(_), None) => true,
            _ => false,
        }
    }
}

/// A pending selection supersedes older requests, but the previous playlist can
/// still receive pages until a replacement actually starts.
#[derive(Default)]
struct Playback {
    requested: u64,
    playing: u64,
}

/// The shared source plus the tokio runtime its calls run on.
#[derive(Clone)]
pub struct Catalog {
    session: Arc<RwLock<Session>>,
    /// Shared by the UI and external controls that can supersede an in-flight play.
    playback: Arc<Mutex<Playback>>,
    /// The visitor client, built on demand so signed-in sessions never hold an unused one.
    guest: Arc<OnceLock<Option<YtMusic>>>,
    /// The entries playlist removals take out (`controller/playlist_tools.rs`), with the
    /// removal's id and the bare playlist id: held, on their way or done, a playlist read
    /// meanwhile shows without them (`drop_removed`).
    removed: Arc<RwLock<Vec<Removal>>>,
    rt: Handle,
}

impl Catalog {
    /// Signed out until the controller sets the session. The visitor client is built lazily
    /// only if a caller actually reads `source()` while signed out.
    pub fn new(rt: Handle) -> Result<Catalog, ApiError> {
        Ok(Catalog {
            session: Arc::default(),
            playback: Arc::default(),
            guest: Arc::new(OnceLock::new()),
            removed: Arc::default(),
            rt,
        })
    }

    /// Supersede any pending catalog play, leaving additive requests alone.
    pub fn request_play(&self) -> u64 {
        let mut play = self.playback.lock_or_recover();
        play.requested = play.requested.wrapping_add(1);
        play.requested
    }

    pub fn still_wanted(&self, request: u64) -> bool {
        request == self.playback.lock_or_recover().requested
    }

    /// The UI replaced the queue or cancelled all loads on a room or account change.
    pub fn replace_queue(&self) {
        let mut play = self.playback.lock_or_recover();
        play.requested = play.requested.wrapping_add(1);
        play.playing = play.requested;
    }

    /// Check the reply and retire the previous playlist in the same critical section.
    pub(crate) fn accept_radio(&self, request: u64, starts: bool) -> bool {
        let mut play = self.playback.lock_or_recover();
        if request != play.requested {
            return false;
        }
        if starts {
            play.playing = request;
        }
        true
    }

    /// Changes even when the same playlist is selected again.
    pub fn play_id(&self) -> u64 {
        self.playback.lock_or_recover().playing
    }

    fn guest(&self) -> Option<YtMusic> {
        self.guest
            .get_or_init(|| match YtMusic::guest() {
                Ok(g) => Some(g),
                Err(e) => {
                    log!("catalog: couldn't build visitor client: {e}");
                    None
                }
            })
            .clone()
    }

    /// Back to the visitor client: a sign-out, or a session that ended.
    pub fn sign_out(&self) {
        self.replace_session(None);
    }

    #[cfg(all(test, feature = "test-support"))]
    pub(crate) fn signing_in(&self) -> bool {
        self.session.read_or_recover().pending.is_some()
    }

    /// The stored credential is present. Its library is available even when
    /// the connection fails and the controller reports Unreachable.
    pub(crate) fn restore_library(&self, cache: Option<LibraryCache>) {
        let previous = std::mem::replace(&mut self.session.write_or_recover().cache, cache);
        if let Some(cache) = previous {
            cache.revoke();
        }
    }

    /// Before changing the stored credential, withdraw access to the old files
    /// and drain in-flight disk operations without holding the catalog lock.
    pub(crate) fn replace_session(&self, pending: Option<LibraryCache>) {
        let previous = {
            let mut session = self.session.write_or_recover();
            if pending.is_none() {
                session.source = None;
                session.owner = None;
            }
            session.pending = pending;
            session.cache.take()
        };
        if let Some(cache) = previous {
            cache.revoke();
        }
    }

    /// An older sign-in may finish after a replacement or sign-out.
    pub(crate) fn publish_login(&self, source: Source, cache: &LibraryCache, kept: bool) -> bool {
        let mut session = self.session.write_or_recover();
        if !session
            .pending
            .as_ref()
            .is_some_and(|p| p.same_login(cache))
        {
            return false;
        }
        session.cache = session.pending.take().filter(|_| kept);
        session.owner = None;
        session.set_source(source);
        true
    }

    /// Reserve disk access with the request, before any asynchronous work.
    /// Never look up a fresh handle from a delayed save.
    pub fn library_cache(&self, source: &Source) -> Option<LibraryCache> {
        let session = self.session.read_or_recover();
        session
            .cache
            .as_ref()
            .filter(|_| session.matches(source))
            .cloned()
    }

    /// A delayed write must neither publish private data nor expire a new login.
    pub fn accepts_write(&self, source: &Source) -> bool {
        let session = self.session.read_or_recover();
        if session.pending.is_some() {
            return false;
        }
        match (source, &session.source) {
            (Source::Fixtures(a), Some(Source::Fixtures(b))) => Arc::ptr_eq(a, b),
            (Source::SignedOut(_), Some(Source::SignedOut(_))) => true,
            _ => session.matches(source),
        }
    }

    /// The source is replaced whole, so a panic elsewhere never leaves it half-set: a
    /// poisoned lock still holds the last source, rather than signing the app out.
    pub fn source(&self) -> Source {
        if let Some(source) = self.session.read_or_recover().source.as_ref() {
            return source.clone();
        }
        match self.guest() {
            Some(guest) => Source::SignedOut(guest),
            None => Source::Unreachable,
        }
    }

    /// The catalogue as a visitor, whoever is signed in: for many searches that are no
    /// account's business.
    pub fn visitor(&self) -> Source {
        if let Some(fixtures @ Source::Fixtures(_)) = &self.session.read_or_recover().source {
            return fixtures.clone();
        }
        self.guest().map_or(Source::Unreachable, Source::SignedOut)
    }

    /// Whether the source is signed in or fixtures: `source()`'s answer, read without
    /// cloning it or building the visitor client.
    pub fn live_or_fixtures(&self) -> bool {
        matches!(
            self.session.read_or_recover().source.as_ref(),
            Some(Source::Live(_) | Source::Fixtures(_))
        )
    }

    /// Exercise a login change offline, including withdrawal of the previous cache.
    #[cfg(feature = "test-support")]
    pub fn fixture_login(&self, cache: &LibraryCache, kept: bool) {
        self.replace_session(Some(cache.clone()));
        let source = Source::Live(YtMusic::guest().unwrap());
        assert!(self.publish_login(source, cache, kept));
    }

    pub fn set(&self, source: Source) {
        self.session.write_or_recover().set_source(source);
    }

    /// Whose login couldn't connect at the start, by its cookies.
    pub(crate) fn set_unreachable(&self, header: &str, identity: featherplay_ytm::Identity) {
        let mut session = self.session.write_or_recover();
        if let Some(number) = YtMusic::login_number(header) {
            session.set_owner((number, identity));
        }
        session.set_source(Source::Unreachable);
    }

    /// Another number once another login or channel has answered. A lost connection to the
    /// same one keeps it.
    pub fn login(&self) -> u64 {
        self.session.read_or_recover().generation
    }

    pub(crate) fn stream_account(&self) -> Option<(u64, YtMusic)> {
        let session = self.session.read_or_recover();
        let Source::Live(api) = session.source.as_ref()? else {
            return None;
        };
        Some((session.generation, api.clone()))
    }

    pub fn runtime(&self) -> &Handle {
        &self.rt
    }

    /// Removal `id` takes `entries` out of `playlist`: reads of it leave them out from now.
    pub fn removing(&self, id: u64, playlist: &PlaylistId, entries: Vec<EntryId>) {
        let bare = bare_playlist_id(&playlist.0).to_string();
        self.removed.write_or_recover().push((id, bare, entries));
    }

    /// Removal `id` was undone or refused: its rows show again.
    pub fn removal_back(&self, id: u64) {
        self.removed.write_or_recover().retain(|(r, ..)| *r != id);
    }

    /// Leaves the rows removals took out of `playlist` (`removing`) out of a page of it just
    /// read: `tracks`, their `entries` and, when it has them, `added`.
    pub fn drop_removed(
        &self,
        playlist: &PlaylistId,
        tracks: &mut Vec<Track>,
        entries: &mut Vec<Option<EntryId>>,
        added: &mut Vec<Option<u64>>,
    ) {
        let bare = bare_playlist_id(&playlist.0);
        let removed = self.removed.read_or_recover();
        if entries.len() != tracks.len() || !removed.iter().any(|(_, p, _)| p == bare) {
            return;
        }
        let gone = |e: &Option<EntryId>| {
            e.as_ref()
                .is_some_and(|e| (removed.iter()).any(|(_, p, es)| p == bare && es.contains(e)))
        };
        if !entries.iter().any(gone) {
            return;
        }
        let keep: Vec<bool> = entries.iter().map(|e| !gone(e)).collect();
        fn keep_only<T>(list: &mut Vec<T>, keep: &[bool]) {
            let mut k = keep.iter();
            list.retain(|_| k.next() == Some(&true));
        }
        keep_only(tracks, &keep);
        keep_only(entries, &keep);
        if added.len() == keep.len() {
            keep_only(added, &keep);
        }
    }

    pub fn fixtures(&self) -> Option<Arc<Fixtures>> {
        match self.session.read_or_recover().source.as_ref() {
            Some(Source::Fixtures(f)) => Some(Arc::clone(f)),
            _ => None,
        }
    }
}

/// `id` as a hash. An account the service didn't name goes by its `session`, if given.
fn account_hash(id: Result<String, ApiError>, session: Option<String>) -> Result<String, ApiError> {
    let id = match (id, session) {
        (Err(ApiError::Parse(why)), Some(session)) => {
            log!("the account has no id: {why}");
            session
        }
        (id, _) => id?,
    };
    let mut hash = Sha256::new();
    hash.update(b"featherplay/import-owner/v1");
    hash.update(id.as_bytes());
    let hash: [u8; 32] = hash.finalize().into();
    Ok(hash[..16].iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is kept by account would be lost under the name of one session.
    #[test]
    fn only_a_fallback_goes_by_the_session() {
        let unnamed = || Err(ApiError::Parse("no id".into()));
        let named =
            |session: Option<&str>| account_hash(Ok("7".into()), session.map(Into::into)).unwrap();
        assert_eq!(named(None), named(Some("1/0")));
        assert!(matches!(
            account_hash(unnamed(), None),
            Err(ApiError::Parse(_))
        ));
        let first = account_hash(unnamed(), Some("1/0".into())).unwrap();
        let second = account_hash(unnamed(), Some("2/0".into())).unwrap();
        assert!(first != second && first != named(None));
        assert!(account_hash(Err(unreachable()), Some("1/0".into())).is_err());
    }

    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
            .block_on(f)
    }

    #[test]
    fn folder_owner_follows_the_saved_login_and_home() {
        let home = crate::test_home("folder-owner");
        let paths = featherplay_store::Paths::from_home(&home);
        let cache = login_cache(&paths, "first");
        cache.remember_folder_owner("0", "alice").unwrap();
        assert_eq!(
            login_cache(&paths, "first").folder_owner("0").as_deref(),
            Some("alice")
        );
        assert!(login_cache(&paths, "first").folder_owner("1").is_none());
        assert!(login_cache(&paths, "renewed").folder_owner("0").is_none());
        assert!(
            login_cache(&paths, "replacement")
                .folder_owner("0")
                .is_none()
        );
        let fresh = featherplay_store::Paths::from_home(&home.join("second"));
        assert!(login_cache(&fresh, "first").folder_owner("0").is_none());
    }

    #[test]
    fn an_unreachable_session_fails_as_a_network_error_not_as_signed_out() {
        let source = Source::Unreachable;
        assert!(matches!(block_on(source.home()), Err(ApiError::Network(_))));
        assert!(matches!(
            block_on(source.album(&AlbumId("a".into()))),
            Err(ApiError::Network(_))
        ));
        assert!(source.signed_in());
    }

    fn fixtures() -> Source {
        Source::Fixtures(Arc::new(Fixtures::load().expect("fixtures")))
    }

    #[test]
    fn the_fixture_library_has_one_own_playlist_then_saved_ones() {
        let read = block_on(fixtures().library_playlists()).expect("playlists");
        assert!(read.complete);
        let playlists = read.rows;
        assert!(
            playlists[0].owned,
            "the recorded playlist stands for an own one"
        );
        assert!(playlists.len() > 1 && playlists[1..].iter().all(|p| !p.owned));
    }

    #[test]
    fn the_podcast_library_opens_each_feed_as_read_only_episodes() {
        let source = fixtures();
        let read = block_on(source.library_podcasts()).expect("podcasts");
        assert!(read.complete);
        assert_eq!(
            read.rows
                .iter()
                .map(|p| p.id.0.as_str())
                .collect::<Vec<_>>(),
            ["RDPN", "SE", "MPSPPLLIpuogIsAZQ"]
        );
        let Source::Fixtures(f) = &source else {
            unreachable!()
        };
        assert_eq!(f.reads("library_podcasts"), 1);
        let [new, saved, show] = read.rows.as_slice() else {
            unreachable!()
        };
        let mut other = show.clone();
        other.id = PlaylistId("MPSPAnother".into());
        let mut repeated = show.clone();
        repeated.title.clear();
        let mut pages = vec![
            show.clone(),
            other.clone(),
            saved.clone(),
            repeated,
            new.clone(),
        ];
        order_podcasts(&mut pages);
        assert_eq!(pages, [new.clone(), saved.clone(), show.clone(), other]);
        assert_eq!(f.reads("podcast_show") + f.reads("podcast_show_vl"), 0);
        for card in read.rows {
            assert!(!card.owned && card.thumbnail.is_some());
            let (page, rest) = block_on(source.playlist_first(&card.id)).expect("episodes");
            assert_eq!(page.summary.id, card.id);
            assert_eq!(page.summary.title, card.title);
            assert!(!page.editable && page.saved.is_none() && rest.is_none());
            assert!(!page.tracks.is_empty());
            assert!(
                page.tracks
                    .iter()
                    .all(|t| t.video_type == featherplay_core::model::VideoType::Episode)
            );
            assert!(
                block_on(source.playlist_radio(&card.id))
                    .unwrap()
                    .is_empty()
            );
        }
        assert_eq!(f.reads("radio") + f.reads("playlist_mix"), 0);
    }

    /// The fixture artist's "Show all"s open: the songs playlist, and the recorded
    /// discography for its albums and for a chip.
    #[test]
    fn the_fixture_artists_show_alls_open() {
        let source = fixtures();
        let artist = block_on(source.artist(&ArtistId("a".into()))).expect("artist");
        let songs = artist.songs_all.expect("songs go on");
        assert!(
            !block_on(source.playlist(&songs))
                .expect("songs")
                .tracks
                .is_empty()
        );
        let all = block_on(source.artist_releases(&artist.albums_all.expect("albums go on")))
            .expect("albums");
        assert_eq!(all.items.len(), 11);
        let chip = &all.chips[1].target;
        assert_eq!(block_on(source.artist_releases(chip)).expect("chip"), all);
    }

    #[test]
    fn playlist_edits_change_the_fixture_editor_but_leave_recordings_intact() {
        let source = fixtures();
        let before = block_on(source.library_playlists()).expect("playlists");
        let id = before.rows[0].id.clone();
        let change = PlaylistChange {
            title: Some("New name".into()),
            description: Some("Second line".into()),
        };
        block_on(source.update_playlist(&id, &change)).expect("edit");
        let details = block_on(source.playlist_details(&id)).unwrap();
        assert_eq!(details.summary.title, "New name");
        assert_eq!(details.description, "Second line");
        let made = block_on(source.create_playlist(
            "New",
            &[TrackId("t".into())],
            PlaylistPrivacy::Unlisted,
        ))
        .expect("create");
        assert!(
            block_on(source.playlist(&made)).is_ok(),
            "the new one opens"
        );
        let moves = [PlaylistMove {
            entry: featherplay_ytm::EntryId("e1".into()),
            before: None,
        }];
        block_on(source.move_in_playlist(&id, &moves)).expect("move");
        let removes = [PlaylistRemove {
            entry: featherplay_ytm::EntryId("e1".into()),
            track: TrackId("t".into()),
        }];
        block_on(source.remove_from_playlist(&id, &removes)).expect("remove songs");
        block_on(source.add_to_playlist(&id, &[TrackId("t".into())])).expect("add songs");
        block_on(source.delete_playlist(&id)).expect("delete");
        block_on(source.remove_playlist_from_library(&id)).expect("remove");
        assert_eq!(block_on(source.library_playlists()).expect("after"), before);
    }

    #[test]
    fn the_account_signed_out_asks_to_sign_in_rather_than_ending_a_session() {
        let id = PlaylistId("PLx".into());
        let signed_out = Source::SignedOut(YtMusic::guest().expect("guest"));
        assert!(matches!(
            block_on(signed_out.delete_playlist(&id)),
            Err(ApiError::SignInRequired)
        ));
        assert!(matches!(
            block_on(signed_out.library_playlists()),
            Err(ApiError::SignInRequired)
        ));
        assert!(matches!(
            block_on(signed_out.history()),
            Err(ApiError::SignInRequired)
        ));
        assert!(matches!(
            block_on(Source::Unreachable.update_playlist(&id, &PlaylistChange::default())),
            Err(ApiError::Network(_))
        ));
        assert!(matches!(
            block_on(signed_out.create_playlist("x", &[], PlaylistPrivacy::Private)),
            Err(ApiError::SignInRequired)
        ));
        assert!(matches!(
            block_on(signed_out.move_in_playlist(&id, &[])),
            Err(ApiError::SignInRequired)
        ));
        assert!(matches!(
            block_on(signed_out.remove_from_playlist(&id, &[])),
            Err(ApiError::SignInRequired)
        ));
        assert!(matches!(
            block_on(signed_out.add_to_playlist(&id, &[])),
            Err(ApiError::SignInRequired)
        ));
        for automatic in ["LM", "RDPN", "SE"] {
            assert!(
                matches!(
                    block_on(signed_out.playlist_first(&PlaylistId(automatic.into()))),
                    Err(ApiError::SignInRequired)
                ),
                "{automatic}"
            );
        }
    }

    #[test]
    fn a_fixture_playlist_radio_is_the_radio_recording() {
        let tracks = block_on(fixtures().playlist_radio(&PlaylistId("PLx".into()))).expect("radio");
        assert!(!tracks.is_empty());
    }
}
