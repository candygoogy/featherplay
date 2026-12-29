//! `YtMusic`: the requests. Parsing lives in `convert`.
//!
//! A refused read is sent once more after the music page renews the session; a second
//! refusal is checked with another account request (`read_account`). Writes are never replayed.
//!
//! Signed out (`YtMusic::guest`), the client reads the catalogue as a visitor: search,
//! albums, artists, public playlists, Home, Explore, radio and lyrics. What belongs to an
//! account (the library, Liked songs, the history, ratings, playlist edits, the account
//! menu) is `ApiError::SignInRequired`, without a request.
//!
//! Identities: one cookie session can act as any Google account signed in to its cookie
//! jar, and as any of their brand (channel) accounts. The identity goes in two headers,
//! as yt-dlp sends them: `X-Goog-AuthUser` (the account's index in the jar) and
//! `X-Goog-PageId` (the brand account's page id). ytmusicapi puts the brand id in the
//! body instead (`context.user.onBehalfOfUser`), which ytmapi-rs 0.3.3's typed queries
//! can't carry: their context is fixed (and nests `user` under `client`). The headers are
//! default headers of the reqwest client handed to ytmapi-rs, so every request carries
//! them, typed and raw alike. The SAPISIDHASH is the same for every identity (checked
//! live: each identity's library reads differently). Switching builds a new client
//! around the same `BrowserToken`, with no request.

mod check;
mod comments;
mod cookies;
mod guest;
mod holding;
mod http;
mod liked_videos;
pub use liked_videos::{SongIds, song_ids};
mod page;
pub(crate) mod plays;
mod podcasts;
pub use podcasts::WebLists;
mod query;
#[cfg(test)]
mod tests;

use featherplay_core::radio::{RadioChoice, RadioPage};
use std::fmt;
use std::future::Future;
use std::ops::ControlFlow;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use featherplay_core::model::{AlbumId, ArtistId, LikeStatus, PlaylistId, Track, TrackId};
use ytmapi_rs::YtMusicBuilder;
use ytmapi_rs::auth::{AuthToken, BrowserToken};
use ytmapi_rs::common::{
    AlbumID, ApiOutcome, ArtistChannelID, FeedbackTokenAddToLibrary, LikeStatus as YtLike,
    LyricsID, PlaylistID, VideoID, YoutubeID,
};
use ytmapi_rs::query::library::GetLibrarySortOrder;
use ytmapi_rs::query::playlist::{DuplicateHandlingMode, PrivacyStatus};
use ytmapi_rs::query::search::{
    AlbumsFilter, ArtistsFilter, EpisodesFilter, FilteredSearch, PlaylistsFilter, PodcastsFilter,
    SongsFilter, VideosFilter,
};
use ytmapi_rs::query::{
    AddPlaylistItemsQuery, CreatePlaylistQuery, DeletePlaylistQuery, EditPlaylistQuery,
    EditSongLibraryStatusQuery, GetAlbumQuery, GetArtistQuery, GetLibraryAlbumsQuery,
    GetLibraryArtistSubscriptionsQuery, GetLibraryPlaylistsQuery, GetLibraryPodcastsQuery,
    GetLibrarySongsQuery, GetLyricsIDQuery, GetLyricsQuery, GetPlaylistTracksQuery,
    GetSearchSuggestionsQuery, GetWatchPlaylistQuery, PostQuery, Query, RatePlaylistQuery,
    RateSongQuery, SearchQuery, SubscribeArtistQuery, UnsubscribeArtistsQuery,
};

use self::check::{Check, Evidence};
use self::cookies::Cookies;
use self::guest::{GuestToken, plausible_version};
use self::http::{account_client, empty, guest_error, guest_reply, http_client, refused, sized};
use self::query::{
    AccountMenuQuery, Browse, HomeQuery, MOBILE_BROWSE_URL, MoveInPlaylist, Post,
    RemoveFromPlaylist, mobile_browse,
};
use crate::convert::{self, PlaylistRest, map_error};
use crate::{
    AccountIdentity, AccountInfo, Added, Album, AlbumSummary, ApiError, Artist, ArtistSummary,
    BrowseRef, Charts, HistoryDay, HomeFeed, HomeShelf, Identity, MoodPage, MoodSection, Playlist,
    PlaylistMove, PlaylistPart, PlaylistPrivacy, PlaylistRemove, PlaylistSummary, Releases,
    SearchFilter, SearchResults, SearchSuggestions, SongLyrics,
};

/// Upper bound on continuation pages for one list (about 100 rows per page).
pub(crate) const MAX_PAGES: usize = 50;
/// Upper bounds on a discography (`artist_releases`): its pages, the first included, and
/// its releases. One page held 92 (2026-11-26).
const RELEASE_PAGES: usize = 10;
const MAX_RELEASES: usize = 500;

/// The Google account index header (`authuser`).
const AUTH_USER: &str = "x-goog-authuser";
/// The brand account header (the delegated session's page id).
const PAGE_ID: &str = "x-goog-pageid";

/// A request's future, boxed in this crate (`raw_post`).
type Boxed<'a, T> = Pin<Box<dyn Future<Output = Result<T, ApiError>> + Send + 'a>>;

/// A library list may have stopped at a failed continuation or the page limit.
/// Its rows are still usable, but only a complete read can replace a cached list.
#[derive(Debug, PartialEq)]
pub struct LibraryRead<T> {
    pub rows: T,
    pub complete: bool,
    /// What stopped a continuation. A page limit has no service error.
    pub error: Option<ApiError>,
}

impl<T> LibraryRead<T> {
    pub fn complete(rows: T) -> Self {
        Self {
            rows,
            complete: true,
            error: None,
        }
    }

    pub fn partial(rows: T) -> Self {
        Self {
            rows,
            complete: false,
            error: None,
        }
    }

    pub fn map<U>(self, wrap: impl FnOnce(T) -> U) -> LibraryRead<U> {
        LibraryRead {
            rows: wrap(self.rows),
            complete: self.complete,
            error: self.error,
        }
    }
}

/// A client for YouTube Music: signed in and acting as one identity, or signed out
/// (`guest`). Cheap to clone. Rebuilds its underlying HTTP client automatically when
/// `featherplay_proxy::route()` changes (DoH or custom proxy).
#[derive(Clone)]
pub struct YtMusic {
    session: Session,
    identity: Identity,
    /// `session_number`.
    number: u64,
    /// Without the session or the identity headers: the mobile lyrics request.
    public: Arc<Mutex<(u64, reqwest::Client)>>,
    discussion: Arc<Mutex<comments::Pool>>,
}

#[derive(Clone)]
enum Session {
    Account {
        /// Route-tracked HTTP client and ytmapi-rs handle for this identity.
        state: Arc<Mutex<AccountState>>,
        /// Shared by all identities and their HTTP clients, including after a route change.
        cookies: Arc<Cookies>,
        /// Resumed with a kept client version (`resume`): its own sign-in, done once.
        refresh: Option<Arc<tokio::sync::OnceCell<String>>>,
    },
    /// No cookies, route-tracked.
    Guest(Arc<Mutex<(u64, ytmapi_rs::YtMusic<GuestToken>)>>),
}

/// What a signed-in read needs: the catalogue (search, albums, Home), which a signed-out
/// reply still carries, or the account (its library, history, Liked songs, identities).
#[derive(Clone, Copy)]
enum Need {
    Catalogue,
    Account,
}

/// A refusal while the account still checks out: the endpoint, not the session.
fn refusal() -> ApiError {
    ApiError::Network(crate::DENIED.into())
}

/// A refusal of the history: `http::denied`, or a page that only asks to sign in.
fn history_denied(raw: &str) -> bool {
    http::denied(raw) || convert::history_asks_to_sign_in(raw)
}

struct AccountState {
    route: u64,
    header: Arc<str>,
    http: reqwest::Client,
    inner: ytmapi_rs::YtMusic<BrowserToken>,
    token: BrowserToken,
}

impl AccountState {
    fn update(&mut self, header: Arc<str>, version: &str) -> Result<(), ApiError> {
        let sapisid = page::sapisid(&header).ok_or(ApiError::AuthExpired)?;
        let token = page::token(&header, sapisid, version)?;
        self.inner = account_client(&token, self.http.clone())?;
        self.token = token;
        self.header = header;
        Ok(())
    }
}

/// A sign-in's number is stable across identities, never stored.
fn session_of(sapisid: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    sapisid.hash(&mut h);
    h.finish().max(1)
}

impl fmt::Debug for YtMusic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("YtMusic { .. }")
    }
}

impl YtMusic {
    /// `cookies` is the browser's `cookie:` header for music.youtube.com. Acts as the
    /// identity last chosen in that browser.
    pub async fn from_cookie_header(cookies: &str) -> Result<YtMusic, ApiError> {
        YtMusic::connect(cookies, &Identity::default()).await
    }

    /// Signs in with `cookies` (one request, for the client version) and acts as
    /// `identity`.
    pub async fn connect(cookies: &str, identity: &Identity) -> Result<YtMusic, ApiError> {
        let cookies = Cookies::new(cookies.trim());
        let http = http_client(identity)?;
        let version = page::sign_in(&http, page::PAGE_URL, &cookies).await?;
        Self::account_session(cookies, identity, &version, false, http)
    }

    /// Signs in with `cookies` and the client version an earlier `connect` read
    /// (`client_version`), and acts as `identity`. Sends nothing: the request `connect`
    /// waits for is left out, so the first page's request can go at once. The cookies are
    /// checked as `connect` checks them (a signing cookie, else `AuthExpired`); an odd version is
    /// a `Parse` error, and the caller connects instead.
    pub fn resume(
        cookies: &str,
        identity: &Identity,
        client_version: &str,
    ) -> Result<YtMusic, ApiError> {
        if !plausible_version(client_version) {
            return Err(ApiError::Parse("the kept client version isn't one".into()));
        }
        let cookies = Cookies::new(cookies.trim());
        Self::account_session(
            cookies,
            identity,
            client_version,
            true,
            http_client(identity)?,
        )
    }

    /// The client version a signed-in client sends (to keep for `resume`): a resumed one's
    /// fresh version once `refresh` has it. `None` for a visitor's, which is worked out
    /// from the date.
    pub fn client_version(&self) -> Option<String> {
        self.account_snapshot()
            .ok()
            .map(|(_, _, token)| token.client_version().into_owned())
    }

    /// A resumed session (`resume`) signs in as `connect` does, once (one request for the
    /// page), and its requests use the fresh version from then on. Returns that version;
    /// `None` without a request when the client wasn't resumed. A failure is `connect`'s
    /// (`Network` or `Parse` for an unreadable page), and a later call tries
    /// again. Boxed (`raw_post`).
    #[inline(never)]
    pub fn refresh(&self) -> Boxed<'_, Option<String>> {
        Box::pin(async move {
            let Session::Account {
                refresh: Some(refresh),
                ..
            } = &self.session
            else {
                return Ok(None);
            };
            let version = refresh
                .get_or_try_init(|| self.renew(page::PAGE_URL))
                .await?;
            Ok(Some(version.clone()))
        })
    }

    /// Signed out: the catalogue as a visitor, without cookies. Sends nothing. With no HTTP
    /// client to be had, every request fails as a network error, as with no network (logged).
    pub fn guest() -> Result<YtMusic, ApiError> {
        let route = featherplay_proxy::route();
        // Both of a visitor's clients are the default identity's: one client, one pool.
        let http = http_client(&Identity::default()).unwrap_or_else(|e| {
            log::warn!("{e}; offline");
            featherplay_proxy::offline()
        });
        let client = ytmapi_rs::Client::new_from_reqwest_client(http.clone());
        let inner = YtMusicBuilder::new_with_client(client)
            .with_auth_token(GuestToken)
            .build()
            .map_err(map_error)?;
        Ok(YtMusic {
            session: Session::Guest(Arc::new(Mutex::new((route, inner)))),
            identity: Identity::default(),
            number: 0,
            public: Arc::new(Mutex::new((route, http))),
            discussion: Default::default(),
        })
    }

    /// Whether this client has an account (`connect`), rather than being a visitor
    /// (`guest`).
    pub fn signed_in(&self) -> bool {
        matches!(self.session, Session::Account { .. })
    }

    /// The same session acting as `identity`. Sends nothing. A resumed session not
    /// refreshed yet stays resumed (with a `refresh` of its own: this identity's).
    pub fn as_identity(&self, identity: &Identity) -> Result<YtMusic, ApiError> {
        let Session::Account {
            cookies, refresh, ..
        } = &self.session
        else {
            return Err(ApiError::SignInRequired);
        };
        let (_, token) = self.account()?;
        let resumed = refresh.as_ref().is_some_and(|r| r.get().is_none());
        let mut next = Self::account_session(
            cookies.clone(),
            identity,
            &token.client_version(),
            resumed,
            http_client(identity)?,
        )?;
        next.number = self.number;
        Ok(next)
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// Which sign-in this client belongs to: the same for every client of one cookie
    /// session (its identities, a reconnect), another for another sign-in; 0 for a visitor.
    /// Two sign-ins' own identities (`Identity::default`) can be two Google accounts.
    pub fn session_number(&self) -> u64 {
        self.number
    }

    fn account_session(
        cookies: Arc<Cookies>,
        identity: &Identity,
        version: &str,
        resumed: bool,
        http: reqwest::Client,
    ) -> Result<YtMusic, ApiError> {
        let header = cookies.header();
        let sapisid = page::sapisid(&header).ok_or(ApiError::AuthExpired)?;
        let token = page::token(&header, sapisid, version)?;
        let number = session_of(sapisid);
        let route = featherplay_proxy::route();
        // The default identity's client sends no identity headers, so it's the public one
        // too, as a visitor's: one pool, and the lyrics request may go on an open connection.
        let public = if identity.is_default() {
            http.clone()
        } else {
            http_client(&Identity::default())?
        };
        let inner = account_client(&token, http.clone())?;
        Ok(YtMusic {
            session: Session::Account {
                state: Arc::new(Mutex::new(AccountState {
                    route,
                    header,
                    http,
                    inner,
                    token,
                })),
                cookies,
                refresh: resumed.then(|| Arc::new(tokio::sync::OnceCell::new())),
            },
            identity: identity.clone(),
            number,
            public: Arc::new(Mutex::new((route, public))),
            discussion: Default::default(),
        })
    }

    /// The public HTTP client for the current route.
    fn public_http(&self) -> reqwest::Client {
        let mut guard = self.public.lock().unwrap_or_else(PoisonError::into_inner);
        let route = featherplay_proxy::route();
        if guard.0 != route {
            match http_client(&Identity::default()) {
                Ok(client) => guard.1 = client,
                Err(e) => log::warn!("ytm: public client wasn't rebuilt: {e}"),
            }
            guard.0 = route;
        }
        guard.1.clone()
    }

    /// The guest ytmapi-rs client for the current route.
    fn guest_client(
        guest: &Mutex<(u64, ytmapi_rs::YtMusic<GuestToken>)>,
    ) -> ytmapi_rs::YtMusic<GuestToken> {
        let mut guard = guest.lock().unwrap_or_else(PoisonError::into_inner);
        let route = featherplay_proxy::route();
        if guard.0 != route {
            match http_client(&Identity::default()).and_then(|http| {
                let client = ytmapi_rs::Client::new_from_reqwest_client(http);
                YtMusicBuilder::new_with_client(client)
                    .with_auth_token(GuestToken)
                    .build()
                    .map_err(map_error)
            }) {
                Ok(inner) => guard.1 = inner,
                Err(e) => log::warn!("ytm: guest client wasn't rebuilt: {e}"),
            }
            guard.0 = route;
        }
        guard.1.clone()
    }

    /// One query. Read the unfiltered shelves directly since ytmapi-rs
    /// cannot parse the current card layout.
    pub async fn search(&self, q: &str, f: SearchFilter) -> Result<SearchResults, ApiError> {
        let mut out = SearchResults::default();
        match f {
            SearchFilter::All => {
                let query: SearchQuery<ytmapi_rs::query::search::BasicSearch> = q.into();
                return convert::search_all(&self.raw(&query).await?);
            }
            SearchFilter::Songs => {
                let query: SearchQuery<FilteredSearch<SongsFilter>> = q.into();
                out.songs = convert::search_songs(&self.raw(&query).await?)?;
            }
            SearchFilter::Videos => {
                let query: SearchQuery<FilteredSearch<VideosFilter>> = q.into();
                out.songs = convert::search_videos(&self.raw(&query).await?)?;
            }
            SearchFilter::Albums => {
                let query: SearchQuery<FilteredSearch<AlbumsFilter>> = q.into();
                out.albums = convert::search_albums(&self.raw(&query).await?)?;
            }
            SearchFilter::Artists => {
                let query: SearchQuery<FilteredSearch<ArtistsFilter>> = q.into();
                out.artists = convert::search_artists(&self.raw(&query).await?)?;
            }
            SearchFilter::Podcasts | SearchFilter::Episodes => {
                let mut results = convert::search_all(&self.search_raw(q, f).await?)?;
                if f == SearchFilter::Podcasts {
                    out.podcasts = std::mem::take(&mut results.podcasts);
                } else {
                    out.episodes = std::mem::take(&mut results.episodes);
                }
            }
            SearchFilter::Playlists => {
                let query: SearchQuery<FilteredSearch<PlaylistsFilter>> = q.into();
                out.playlists = convert::search_playlists(&self.raw(&query).await?)?;
            }
        }
        Ok(out)
    }

    /// Signed-out YouTube video search (`www.youtube.com`). Never sends account
    /// cookies, authorization or visitor headers, and never asks to sign in on
    /// refusal.
    pub async fn search_youtube_videos(&self, q: &str) -> Result<Vec<Track>, ApiError> {
        convert::search_all_videos(&self.public_search(q, holding::ORIGIN).await?)
    }

    // Unlike playlist membership, search must never inherit the account client's
    // default headers, sign the request or try to renew a refused session.
    async fn public_search(&self, query: &str, origin: &str) -> Result<String, ApiError> {
        let reply = self
            .public_http()
            .post(format!("{origin}/youtubei/v1/search?prettyPrint=false"))
            .header("Origin", holding::ORIGIN)
            .json(&serde_json::json!({
                "context": holding::web_context(),
                "query": query,
                "params": "EgIQAQ==",
            }))
            .send()
            .await
            .map_err(|_| ApiError::Network("video search failed".into()))?;
        if !reply.status().is_success() {
            return Err(convert::public_search_error(reply.status().as_u16().into()));
        }
        http::sized_body(reply).await
    }

    /// The search's raw JSON, as `search` gets it. For recording fixtures: scrub
    /// it before it's stored anywhere. One request, read-only.
    pub async fn search_raw(&self, q: &str, f: SearchFilter) -> Result<String, ApiError> {
        match f {
            SearchFilter::All => {
                let query: SearchQuery<ytmapi_rs::query::search::BasicSearch> = q.into();
                self.raw(&query).await
            }
            SearchFilter::Songs => {
                let query: SearchQuery<FilteredSearch<SongsFilter>> = q.into();
                self.raw(&query).await
            }
            SearchFilter::Videos => {
                let query: SearchQuery<FilteredSearch<VideosFilter>> = q.into();
                self.raw(&query).await
            }
            SearchFilter::Albums => {
                let query: SearchQuery<FilteredSearch<AlbumsFilter>> = q.into();
                self.raw(&query).await
            }
            SearchFilter::Artists => {
                let query: SearchQuery<FilteredSearch<ArtistsFilter>> = q.into();
                self.raw(&query).await
            }
            SearchFilter::Playlists => {
                let query: SearchQuery<FilteredSearch<PlaylistsFilter>> = q.into();
                self.raw(&query).await
            }
            SearchFilter::Podcasts => {
                let query: SearchQuery<FilteredSearch<PodcastsFilter>> = q.into();
                self.raw(&query).await
            }
            SearchFilter::Episodes => {
                let query: SearchQuery<FilteredSearch<EpisodesFilter>> = q.into();
                self.raw(&query).await
            }
        }
    }

    pub async fn episode(&self, id: &TrackId) -> Result<(Track, convert::Notes), ApiError> {
        let raw = self
            .browse_raw(&format!("MPED{}", id.0), None, None)
            .await?;
        convert::episode_page(&raw, id)
    }

    /// What YouTube Music suggests while `q` is typed: completions, then a few direct
    /// results. One request, read-only.
    pub async fn search_suggestions(&self, q: &str) -> Result<SearchSuggestions, ApiError> {
        convert::search_suggestions(&self.search_suggestions_raw(q).await?)
    }

    /// What YouTube Music suggests while `q` is typed (`music/get_search_suggestions`), raw:
    /// query completions, then a few direct results. ytmapi-rs 0.3.3 has the query but
    /// parses only the completions. One request, read-only; for recording fixtures, scrub
    /// it first (a signed-in reply lists the account's past searches).
    pub async fn search_suggestions_raw(&self, q: &str) -> Result<String, ApiError> {
        self.raw(&GetSearchSuggestionsQuery::new(q)).await
    }

    /// The first page, then its continuations one after another, at most `MAX_PAGES`, each
    /// read as it comes (`PlaylistPaging`). Our own paging: ytmapi-rs's stream finds the next
    /// token by parsing the page with its typed parser, so a page it can't read silently ends
    /// the list there. A mix's pages never run out of tokens; `PlaylistPaging` tells where
    /// its list ends. A signed-out first page is `AuthExpired` and nothing more is fetched;
    /// a later page that fails ends the list with the songs so far (`so_far`).
    pub async fn liked_songs(&self) -> Result<LibraryRead<Vec<Track>>, ApiError> {
        self.account()?;
        let query = GetPlaylistTracksQuery::new(PlaylistID::from_raw("VLLM"));
        let base = Post::of(&query);
        let mut paging = convert::PlaylistPaging::default();
        let mut page = paging.read_as(&self.account_read(&base).await?, true)?;
        let mut tracks = std::mem::take(&mut page.tracks);
        while let Some(t) = page.token.take() {
            if paging.pages() >= MAX_PAGES {
                capped("liked songs", tracks.len());
                return Ok(LibraryRead::partial(tracks));
            }
            let next =
                async { paging.read_as(&self.account_read(&base.next(t)).await?, true) }.await;
            match next {
                Ok(next) => page = next,
                Err(e) => return so_far(tracks, paging.pages(), e, "liked songs"),
            }
            tracks.append(&mut page.tracks);
        }
        Ok(LibraryRead::complete(tracks))
    }

    /// Parsed from raw JSON with our own paging: ytmapi-rs 0.3.3 fails on
    /// library playlists whose subtitle has no track count.
    pub async fn library_playlists(&self) -> Result<LibraryRead<Vec<PlaylistSummary>>, ApiError> {
        self.library_pages(
            Post::of(&GetLibraryPlaylistsQuery),
            convert::library_playlists_page,
        )
        .await
    }

    /// Saved podcast shows and any automatic episode lists the account offers.
    pub async fn library_podcasts(&self) -> Result<LibraryRead<Vec<PlaylistSummary>>, ApiError> {
        let music = self.music_podcasts().await?;
        Ok(self.web_lists().await.merge(music, true))
    }

    /// The primary list can be shown even before the web request finishes.
    pub async fn music_podcasts(&self) -> Result<LibraryRead<Vec<PlaylistSummary>>, ApiError> {
        self.library_pages(
            Post::of(&GetLibraryPodcastsQuery::new(
                GetLibrarySortOrder::RecentlySaved,
            )),
            convert::library_podcasts_page,
        )
        .await
    }

    pub async fn web_lists(&self) -> WebLists {
        podcasts::web(std::time::Duration::from_secs(8), |body| {
            self.ask_web("browse", body, "saved playlists")
        })
        .await
    }

    /// Parsed from raw JSON with our own paging: ytmapi-rs 0.3.3 fails on an
    /// empty album library.
    pub async fn library_albums(&self) -> Result<LibraryRead<Vec<AlbumSummary>>, ApiError> {
        self.library_pages(
            Post::of(&GetLibraryAlbumsQuery::new(
                GetLibrarySortOrder::RecentlySaved,
            )),
            convert::library_albums_page,
        )
        .await
    }

    /// The artists the account subscribes to (the library's Artists as YouTube Music shows
    /// it), paged from raw JSON (`library_pages`, by the shelf's tokens) and read a row at a
    /// time.
    pub async fn library_subscriptions(&self) -> Result<LibraryRead<Vec<ArtistSummary>>, ApiError> {
        self.library_pages(
            Post::of(&GetLibraryArtistSubscriptionsQuery::new(
                GetLibrarySortOrder::RecentlySaved,
            )),
            convert::library_subscriptions_page,
        )
        .await
    }

    /// The songs saved to the account's library (its Songs list), paged and read from raw
    /// JSON as `library_subscriptions`, each row as a playlist's.
    pub async fn library_songs(&self) -> Result<LibraryRead<Vec<Track>>, ApiError> {
        self.library_pages(
            Post::of(&GetLibrarySongsQuery::new(
                GetLibrarySortOrder::RecentlySaved,
            )),
            convert::library_songs_page,
        )
        .await
    }

    /// Accepts the id with or without the `VL` browse prefix. Liked songs and the two
    /// automatic episode lists require the account, even on their later pages.
    pub async fn playlist(&self, id: &PlaylistId) -> Result<Playlist, ApiError> {
        self.whole_playlist(id, None).await
    }

    /// Unlike a link, a card can supply a header for a show absent from Music.
    pub async fn playlist_card(&self, card: &PlaylistSummary) -> Result<Playlist, ApiError> {
        self.whole_playlist(&card.id, Some(card)).await
    }

    async fn whole_playlist(
        &self,
        id: &PlaylistId,
        card: Option<&PlaylistSummary>,
    ) -> Result<Playlist, ApiError> {
        let mut whole: Option<Playlist> = None;
        let pages = self
            .by_page(id, card, |part| {
                match (part, &mut whole) {
                    (PlaylistPart::First(p), _) => whole = Some(*p),
                    (
                        PlaylistPart::More {
                            tracks,
                            entries,
                            added,
                            gone,
                            gone_at,
                        },
                        Some(p),
                    ) => {
                        let before = p.tracks.len() + p.gone;
                        p.gone_at.extend(gone_at.iter().map(|at| before + at));
                        p.tracks.extend(tracks);
                        p.entries.extend(entries);
                        p.added.extend(added);
                        p.gone += gone;
                    }
                    (PlaylistPart::More { .. }, None) => {}
                }
                ControlFlow::Continue(())
            })
            .await?;
        let mut playlist = whole.ok_or_else(empty)?;
        playlist.pages = pages;
        Ok(playlist)
    }

    /// `playlist` a page at a time: each is handed to `each` as soon as it's read, before
    /// the next is asked for, so a long list (a mix of 500 songs is 19 pages, ~10 s) shows
    /// its first songs after one request. Pages are fetched one after another, at most
    /// `MAX_PAGES`, to the end of the list (`PlaylistPaging`), or until `each` breaks.
    /// Returns how many pages were read. A page that fails after the first ends it with
    /// that error; the pages handed on stay handed on.
    pub async fn playlist_by_page(
        &self,
        id: &PlaylistId,
        each: impl FnMut(PlaylistPart) -> ControlFlow<()> + Send,
    ) -> Result<usize, ApiError> {
        self.by_page(id, None, each).await
    }

    async fn by_page(
        &self,
        id: &PlaylistId,
        card: Option<&PlaylistSummary>,
        mut each: impl FnMut(PlaylistPart) -> ControlFlow<()> + Send,
    ) -> Result<usize, ApiError> {
        let (first, rest) = self.playlist_card_first(id, card).await?;
        if first.summary.id.0 == convert::LIKED_VIDEOS {
            let more = each(PlaylistPart::First(Box::new(first))).is_continue();
            return match rest.filter(|_| more) {
                Some(rest) => self.playlist_rest(rest, each).await,
                None => Ok(1),
            };
        }
        let query = playlist_query(
            &rest
                .as_ref()
                .map_or_else(|| first.summary.id.clone(), PlaylistRest::query_id),
        );
        let base = Post::of(&query);
        let base = &base;
        let private = convert::account_playlist(&id.0);
        let fetch = move |token: String| self.playlist_page(base, private, token);
        follow_playlist(first, rest, fetch, &mut each).await
    }

    /// A playlist's continuation uses the same account or catalogue read as its first page.
    fn playlist_page<'a>(
        &'a self,
        base: &'a Post<'a>,
        private: bool,
        token: String,
    ) -> Boxed<'a, String> {
        if !private {
            return self.raw_post(base.next(token));
        }
        Box::pin(async move { self.account_read(&base.next(token)).await })
    }

    /// One page, including its cursor. An id from History may arrive before
    /// the Library has its saved cards. Only a missing show needs the lookup.
    pub async fn playlist_first(
        &self,
        id: &PlaylistId,
    ) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
        self.playlist_card_first(id, None).await
    }

    pub async fn playlist_card_first(
        &self,
        id: &PlaylistId,
        card: Option<&PlaylistSummary>,
    ) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
        if id.0.starts_with("MPSPPL") && self.signed_in() {
            let read = |key: PlaylistId| async move { self.raw(&playlist_query(&key)).await };
            return podcasts::open(id, card, self.web_lists(), read).await;
        }
        if convert::bare_playlist_id(&id.0) == convert::LIKED_VIDEOS {
            return self.liked_videos(None).await;
        }
        let signed_in = convert::account_playlist(&id.0);
        if signed_in {
            self.account()?;
        }
        let raw = if signed_in {
            self.account_read(&Post::of(&playlist_query(id))).await?
        } else {
            self.raw(&playlist_query(id)).await?
        };
        match convert::first_page(&raw, id, signed_in) {
            // A podcast's list (a pasted `playlist?list=PL…`) has no header there: its show
            // page has, one more request.
            Err(e) => match convert::podcast_show(&raw, &id.0) {
                Some(show) => {
                    let show = PlaylistId(show);
                    convert::first_page(&self.raw(&playlist_query(&show)).await?, &show, false)
                }
                None => Err(e),
            },
            ok => ok,
        }
    }

    /// One explicitly requested page. The caller keeps its cursor for Retry.
    pub async fn show_more(
        &self,
        rest: PlaylistRest,
    ) -> Result<(convert::PageRows, Option<PlaylistRest>), ApiError> {
        if !convert::podcast_playlist(&rest.id().0) {
            return Err(ApiError::NotFound);
        }
        let query = playlist_query(&rest.query_id());
        let raw = self
            .playlist_page(
                &Post::of(&query),
                convert::account_playlist(&rest.id().0),
                rest.token().to_string(),
            )
            .await?;
        rest.read(&raw)
    }

    pub async fn show_sorted(
        &self,
        id: &PlaylistId,
        params: &str,
        oldest: bool,
    ) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
        if !id.0.starts_with("MPSP") || params.is_empty() {
            return Err(ApiError::NotFound);
        }
        let raw = self.browse_raw(&id.0, Some(params), None).await?;
        let result = convert::first_page(&raw, id, false)?;
        if result
            .0
            .show_order
            .as_ref()
            .is_none_or(|order| order.oldest_first != oldest)
            || result.0.missing_shelf
        {
            return Err(ApiError::Parse("unconfirmed episode order".into()));
        }
        Ok(result)
    }

    /// The rest of a playlist from where `playlist_first` stopped, a page at a time as
    /// `playlist_by_page` reads them. Returns how many pages were read, the first included.
    pub async fn playlist_rest(
        &self,
        rest: PlaylistRest,
        mut each: impl FnMut(PlaylistPart) -> ControlFlow<()> + Send,
    ) -> Result<usize, ApiError> {
        if rest.id().0 == convert::LIKED_VIDEOS {
            return self.liked_videos_rest(rest, &mut each).await;
        }
        let query = playlist_query(&rest.query_id());
        let base = Post::of(&query);
        let base = &base;
        let private = convert::account_playlist(&rest.id().0);
        let fetch = move |token: String| self.playlist_page(base, private, token);
        follow_rest(rest, fetch, &mut each).await
    }

    pub async fn album(&self, id: &AlbumId) -> Result<Album, ApiError> {
        let query = GetAlbumQuery::new(AlbumID::from_raw(id.0.as_str()));
        convert::album(&self.raw(&query).await?, id)
    }

    pub async fn artist(&self, id: &ArtistId) -> Result<Artist, ApiError> {
        let query = GetArtistQuery::new(ArtistChannelID::from_raw(id.0.as_str()));
        convert::artist(&self.raw(&query).await?)
    }

    /// An artist's discography from `Artist::albums_all` or `singles_all`, or one of its
    /// chips or sort orders (`Releases::chips`, `sorts`): every release, read as the
    /// first page and its grid continuations one after another, at most `RELEASE_PAGES`
    /// and `MAX_RELEASES`. Read-only; signed in or not.
    pub async fn artist_releases(&self, at: &BrowseRef) -> Result<Releases, ApiError> {
        let query = Browse {
            id: &at.id,
            params: at.params.as_deref(),
            country: None,
        };
        let base = Post::of(&query);
        let base = &base;
        follow_releases(self.raw_post(base.clone()).await?, |token| {
            self.raw_post(base.next(token))
        })
        .await
    }

    /// The first batch of the watch playlist ("radio") for `seed`.
    pub async fn radio(&self, seed: &TrackId) -> Result<Vec<Track>, ApiError> {
        Ok(self.radio_page(seed).await?.tracks)
    }

    pub async fn radio_page(&self, seed: &TrackId) -> Result<RadioPage, ApiError> {
        let query = GetWatchPlaylistQuery::new_from_video_id(VideoID::from_raw(seed.0.as_str()));
        convert::radio_page(&self.raw(&query).await?)
    }

    pub async fn tune_radio(
        &self,
        choice: &RadioChoice,
        token: Option<String>,
    ) -> Result<RadioPage, ApiError> {
        convert::radio_page(&self.raw_post(Post::radio(choice, token)).await?)
    }

    /// One track by its id, for a pasted link: the same watch-playlist request as `radio`,
    /// once, keeping only the seed. `None` when the id doesn't play. Read-only.
    pub async fn track(&self, id: &TrackId) -> Result<Option<Track>, ApiError> {
        let query = GetWatchPlaylistQuery::new_from_video_id(VideoID::from_raw(id.0.as_str()));
        convert::seed_track(&self.raw(&query).await?, id)
    }

    /// The track's own lyrics from its Lyrics tab: the watch-next request for the tab's
    /// browse id, then the tab's page as the mobile app gets it (`mobile_browse`), for timed
    /// lines. Most songs have none; then, or if that request fails, the page as the web
    /// gets it, for the plain text with its verse breaks (the mobile page's untimed lines
    /// have none). One request when the track has no lyrics, three at most. Read-only.
    pub async fn lyrics(&self, id: &TrackId) -> Result<Option<SongLyrics>, ApiError> {
        let Some(browse_id) = self.lyrics_browse_id(id).await? else {
            return Ok(None);
        };
        let public = self.public_http();
        let timed = mobile_browse(&public, MOBILE_BROWSE_URL, &browse_id)
            .await
            .and_then(|raw| convert::timed_lyrics(&raw));
        if let Ok(Some(timed)) = timed {
            return Ok(Some(SongLyrics::Timed(timed)));
        }
        let page = GetLyricsQuery::new(LyricsID::from_raw(browse_id));
        Ok(convert::lyrics(&self.raw(&page).await?)?.map(SongLyrics::Plain))
    }

    /// The Lyrics tab's page as the mobile app gets it, raw (`mobile_browse`), after the
    /// watch-next request for its browse id. `None` when the track has no lyrics. For
    /// recording the fixture. Read-only.
    pub async fn timed_lyrics_raw(&self, id: &TrackId) -> Result<Option<String>, ApiError> {
        let Some(browse_id) = self.lyrics_browse_id(id).await? else {
            return Ok(None);
        };
        let public = self.public_http();
        mobile_browse(&public, MOBILE_BROWSE_URL, &browse_id)
            .await
            .map(Some)
    }

    /// The browse id of the track's Lyrics tab, from the watch-next request; `None` when the
    /// track has no lyrics.
    async fn lyrics_browse_id(&self, id: &TrackId) -> Result<Option<String>, ApiError> {
        let next = GetLyricsIDQuery::new(VideoID::from_raw(id.0.as_str()));
        convert::lyrics_browse_id(&self.raw(&next).await?)
    }

    pub async fn rate(&self, id: &TrackId, s: LikeStatus) -> Result<(), ApiError> {
        let rating = match s {
            LikeStatus::Like => YtLike::Liked,
            LikeStatus::Dislike => YtLike::Disliked,
            LikeStatus::Indifferent => YtLike::Indifferent,
        };
        let query = RateSongQuery::new(VideoID::from_raw(id.0.as_str()), rating);
        self.write(query).await
    }

    /// Adds `ids` to one of the account's own playlists, all in one write. The service adds
    /// none when the playlist has one of them already (`Added::There`), its default.
    pub async fn add_to_playlist(
        &self,
        p: &PlaylistId,
        ids: &[TrackId],
    ) -> Result<Added, ApiError> {
        self.add(p, ids, DuplicateHandlingMode::ReturnError).await
    }

    /// The same, with songs that the playlist has already, or that come more than once in
    /// `ids`: each lands once for every time it is given. Returns how many entries came.
    pub async fn append_to_playlist(
        &self,
        p: &PlaylistId,
        ids: &[TrackId],
    ) -> Result<usize, ApiError> {
        match self.add(p, ids, DuplicateHandlingMode::Unhandled).await? {
            Added::Entries(entries) => Ok(entries.len()),
            Added::There => Err(ApiError::edit_refused("add", "duplicates")),
        }
    }

    async fn add(
        &self,
        p: &PlaylistId,
        ids: &[TrackId],
        doubles: DuplicateHandlingMode,
    ) -> Result<Added, ApiError> {
        if ids.is_empty() {
            return Ok(Added::Entries(Vec::new()));
        }
        let query = AddPlaylistItemsQuery::new_from_videos(
            PlaylistID::from_raw(convert::bare_playlist_id(&p.0)),
            ids.iter().map(|t| VideoID::from_raw(t.0.as_str())),
            doubles,
        );
        let raw = self.send_once(&query).await?;
        self.write_result(convert::added(&raw)).await
    }

    /// Creates a playlist called `title` with `tracks` in it, in their order (none makes an
    /// empty one), seen by whom `privacy` says, and returns its id. One write, with the songs
    /// in it: the service's create request takes them.
    pub async fn create_playlist(
        &self,
        title: &str,
        tracks: &[TrackId],
        privacy: PlaylistPrivacy,
    ) -> Result<PlaylistId, ApiError> {
        let status = match privacy {
            PlaylistPrivacy::Private => PrivacyStatus::Private,
            PlaylistPrivacy::Unlisted => PrivacyStatus::Unlisted,
            PlaylistPrivacy::Public => PrivacyStatus::Public,
        };
        let query = CreatePlaylistQuery::new(title, None, status);
        let id = if tracks.is_empty() {
            self.write(query).await
        } else {
            let videos = tracks.iter().map(|t| VideoID::from_raw(t.0.as_str()));
            self.write(query.with_video_ids(videos)).await
        }?;
        Ok(PlaylistId(id.get_raw().to_string()))
    }

    /// Moves songs within one of the account's own playlists (`Playlist::editable`): each
    /// of `moves` in turn, all in one write. Nothing is sent for none. The service says
    /// whether it took them; a refusal is a `Parse` error.
    pub async fn move_in_playlist(
        &self,
        p: &PlaylistId,
        moves: &[PlaylistMove],
    ) -> Result<(), ApiError> {
        if moves.is_empty() {
            return Ok(());
        }
        let query = MoveInPlaylist {
            playlist: convert::bare_playlist_id(&p.0),
            moves,
        };
        self.edit_playlist(&query, "move").await.map(drop)
    }

    /// Removes songs from one of the account's own playlists (`Playlist::editable`): all of
    /// `items` in one write. Nothing is sent for none (an empty answer). The service says
    /// whether it took them; a refusal is a `Parse` error. Returns its answer as it came,
    /// for recording a fixture.
    pub async fn remove_from_playlist(
        &self,
        p: &PlaylistId,
        items: &[PlaylistRemove],
    ) -> Result<String, ApiError> {
        if items.is_empty() {
            return Ok(String::new());
        }
        let query = RemoveFromPlaylist {
            playlist: convert::bare_playlist_id(&p.0),
            items,
        };
        self.edit_playlist(&query, "remove").await
    }

    /// Sends a `browse/edit_playlist` write once, as the other writes are (no
    /// refresh-and-again, `raw_account`): the answer as it came, once the service took it.
    async fn edit_playlist(&self, query: &impl PostQuery, what: &str) -> Result<String, ApiError> {
        let raw = self.send_once(query).await?;
        self.write_result(convert::edit_outcome(&raw, what)).await?;
        Ok(raw)
    }

    async fn send_once(&self, query: &impl PostQuery) -> Result<String, ApiError> {
        self.account()?
            .0
            .raw_json_query::<Post>(&Post::of(query))
            .await
            .map_err(map_error)
            .and_then(sized)
    }

    /// The current name and ownership at confirmation. One signed-in request,
    /// without following continuations or retrying a refused read.
    pub async fn playlist_head(&self, id: &PlaylistId) -> Result<PlaylistSummary, ApiError> {
        let raw = self.send_once(&playlist_query(id)).await?;
        convert::playlist_head(&raw, id)
    }

    /// Renames one of the account's own playlists. One write.
    pub async fn rename_playlist(&self, p: &PlaylistId, title: &str) -> Result<(), ApiError> {
        let query = EditPlaylistQuery::new_title(
            PlaylistID::from_raw(convert::bare_playlist_id(&p.0)),
            title,
        );
        match self.write(query).await? {
            ApiOutcome::Success => Ok(()),
            ApiOutcome::Failure => Err(ApiError::Parse("the rename was refused".into())),
        }
    }

    /// Deletes one of the account's own playlists. One write; it can't be undone.
    pub async fn delete_playlist(&self, p: &PlaylistId) -> Result<(), ApiError> {
        let query = DeletePlaylistQuery::new(PlaylistID::from_raw(convert::bare_playlist_id(&p.0)));
        self.write(query).await
    }

    /// Removes someone else's playlist from the library (YouTube Music's "Remove playlist
    /// from library": the playlist's rating back to indifferent). One write.
    pub async fn remove_playlist_from_library(&self, p: &PlaylistId) -> Result<(), ApiError> {
        let query = RatePlaylistQuery::new(
            PlaylistID::from_raw(convert::saved_playlist_id(&p.0)),
            YtLike::Indifferent,
        );
        self.write(query).await
    }

    /// Saves someone else's playlist, or an album by its audio playlist (`Album::playlist`), to
    /// the library: the list's rating to like, as the page's save toggle sends it. One write;
    /// `remove_playlist_from_library` undoes it.
    pub async fn save_playlist_to_library(&self, p: &PlaylistId) -> Result<(), ApiError> {
        let query = RatePlaylistQuery::new(
            PlaylistID::from_raw(convert::saved_playlist_id(&p.0)),
            YtLike::Liked,
        );
        self.write(query).await
    }

    /// Saves a song to the library, or removes it, with the token its row gave for that
    /// (`LibraryToggle::token`). One write; the service says whether it took it, and a
    /// refusal is a `Parse` error. (ytmapi-rs notes it may not work for brand accounts.)
    pub async fn song_library(&self, token: &str) -> Result<(), ApiError> {
        // The request is the same for either: the token itself says save or remove.
        let query = EditSongLibraryStatusQuery::new_from_add_to_library_feedback_tokens([
            FeedbackTokenAddToLibrary::from_raw(token),
        ]);
        let outcomes = self.write(query).await?;
        match outcomes.as_slice() {
            [ApiOutcome::Success] => Ok(()),
            _ => Err(ApiError::Parse("the library change was refused".into())),
        }
    }

    /// Subscribes to the artist's `channel` (`Artist::subscribe_to`), or unsubscribes. One
    /// write; the service's answer has to say it took it.
    pub async fn subscribe(&self, channel: &ArtistId, on: bool) -> Result<(), ApiError> {
        let id = ArtistChannelID::from_raw(channel.0.as_str());
        if on {
            self.write(SubscribeArtistQuery::new(id)).await
        } else {
            self.write(UnsubscribeArtistsQuery::new([id])).await
        }
    }

    /// The first batch of a playlist's radio: songs like the playlist's.
    pub async fn playlist_radio(&self, p: &PlaylistId) -> Result<Vec<Track>, ApiError> {
        Ok(self.playlist_radio_page(p).await?.tracks)
    }

    pub async fn playlist_radio_page(&self, p: &PlaylistId) -> Result<RadioPage, ApiError> {
        if convert::podcast_playlist(&p.0) {
            return Ok(RadioPage::default());
        }
        let query = GetWatchPlaylistQuery::new_from_playlist_id(PlaylistID::from_raw(
            convert::playlist_radio_id(&p.0),
        ));
        convert::radio_page(&self.raw(&query).await?)
    }

    /// The Home feed's first page, and the token for its first continuation (`home_more`).
    /// One request; use this when the first shelves should show before the second page arrives.
    pub async fn home_first(&self) -> Result<HomeFeed, ApiError> {
        // A signed-out reply was already checked (`read_account`): it ends the session only
        // when the account check says signed out, and otherwise still carries the catalogue.
        let first = convert::feed_page(&self.raw(&HomeQuery).await?);
        Ok(HomeFeed {
            shelves: first.items?,
            more: first.token,
        })
    }

    /// The Home feed: the first page and at most one continuation page, and the token of
    /// the page after them (`home_more`). Parsed from raw JSON: ytmapi-rs 0.3.3 has no Home
    /// query. A continuation that fails (network or shape) leaves the first page's shelves.
    pub async fn home(&self) -> Result<HomeFeed, ApiError> {
        // Each page is parsed once, the first before the next is asked for.
        let mut feed = self.home_first().await?;
        if let Some(token) = feed.more.clone()
            && let Ok(page) = self.raw_post(Post::of(&HomeQuery).next(token)).await
        {
            feed.more_from(convert::feed_page(&page));
        }
        Ok(feed)
    }

    /// The next page of the Home feed, from `HomeFeed::more`: one request. Home asks for it
    /// as the user scrolls near the end.
    pub async fn home_more(&self, token: &str) -> Result<HomeFeed, ApiError> {
        let query = Post::of(&HomeQuery).next(token.to_string());
        convert::home_more(&self.raw_post(query).await?)
    }

    /// Explore's new releases: albums and singles, then music videos. One request.
    pub async fn new_releases(&self) -> Result<Vec<HomeShelf>, ApiError> {
        convert::new_releases(&self.browse_raw("FEmusic_new_releases", None, None).await?)
    }

    /// Explore's charts for `country` (a code from `Charts::countries`), or for the
    /// account's country. One request.
    pub async fn charts(&self, country: Option<&str>) -> Result<Charts, ApiError> {
        convert::charts(&self.browse_raw("FEmusic_charts", None, country).await?)
    }

    /// Explore's moods and genres. One request.
    pub async fn moods(&self) -> Result<Vec<MoodSection>, ApiError> {
        convert::moods(
            &self
                .browse_raw("FEmusic_moods_and_genres", None, None)
                .await?,
        )
    }

    /// A mood or genre's curated playlists, from its `Mood::params`. One request.
    pub async fn mood_playlists(&self, params: &str) -> Result<MoodPage, ApiError> {
        let raw = self
            .browse_raw("FEmusic_moods_and_genres_category", Some(params), None)
            .await?;
        convert::mood_playlists(&raw)
    }

    /// The listening history, newest day first: the first page (about 200 plays across
    /// devices). One request; signed out, `AuthExpired`; a guest's, `SignInRequired`.
    pub async fn history(&self) -> Result<Vec<HistoryDay>, ApiError> {
        // History can also ask for sign-in with just a message and no tracking flag: a
        // refusal too, renewed, retried and checked as one.
        let browse = Browse {
            id: "FEmusic_history",
            params: None,
            country: None,
        };
        let raw = self
            .read_account(
                &Post::of(&browse),
                Need::Account,
                page::PAGE_URL,
                check::SWITCHER,
                history_denied,
            )
            .await?;
        convert::history(&raw)
    }

    /// The signed-in account's name, handle and photo, from the account menu.
    /// ytmapi-rs 0.3.3 has no account query; this is the request ytmusicapi's
    /// `get_account_info` sends. Read-only.
    pub async fn account_info(&self) -> Result<AccountInfo, ApiError> {
        convert::account_info(&self.account_menu_raw().await?)
    }

    /// Every identity the account switcher lists (the Google accounts signed in to the
    /// cookie jar and their brand accounts), with the explicit identity or the switcher's
    /// suggestion marked `active`. The request YouTube Music's own "Switch account" sends.
    /// Read-only. Boxed (`raw_post`).
    #[inline(never)]
    pub fn accounts(&self) -> Boxed<'_, Vec<AccountIdentity>> {
        Box::pin(async move { convert::accounts(&self.switcher().await?, &self.identity) })
    }

    /// The account this client writes to, the same after every sign-in to it: the id that the
    /// service has for it, and the brand account's. Read-only. Personal data: it's only to be
    /// compared, or kept as a hash.
    #[inline(never)]
    pub fn whose(&self) -> Boxed<'_, String> {
        Box::pin(async move { convert::whose(&self.switcher().await?, &self.identity) })
    }

    async fn switcher(&self) -> Result<String, ApiError> {
        self.read_account(
            &query::SWITCHER,
            Need::Account,
            page::PAGE_URL,
            check::MENU,
            http::denied,
        )
        .await
    }

    /// The account menu's raw JSON, for recording the fixture. It holds the
    /// account's personal data: scrub it before it's stored anywhere.
    pub async fn account_menu_raw(&self) -> Result<String, ApiError> {
        self.account_read(&Post::of(&AccountMenuQuery)).await
    }

    /// One `browse` page as raw JSON: `id` (`FEmusic_charts`, …), with the page's `params`
    /// (a mood's playlists) and the charts' `country`, when given. For recording fixtures:
    /// the history is personal data, so scrub it before it's stored anywhere.
    pub async fn browse_raw(
        &self,
        id: &str,
        params: Option<&str>,
        country: Option<&str>,
    ) -> Result<String, ApiError> {
        self.raw(&Browse {
            id,
            params,
            country,
        })
        .await
    }

    /// A catalogue request, signed in or not: `query` as a `Post`, sent by `raw_post`.
    /// The bounds keep account-only queries out.
    fn raw<'a, Q>(
        &'a self,
        query: &'a Q,
    ) -> impl Future<Output = Result<String, ApiError>> + Send + 'a
    where
        Q: Query<BrowserToken> + Query<GuestToken> + PostQuery,
    {
        self.raw_post(Post::of(query))
    }

    /// A catalogue request, signed in or not. A guest is never told its session ended: a
    /// 401/403 to a visitor asks for an account.
    ///
    /// Boxed here, as `account_post`, `refresh` and `accounts` are: a future is compiled
    /// in each crate that polls it, and the app and the controller crate both reach these.
    #[inline(never)]
    fn raw_post<'a>(&'a self, query: Post<'a>) -> Boxed<'a, String> {
        Box::pin(async move {
            match &self.session {
                Session::Account { .. } => self.account_post(&query).await,
                Session::Guest(guest) => Self::guest_client(guest)
                    .raw_json_query::<Post>(&query)
                    .await
                    .map_err(|e| guest_error(map_error(e)))
                    .and_then(sized)
                    .and_then(guest_reply),
            }
        })
    }

    /// A signed-in read that YouTube Music can serve with the catalogue alone.
    async fn raw_account<Q: Query<BrowserToken>>(&self, query: &Q) -> Result<String, ApiError> {
        self.read_account(
            query,
            Need::Catalogue,
            page::PAGE_URL,
            check::SWITCHER,
            http::denied,
        )
        .await
    }

    /// A signed-in read: sent, and on a refusal (`denied`: `http::denied`, or a page the
    /// read knows asks to sign in) sent once more after the
    /// music page renewed the session, or after a resumed session's version was refused
    /// (`refresh`). A second refusal is checked with `check`, another account request: a
    /// signed-out session is `AuthExpired`; a signed-in one makes an account read (`need`)
    /// a refused request, and hands a catalogue read a signed-out reply, as before any
    /// check. A 401/403 error answer (`http::rejected`) carries no catalogue: while the
    /// check passes or is unclear, it's a refused request, never `AuthExpired`.
    async fn read_account<Q: Query<BrowserToken>>(
        &self,
        query: &Q,
        need: Need,
        page_url: &str,
        check: Check<'_>,
        denied: fn(&str) -> bool,
    ) -> Result<String, ApiError> {
        let (client, token) = self.account()?;
        let raw = client
            .raw_json_query::<Q>(query)
            .await
            .map_err(map_error)
            .and_then(sized)?;
        if denied(&raw) {
            // A sign-out sent to a consent page can't renew; the check still tells.
            if let Err(e) = self.renew(page_url).await {
                return Err(match self.check_account(check).await {
                    Some(Evidence::SignedOut) => ApiError::AuthExpired,
                    Some(Evidence::Consent) => ApiError::ConsentRequired,
                    Some(Evidence::SignedIn) if e != ApiError::ConsentRequired => refusal(),
                    _ => e,
                });
            }
        } else if !(self.is_resumed() && refused(&raw))
            || !matches!(self.refresh().await, Ok(Some(fresh)) if fresh != token.client_version())
        {
            return Ok(raw);
        }
        let raw = self
            .account()?
            .0
            .raw_json_query::<Q>(query)
            .await
            .map_err(map_error)
            .and_then(sized)?;
        if !denied(&raw) {
            return Ok(raw);
        }
        match (self.check_account(check).await, need) {
            (Some(Evidence::SignedOut), _) => Err(ApiError::AuthExpired),
            (Some(Evidence::Consent), _) => Err(ApiError::ConsentRequired),
            (_, Need::Catalogue) if !http::rejected(&raw) => Ok(raw),
            (Some(Evidence::SignedIn), _) => Err(refusal()),
            // Not the check's usual answer: the session stays, and so does the read's error.
            (None, _) => Err(ApiError::Network(format!(
                "the read was refused ({})",
                http::refusal_reason(&raw)
            ))),
        }
    }

    /// A write, sent once (it may have taken effect): a refusal is checked (`write_result`).
    async fn write<Q: Query<BrowserToken>>(&self, query: Q) -> Result<Q::Output, ApiError> {
        self.write_to(query, page::PAGE_URL, check::SWITCHER).await
    }

    async fn write_to<Q: Query<BrowserToken>>(
        &self,
        query: Q,
        page_url: &str,
        check: Check<'_>,
    ) -> Result<Q::Output, ApiError> {
        match self.account()?.0.query(query).await.map_err(map_error) {
            Err(ApiError::AuthExpired) => Err(self.refused_write(page_url, check).await),
            result => result,
        }
    }

    /// A write's answer (`write`).
    async fn write_result<T>(&self, result: Result<T, ApiError>) -> Result<T, ApiError> {
        match result {
            Err(ApiError::AuthExpired) => {
                Err(self.refused_write(page::PAGE_URL, check::SWITCHER).await)
            }
            result => result,
        }
    }

    /// A write's `AuthExpired`, renewed and checked as a read's second refusal is: only a
    /// signed-out session stays `AuthExpired`. The write is never repeated. Boxed, so one
    /// copy serves every write's answer type.
    #[inline(never)]
    fn refused_write<'a>(
        &'a self,
        page_url: &'a str,
        check: Check<'a>,
    ) -> Pin<Box<dyn Future<Output = ApiError> + Send + 'a>> {
        Box::pin(async move {
            // Renewal can change the sign-in advice, never the outcome of this write.
            let renewal = self.renew(page_url).await;
            match self.check_account(check).await {
                Some(Evidence::SignedOut) => ApiError::AuthExpired,
                Some(Evidence::Consent) => ApiError::ConsentRequired,
                _ if renewal == Err(ApiError::ConsentRequired) => ApiError::ConsentRequired,
                _ => refusal(),
            }
        })
    }

    /// An account read for library pages, Liked songs and the like: refused while the
    /// account still checks out is a refused request, never a signed-out page's
    /// `AuthExpired`. Boxed (`raw_post`).
    #[inline(never)]
    fn account_read<'a>(&'a self, query: &'a Post<'_>) -> Boxed<'a, String> {
        Box::pin(self.read_account(
            query,
            Need::Account,
            page::PAGE_URL,
            check::SWITCHER,
            http::denied,
        ))
    }

    /// `raw_account` for a `Post`, which most account requests are. Boxed (`raw_post`).
    #[inline(never)]
    fn account_post<'a>(&'a self, query: &'a Post<'_>) -> Boxed<'a, String> {
        Box::pin(self.raw_account(query))
    }

    /// A resumed session (`resume`), refreshed or not.
    fn is_resumed(&self) -> bool {
        matches!(
            &self.session,
            Session::Account {
                refresh: Some(_),
                ..
            }
        )
    }

    /// The signed-in client and its token (a resumed session's fresh ones once they're in),
    /// rebuilt whenever the network route changes; or `SignInRequired`.
    fn account(&self) -> Result<(ytmapi_rs::YtMusic<BrowserToken>, BrowserToken), ApiError> {
        let (inner, _, token) = self.account_snapshot()?;
        Ok((inner, token))
    }

    /// The signed-in client, its HTTP client, and its token (a resumed session's fresh ones
    /// once they're in), rebuilt whenever the network route changes; or `SignInRequired`.
    fn account_snapshot(
        &self,
    ) -> Result<
        (
            ytmapi_rs::YtMusic<BrowserToken>,
            reqwest::Client,
            BrowserToken,
        ),
        ApiError,
    > {
        let Session::Account { state, cookies, .. } = &self.session else {
            return Err(ApiError::SignInRequired);
        };
        let mut guard = state.lock().unwrap_or_else(PoisonError::into_inner);
        let route = featherplay_proxy::route();
        let header = cookies.header();
        if guard.route != route || !Arc::ptr_eq(&guard.header, &header) {
            if guard.route != route {
                match http_client(&self.identity) {
                    Ok(http) => guard.http = http,
                    Err(e) => log::warn!("ytm: account client wasn't rebuilt: {e}"),
                }
                guard.route = route;
            }
            let version = guard.token.client_version().into_owned();
            guard.update(header, &version)?;
        }
        Ok((guard.inner.clone(), guard.http.clone(), guard.token.clone()))
    }

    /// Revisit the music site with the latest header: its renewals go into the shared
    /// header (`page::sign_in`), even if the version hasn't changed.
    async fn renew(&self, url: &str) -> Result<String, ApiError> {
        let Session::Account { state, cookies, .. } = &self.session else {
            return Err(ApiError::SignInRequired);
        };
        let (_, http, _) = self.account_snapshot()?;
        let version = page::sign_in(&http, url, cookies).await?;
        state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .update(cookies.header(), &version)?;
        Ok(version)
    }

    /// A library list (a grid, or the artists' shelf): the first page, then its continuations
    /// one after another, at most `MAX_PAGES`, each read by `read` (its raw JSON and its
    /// index) as it comes. Our own paging: ytmapi-rs's stream finds the next token with its
    /// typed parser, so a row it can't read silently ended the list there. A signed-out first
    /// page is `AuthExpired` and nothing more is fetched; a later page that fails or doesn't
    /// read ends the list with the rows so far (`so_far`).
    async fn library_pages<T>(
        &self,
        base: Post<'_>,
        read: fn(&str, usize) -> convert::Page<Vec<T>>,
    ) -> Result<LibraryRead<Vec<T>>, ApiError> {
        let first = read(&self.account_read(&base).await?, 0);
        if first.logged_in == Some(false) {
            return Err(ApiError::AuthExpired);
        }
        let mut items = first.items?;
        let mut token = first.token;
        let mut pages = 1;
        while let Some(t) = token.take() {
            if pages >= MAX_PAGES {
                capped("a library list", items.len());
                return Ok(LibraryRead::partial(items));
            }
            let page = match self.account_read(&base.next(t)).await {
                Ok(raw) => read(&raw, pages),
                Err(e) => return so_far(items, pages, e, "a library list"),
            };
            if page.logged_in == Some(false) {
                return Err(ApiError::AuthExpired);
            }
            pages += 1;
            match page.items {
                Ok(more) => items.extend(more),
                Err(e) => return so_far(items, pages - 1, e, "a library list"),
            }
            token = page.token;
        }
        Ok(LibraryRead::complete(items))
    }
}

/// A continuation page of a long list failed after `pages` pages: the rows so far stand
/// rather than none (the log says the list is cut), unless the session expired.
fn so_far<T>(
    items: Vec<T>,
    pages: usize,
    e: ApiError,
    what: &str,
) -> Result<LibraryRead<Vec<T>>, ApiError> {
    if matches!(e, ApiError::AuthExpired) {
        return Err(e);
    }
    log::warn!(
        "ytm: page {} of {what} failed ({e}); showing the first {} rows",
        pages + 1,
        items.len()
    );
    Ok(LibraryRead {
        error: Some(e),
        ..LibraryRead::partial(items)
    })
}

/// A list longer than `MAX_PAGES` pages: said in the log, as it's cut there.
fn capped(what: &str, rows: usize) {
    log::warn!("ytm: {what} has more than {MAX_PAGES} pages; showing the first {rows} rows");
}

/// The request for a playlist's first page; its continuations are asked with the same.
fn playlist_query(id: &PlaylistId) -> GetPlaylistTracksQuery<'static> {
    GetPlaylistTracksQuery::new(PlaylistID::from_raw(convert::browse_playlist_id(&id.0)))
}

/// A discography from its `first` page, then each next page `fetch` gets by its token,
/// to the end of the grid, `RELEASE_PAGES`, `MAX_RELEASES`, or a page that adds nothing new.
async fn follow_releases<F, Fut>(first: String, mut fetch: F) -> Result<Releases, ApiError>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<String, ApiError>>,
{
    let (mut releases, mut token) = convert::releases_page(&first)?;
    let mut pages = 1;
    while let Some(t) = token.take()
        && pages < RELEASE_PAGES
        && releases.items.len() < MAX_RELEASES
    {
        let (page, next) = convert::releases_page(&fetch(t).await?)?;
        pages += 1;
        let before = releases.items.len();
        for r in page.items {
            if !releases.items.iter().any(|o| o.album.id == r.album.id) {
                releases.items.push(r);
            }
        }
        if releases.items.len() > before {
            token = next;
        }
    }
    releases.items.truncate(MAX_RELEASES);
    Ok(releases)
}

/// Follows a playlist from its `first` page and where the list goes on after it (`rest`):
/// hands `first` to `each`, then the pages after as `follow_rest` does. Returns how many
/// pages were read.
async fn follow_playlist<F, Fut>(
    first: Playlist,
    rest: Option<PlaylistRest>,
    fetch: F,
    each: &mut impl FnMut(PlaylistPart) -> ControlFlow<()>,
) -> Result<usize, ApiError>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<String, ApiError>>,
{
    if each(PlaylistPart::First(Box::new(first))).is_break() {
        return Ok(1);
    }
    match rest {
        Some(rest) => follow_rest(rest, fetch, each).await,
        None => Ok(1),
    }
}

/// Asks `fetch` for each page after `rest` by its token and hands its songs to `each`, to
/// the end of the list, `MAX_PAGES`, or until `each` breaks. Returns how many pages were
/// read, the first included.
async fn follow_rest<F, Fut>(
    mut rest: PlaylistRest,
    mut fetch: F,
    each: &mut impl FnMut(PlaylistPart) -> ControlFlow<()>,
) -> Result<usize, ApiError>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<String, ApiError>>,
{
    while rest.pages() < MAX_PAGES {
        let page = fetch(rest.token().to_string()).await?;
        let pages = rest.pages() + 1;
        let (rows, next) = rest.read(&page)?;
        if each(PlaylistPart::More {
            tracks: rows.tracks,
            entries: rows.entries,
            added: rows.added,
            gone: rows.gone,
            gone_at: rows.gone_at,
        })
        .is_break()
        {
            return Ok(pages);
        }
        match next {
            Some(next) => rest = next,
            None => return Ok(pages),
        }
    }
    Ok(rest.pages())
}

#[cfg(test)]
mod paging_tests {
    use super::*;

    #[test]
    fn a_failed_later_page_keeps_the_rows_so_far_unless_signed_out() {
        let rows = vec![1, 2, 3];
        let net = ApiError::Network("reset".into());
        let read = so_far(rows.clone(), 1, net, "x").unwrap();
        assert_eq!(read.rows, rows);
        assert!(!read.complete);
        let consent = so_far(rows.clone(), 1, ApiError::ConsentRequired, "x").unwrap();
        assert_eq!(consent.rows, rows);
        assert!(!consent.complete);
        assert_eq!(consent.error, Some(ApiError::ConsentRequired));
        assert_ne!(consent.error, read.error);
        assert!(matches!(
            so_far(rows, 1, ApiError::AuthExpired, "x"),
            Err(ApiError::AuthExpired)
        ));
    }
}
