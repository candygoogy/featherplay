//! `--fixtures`: data from the recorded, scrubbed API responses in
//! `crates/ytm/tests/fixtures`, parsed by the same `featherplay_ytm::convert` code as live
//! data, and covers from `$FEATHERPLAY_HOME/design-covers` (downloaded once for the design
//! mockups, named by the SHA-1 of their URL). No network, no sign-in.
//!
//! There's one recording per kind, so every album id opens the same album, and so on.
//! The sidebar's playlists are the searched ones (there's no library recording).
//!
//! Only a few fixture thumbnails have a design cover (none on Home). For measuring with art
//! everywhere, `FEATHERPLAY_FIXTURE_COVERS` names a folder of images: every URL without a
//! design cover then gets one of them, picked by the URL's hash (`tests/smoothness.rs`).

use std::collections::HashMap;
use std::fmt;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use featherplay_core::model::{AlbumId, PlaylistId, Track, TrackId};
use featherplay_core::sync::LockExt;
use featherplay_ytm::{
    AccountIdentity, AccountInfo, Added, Album, AlbumSummary, ApiError, Artist, ArtistSummary,
    Charts, EntryId, HistoryDay, HomeFeed, HomeShelf, Identity, MoodPage, MoodSection, Playlist,
    PlaylistChange, PlaylistDetails, PlaylistPart, PlaylistRemove, PlaylistRest, PlaylistSummary,
    Release, Releases, SearchFilter, SearchResults, SearchSuggestions, convert,
};
use serde_json::Value;
use sha1::{Digest, Sha1};

mod demo;

use demo::Demo;

/// The id the recorded album was fetched with.
const ALBUM_ID: &str = "MPREb_dMHztPsrDgN";

/// The library's own playlist (`library_playlists`): the playlist recording, editable.
const OWN_PLAYLIST: &str = "fixture";

/// Which data `--fixtures` shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FixtureSet {
    /// The recorded, scrubbed API responses.
    #[default]
    Recorded,
    /// The free-licence demo songs (`crates/controller/fixtures/demo`).
    Demo,
}

impl FixtureSet {
    /// `FEATHERPLAY_FIXTURES`: `demo`, or unset (or `recorded`) for the recordings.
    pub fn from_env() -> Result<FixtureSet, String> {
        Self::parse(std::env::var("FEATHERPLAY_FIXTURES").ok().as_deref())
    }

    pub fn parse(value: Option<&str>) -> Result<FixtureSet, String> {
        match value {
            None | Some("" | "recorded") => Ok(FixtureSet::Recorded),
            Some("demo") => Ok(FixtureSet::Demo),
            Some(other) => Err(format!(
                "FEATHERPLAY_FIXTURES={other:?}: use demo, or leave it unset"
            )),
        }
    }
}

pub struct Fixtures {
    dir: PathBuf,
    /// The demo set, which answers instead of the recordings (but for Explore's charts and
    /// moods).
    demo: Option<Demo>,
    /// Thumbnail URL to a file in the design-covers folder.
    covers: HashMap<String, PathBuf>,
    /// `FEATHERPLAY_FIXTURE_COVERS`: images for every other URL.
    fallback: Vec<PathBuf>,
    /// How often each recording was read: each read stands for a request a live source
    /// would send (`reads`).
    reads: Mutex<HashMap<String, usize>>,
    /// What was added to playlists and is still there, each with an entry of its own.
    added: Mutex<Additions>,
    /// Stretches the liked songs and a playlist's songs as they're read (`lengthened_by`).
    lengthen: Option<fn(&mut Vec<Track>)>,
    /// What the list of liked videos answers (`answer_liked_videos`).
    videos: Mutex<Result<Vec<Track>, ApiError>>,
    /// Override for YouTube Music's Videos search (`answer_music_videos`).
    music_videos: Mutex<Option<Result<Vec<Track>, ApiError>>>,
    /// Override for signed-out YouTube video search (`answer_youtube_videos`).
    youtube_videos: Mutex<Option<Result<Vec<Track>, ApiError>>>,
    head: Mutex<Option<Result<PlaylistSummary, ApiError>>>,
    edits: Mutex<HashMap<String, PlaylistChange>>,
    pub refuse_next_description: Mutex<bool>,
}

#[derive(Default)]
struct Additions {
    failure: Option<ApiError>,
    count: usize,
    there: Vec<(String, PlaylistRemove)>,
}

impl fmt::Debug for Fixtures {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Fixtures({}, {} covers, {} fallback, demo: {})",
            self.dir.display(),
            self.covers.len(),
            self.fallback.len(),
            self.demo.is_some()
        )
    }
}

impl Fixtures {
    /// The set `FEATHERPLAY_FIXTURES` names (`FixtureSet::from_env`).
    pub fn load() -> Result<Fixtures, String> {
        Self::load_set(FixtureSet::from_env()?)
    }

    /// `FEATHERPLAY_FIXTURES_DIR` overrides the recordings' folder (the default is the source
    /// tree's).
    pub fn load_set(set: FixtureSet) -> Result<Fixtures, String> {
        let dir = std::env::var_os("FEATHERPLAY_FIXTURES_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/ytm/tests/fixtures")
            });
        if !dir.join("album.json").is_file() {
            return Err(format!("no fixtures in {}", dir.display()));
        }
        let covers_dir =
            std::env::var_os("FEATHERPLAY_HOME").map(|h| PathBuf::from(h).join("design-covers"));
        let covers = match covers_dir {
            Some(d) if d.is_dir() => index_covers(&dir, &d),
            _ => {
                log!("fixtures: no $FEATHERPLAY_HOME/design-covers, covers stay empty");
                HashMap::new()
            }
        };
        let fallback = std::env::var_os("FEATHERPLAY_FIXTURE_COVERS")
            .map(|d| list_files(Path::new(&d)))
            .unwrap_or_default();
        let demo = match set {
            FixtureSet::Recorded => None,
            FixtureSet::Demo => Some(Demo::load(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/demo"),
            )?),
        };
        Ok(Fixtures {
            dir,
            demo,
            covers,
            fallback,
            reads: Mutex::default(),
            added: Mutex::default(),
            lengthen: None,
            videos: Mutex::new(Ok(Vec::new())),
            music_videos: Mutex::default(),
            youtube_videos: Mutex::default(),
            head: Mutex::default(),
            edits: Mutex::default(),
            refuse_next_description: Mutex::default(),
        })
    }

    /// An error for just the next add, so a retry can reach the service.
    pub fn fail_next_add(&self, error: ApiError) {
        self.added.lock_or_recover().failure = Some(error);
    }

    /// Every song gets an entry that no other one has had. As the service does, it takes none
    /// of them when one was added already.
    pub(crate) fn add(&self, id: &PlaylistId, tracks: &[TrackId]) -> Result<Added, ApiError> {
        let list = convert::bare_playlist_id(&id.0);
        let mut added = self.added.lock_or_recover();
        if let Some(e) = added.failure.take() {
            return Err(e);
        }
        let mut there = added.there.iter().filter(|(of, _)| of == list);
        if there.any(|(_, entry)| tracks.contains(&entry.track)) {
            return Ok(Added::There);
        }
        let entries: Vec<_> = tracks
            .iter()
            .map(|track| {
                added.count += 1;
                PlaylistRemove {
                    entry: EntryId(format!("added-{}", added.count)),
                    track: track.clone(),
                }
            })
            .collect();
        let there = entries.iter().map(|e| (list.to_owned(), e.clone()));
        added.there.extend(there);
        Ok(Added::Entries(entries))
    }

    /// The playlists that have `track`, of what was added.
    pub(crate) fn holding(&self, track: &TrackId) -> Vec<PlaylistId> {
        let added = self.added.lock_or_recover();
        let there = added.there.iter().filter(|(_, e)| e.track == *track);
        let mut lists: Vec<_> = there.map(|(list, _)| PlaylistId(list.clone())).collect();
        lists.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        lists.dedup();
        lists
    }

    pub(crate) fn take_out(&self, id: &PlaylistId, items: &[PlaylistRemove]) {
        let list = convert::bare_playlist_id(&id.0);
        let mut added = self.added.lock_or_recover();
        added
            .there
            .retain(|(of, entry)| of != list || !items.contains(entry));
    }

    /// The songs that were added to this playlist and are still in it.
    pub fn added(&self, id: &PlaylistId) -> Vec<TrackId> {
        let list = convert::bare_playlist_id(&id.0);
        let added = self.added.lock_or_recover();
        let here = added.there.iter().filter(|(of, _)| of == list);
        here.map(|(_, entry)| entry.track.clone()).collect()
    }

    /// Has `lengthen` stretch the liked songs and every playlist's songs as they're read, and
    /// Home's feed three times over: the app's performance harness makes its long lists this way.
    pub fn lengthened_by(mut self, lengthen: fn(&mut Vec<Track>)) -> Fixtures {
        self.lengthen = Some(lengthen);
        self
    }

    fn lengthen(&self, tracks: &mut Vec<Track>) {
        if let Some(lengthen) = self.lengthen {
            lengthen(tracks);
        }
    }

    /// How often recording `name` ("album", "playlist_mix"…) has been read, for tests that
    /// count requests.
    pub fn reads(&self, name: &str) -> usize {
        self.reads.lock_or_recover().get(name).copied().unwrap_or(0)
    }

    /// The cached design cover for a thumbnail URL from the fixtures, or else one of the
    /// `FEATHERPLAY_FIXTURE_COVERS` images; in the demo set, its own cover.
    pub fn cover_file(&self, url: &str) -> Option<PathBuf> {
        if let Some(demo) = &self.demo {
            return demo.cover_file(url);
        }
        if let Some(file) = self.covers.get(url) {
            return Some(file.clone());
        }
        if self.fallback.is_empty() {
            return None;
        }
        let digest = Sha1::digest(url.as_bytes());
        let n = u64::from_le_bytes(digest[..8].try_into().unwrap_or_default());
        let i = (n % self.fallback.len() as u64) as usize;
        self.fallback.get(i).cloned()
    }

    fn raw(&self, name: &str) -> Result<String, ApiError> {
        *self.reads.lock_or_recover().entry(name.into()).or_default() += 1;
        std::fs::read_to_string(self.dir.join(format!("{name}.json")))
            .map_err(|e| ApiError::Parse(format!("fixture {name}: {e}")))
    }

    /// The recording's first page only, with its continuation token to the second page.
    /// Demo and lengthened fixtures return the whole feed at once.
    pub fn home_first(&self) -> Result<HomeFeed, ApiError> {
        if self.demo.is_some() || self.lengthen.is_some() {
            return self.home();
        }
        let pages = self.pages("home")?;
        convert::home_feed(pages.get(..1).unwrap_or(&pages))
    }

    /// The recording is an array of pages: the first one and its continuation, as the feed
    /// starts, then the page after them (a community shelf), for `home_more`.
    pub fn home(&self) -> Result<HomeFeed, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.home());
        }
        let pages = self.pages("home")?;
        let mut feed = convert::home_feed(pages.get(..2).unwrap_or(&pages))?;
        // The harness's long lists: a feed as long as a real one, three times the recording's.
        if self.lengthen.is_some() {
            feed.shelves = [feed.shelves.clone(), feed.shelves.clone(), feed.shelves].concat();
        }
        Ok(feed)
    }

    /// The first page's token gets the recording's second page; any other token gets the
    /// third page, which ends the feed. The demo feed has no more pages.
    pub fn home_more(&self, token: &str) -> Result<HomeFeed, ApiError> {
        if self.demo.is_some() {
            return Ok(HomeFeed::default());
        }
        let pages = self.pages("home")?;
        if pages.len() >= 2 && convert::home_feed(&pages[..1])?.more.as_deref() == Some(token) {
            return convert::home_more(&pages[1]);
        }
        let page = pages
            .get(2)
            .ok_or_else(|| ApiError::Parse("fixture home: no third page".into()))?;
        convert::home_more(page)
    }

    /// A recording that holds several raw pages, as an array.
    fn pages(&self, name: &str) -> Result<Vec<String>, ApiError> {
        let pages: Vec<Value> = serde_json::from_str(&self.raw(name)?)
            .map_err(|e| ApiError::Parse(format!("fixture {name}: {e}")))?;
        Ok(pages.iter().map(Value::to_string).collect())
    }

    /// The service may already have a different name from the one in Library.
    pub fn answer_playlist_head(&self, answer: Result<PlaylistSummary, ApiError>) {
        self.edits.lock_or_recover().clear();
        *self.head.lock_or_recover() = Some(answer);
    }

    pub(crate) fn playlist_head(&self, id: &PlaylistId) -> Result<PlaylistSummary, ApiError> {
        *self
            .reads
            .lock_or_recover()
            .entry("playlist_head".into())
            .or_default() += 1;
        if let Some(answer) = self.head.lock_or_recover().clone() {
            return answer;
        }
        self.library_playlists()?
            .into_iter()
            .find(|row| convert::bare_playlist_id(&row.id.0) == convert::bare_playlist_id(&id.0))
            .ok_or(ApiError::NotFound)
    }

    pub(crate) fn playlist_details(&self, id: &PlaylistId) -> Result<PlaylistDetails, ApiError> {
        let mut summary = self.playlist_head(id)?;
        let changes = self.edits.lock_or_recover();
        let change = changes.get(convert::bare_playlist_id(&id.0));
        if let Some(title) = change.and_then(|c| c.title.as_ref()) {
            summary.title.clone_from(title);
        }
        let description = change
            .and_then(|c| c.description.clone())
            .unwrap_or_default();
        Ok(PlaylistDetails {
            summary,
            description,
            privacy: None,
        })
    }

    pub(crate) fn update_playlist(
        &self,
        id: &PlaylistId,
        change: &PlaylistChange,
    ) -> Result<(), ApiError> {
        *self
            .reads
            .lock_or_recover()
            .entry("update_playlist".into())
            .or_default() += 1;
        let mut edits = self.edits.lock_or_recover();
        let saved = edits
            .entry(convert::bare_playlist_id(&id.0).to_owned())
            .or_default();
        if change.title.is_some() {
            saved.title.clone_from(&change.title);
        }
        if change.description.is_some() {
            if std::mem::take(&mut *self.refuse_next_description.lock_or_recover()) {
                return Err(ApiError::Parse("description refused".into()));
            }
            saved.description.clone_from(&change.description);
        }
        Ok(())
    }

    /// The recorded playlist, standing for one of the account's own, then the searched ones,
    /// saved from others.
    pub fn library_playlists(&self) -> Result<Vec<PlaylistSummary>, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.library_playlists());
        }
        let mut own = self.playlist(&PlaylistId(OWN_PLAYLIST.into()))?.summary;
        own.owned = true;
        let mut out = vec![own];
        for p in self.search(SearchFilter::Playlists)?.playlists {
            if !out.iter().any(|o| o.title == p.title) {
                out.push(p);
            }
        }
        Ok(out)
    }

    /// The recorded channel's show card in a library grid with the two automatic feeds.
    pub fn library_podcasts(&self) -> Result<Vec<PlaylistSummary>, ApiError> {
        convert::library_podcasts(&[self.raw("library_podcasts")?])
    }

    pub fn liked_songs(&self) -> Result<Vec<Track>, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.liked_songs());
        }
        let mut tracks = convert::playlist_tracks(&[self.raw("liked_songs")?])?;
        self.lengthen(&mut tracks);
        Ok(tracks)
    }

    /// The account's liked videos that aren't songs. No recording has any, so there are none
    /// until a test or a picture gives some.
    pub fn answer_liked_videos(&self, answer: Result<Vec<Track>, ApiError>) {
        *self.videos.lock_or_recover() = answer;
    }

    pub(crate) fn liked_videos(&self) -> Result<Playlist, ApiError> {
        let name = "liked_videos".to_owned();
        *self.reads.lock_or_recover().entry(name).or_default() += 1;
        let tracks = self.videos.lock_or_recover().clone()?;
        Ok(Playlist {
            summary: PlaylistSummary {
                id: PlaylistId(convert::LIKED_VIDEOS.into()),
                title: "Liked videos".into(),
                author: None,
                count: None,
                views: None,
                avatar: None,
                thumbnail: None,
                web_only: false,
                owned: false,
            },
            tracks,
            pages: 1,
            show_order: None,
            from_show_card: false,
            missing_shelf: false,
            entries: Vec::new(),
            added: Vec::new(),
            gone: 0,
            gone_at: Vec::new(),
            editable: false,
            privacy: None,
            saved: None,
        })
    }

    /// The recorded album, then the artist's albums and singles.
    pub fn library_albums(&self) -> Result<Vec<AlbumSummary>, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.library_albums());
        }
        let mut out = vec![self.album(&AlbumId(ALBUM_ID.into()))?.summary];
        let artist = self.artist()?;
        out.extend(artist.albums);
        out.extend(artist.singles);
        out.dedup_by(|a, b| a.id == b.id);
        Ok(out)
    }

    /// The recorded library songs.
    pub fn library_songs(&self) -> Result<Vec<Track>, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.liked_songs());
        }
        convert::library_songs(&[self.raw("library_songs")?])
    }

    /// The artist recording's, standing for a subscription (the account recorded has none).
    pub fn library_artists(&self) -> Result<Vec<ArtistSummary>, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.library_artists());
        }
        Ok(vec![self.artist()?.summary])
    }

    /// "LM" opens the liked songs recording, "LL" what was given as liked videos, podcast lists the recorded episodes. The
    /// library's own (`OWN_PLAYLIST`) has its songs' entries and is editable; songs
    /// `lengthened_by` added have no entry.
    pub fn playlist(&self, id: &PlaylistId) -> Result<Playlist, ApiError> {
        if convert::bare_playlist_id(&id.0) == convert::LIKED_VIDEOS {
            return self.liked_videos();
        }
        if let Some(d) = &self.demo
            && id.0 == demo::SHOW
        {
            return Ok(d.show(false));
        }
        if convert::podcast_playlist(&id.0) {
            let name = if convert::account_playlist(&id.0) {
                "podcast_show_vl"
            } else {
                "podcast_show"
            };
            return convert::playlist_first(&self.raw(name)?, id).map(|(page, _)| page);
        }
        if let Some(d) = &self.demo {
            return Ok(d.playlist(id));
        }
        let name = if id.0 == "LM" || id.0 == "VLLM" {
            "liked_songs"
        } else {
            "playlist"
        };
        let raw = self.raw(name)?;
        let own = convert::bare_playlist_id(&id.0) == OWN_PLAYLIST;
        let (mut tracks, mut entries, mut added, gone) = if own {
            let (first, _) = convert::playlist_first(&raw, id)?;
            (first.tracks, first.entries, first.added, first.gone)
        } else {
            let tracks = convert::playlist_tracks(std::slice::from_ref(&raw))?;
            (tracks, Vec::new(), Vec::new(), 0)
        };
        self.lengthen(&mut tracks);
        if own {
            entries.resize(tracks.len(), None);
        }
        if !added.is_empty() {
            added.resize(tracks.len(), None);
        }
        Ok(Playlist {
            summary: convert::playlist_summary(&raw, id)?,
            tracks,
            pages: 1,
            show_order: None,
            from_show_card: false,
            missing_shelf: false,
            entries,
            added,
            gone,
            gone_at: Vec::new(),
            editable: own,
            privacy: None,
            saved: if own {
                None
            } else {
                convert::playlist_saved(&raw)
            },
        })
    }

    /// `playlist`'s first page, and where the list goes on. A mix ("RD…") is the mix
    /// recording, whose three pages are read one at a time as live ones are (`playlist_rest`);
    /// anything else is one page.
    pub fn playlist_first(
        &self,
        id: &PlaylistId,
    ) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
        if self.demo.is_some() && id.0 == demo::SHOW {
            return self.show_sorted(id, false);
        }
        if self.demo.is_some()
            || convert::account_playlist(&id.0)
            || !convert::bare_playlist_id(&id.0).starts_with("RD")
        {
            return Ok((self.playlist(id)?, None));
        }
        let pages = self.pages("playlist_mix")?;
        let first = pages
            .first()
            .ok_or_else(|| ApiError::Parse("fixture playlist_mix: no pages".into()))?;
        convert::playlist_first(first, id)
    }

    pub(crate) fn show_sorted(
        &self,
        id: &PlaylistId,
        oldest: bool,
    ) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
        let Some(d) = self.demo.as_ref().filter(|_| id.0 == demo::SHOW) else {
            return Err(ApiError::NotFound);
        };
        let mut p = d.show(oldest);
        let token = if oldest { "oldest" } else { "latest" };
        let page = serde_json::json!({"contents":{"twoColumnBrowseResultsRenderer":{
            "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[{"musicResponsiveHeaderRenderer":{"title":{"simpleText":"Soundings"}}}]}}}}],
            "secondaryContents":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{"contents":[],"continuations":[{"nextContinuationData":{"continuation":token}}]}}]}}
        }}});
        let (_, rest) = convert::playlist_first(&page.to_string(), id)?;
        p.tracks.truncate(4);
        Ok((p, rest))
    }

    pub(crate) fn show_more(
        &self,
        rest: PlaylistRest,
    ) -> Result<(convert::PageRows, Option<PlaylistRest>), ApiError> {
        let Some(d) = self.demo.as_ref().filter(|_| rest.id().0 == demo::SHOW) else {
            return Err(ApiError::NotFound);
        };
        let mut p = d.show(rest.token() == "oldest");
        let tracks = p.tracks.split_off(4);
        Ok((
            convert::PageRows {
                tracks,
                entries: vec![],
                added: vec![],
                gone: 0,
                gone_at: vec![],
                token: None,
            },
            None,
        ))
    }

    pub(crate) fn episode(&self, id: &TrackId) -> Result<(Track, convert::Notes), ApiError> {
        let p = self.playlist(&PlaylistId(demo::SHOW.into()))?;
        let mut t = p
            .tracks
            .into_iter()
            .find(|t| t.id == *id)
            .ok_or(ApiError::NotFound)?;
        // The episode header names the show. Its list names the channel instead.
        if let Some(show) = t.episode.as_ref().and_then(|e| e.show.as_ref()) {
            t.artists = vec![featherplay_core::model::ArtistRef {
                id: None,
                name: show.title.clone(),
            }];
        }
        // The last demo episode has a page but no description.
        if id.0 == "soundings05" {
            return Ok((t, convert::Notes::default()));
        }
        let mut runs = vec![
            serde_json::json!({"text": "Originally broadcast: *Jun 14, 2024*\nArchive edition by *Harbour Radio* (_North Sea Desk_)\n\n# *Original Description*\n🔔 Follow for weekly dispatches: "}),
            serde_json::json!({"text": "https://example.org/soundings/V4Ijq...", "navigationEndpoint": {"urlEndpoint": {"url": "https://example.org/soundings/V4Ijq987654"}}}),
            serde_json::json!({"text": "\n🎧 Photographs & logbook: "}),
            serde_json::json!({"text": "https://example.com/archive/lightship_01", "navigationEndpoint": {"urlEndpoint": {"url": "https://example.com/archive/lightship_01"}}}),
            serde_json::json!({"text": "\n\n## Field notes\n5 * 3 * 2 nautical miles off the coast, #maritime weather_log @harbour_desk\n* Lantern room recordings by June Hale\nPlain address with underscores: https://example.com/_a_b_"}),
        ];
        if id.0.ends_with("00") {
            runs.push(serde_json::json!({"text": "\n\n"}));
            for (clock, secs, label) in [
                ("0:00", 0u64, " Leaving the harbour\n"),
                ("4:28", 268, " A floating lighthouse\n"),
                ("13:07", 787, " Inside the lantern room\n"),
                ("26:12", 1572, " The last watch\n"),
                ("39:51", 2391, " Back on shore"),
            ] {
                runs.push(serde_json::json!({
                    "text": clock,
                    "navigationEndpoint": {"watchEndpoint": {"videoId": &id.0, "startTimeSeconds": secs}},
                }));
                runs.push(serde_json::json!({"text": label}));
            }
        }
        let raw = serde_json::json!({"contents":{"twoColumnBrowseResultsRenderer":{
            "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[{"musicResponsiveHeaderRenderer":{
                "title":{"simpleText": &t.title},
                "buttons":[{"buttonRenderer":{"navigationEndpoint":{"watchEndpoint":{"videoId": &id.0}}}}],
                "progress":{"musicPlaybackProgressRenderer":{"durationText":{"simpleText":"42:18"}}}
            }}]}}}}],
            "secondaryContents":{"sectionListRenderer":{"contents":[{"musicDescriptionShelfRenderer":{"description":{"runs": runs}}}]}}
        }}})
        .to_string();
        let (_, notes) = convert::episode_page(&raw, id)?;
        Ok((t, notes))
    }

    /// The mix recording's pages after `rest`, each handed to `each`, to the end of its list.
    pub fn playlist_rest(
        &self,
        mut rest: PlaylistRest,
        mut each: impl FnMut(PlaylistPart) -> ControlFlow<()>,
    ) -> Result<usize, ApiError> {
        if rest.id().0 == demo::SHOW {
            let (rows, _) = self.show_more(rest)?;
            let _ = each(PlaylistPart::More {
                tracks: rows.tracks,
                entries: rows.entries,
                added: rows.added,
                gone: 0,
                gone_at: vec![],
            });
            return Ok(2);
        }
        let pages = self.pages("playlist_mix")?;
        while let Some(page) = pages.get(rest.pages()) {
            let read = rest.pages() + 1;
            let (rows, next) = rest.read(page)?;
            let wanted = each(PlaylistPart::More {
                tracks: rows.tracks,
                entries: rows.entries,
                added: rows.added,
                gone: rows.gone,
                gone_at: rows.gone_at,
            })
            .is_continue();
            match next {
                Some(next) if wanted => rest = next,
                _ => return Ok(read),
            }
        }
        Ok(rest.pages())
    }

    pub fn album(&self, id: &AlbumId) -> Result<Album, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.album(id));
        }
        let _ = id;
        convert::album(&self.raw("album")?, &AlbumId(ALBUM_ID.into()))
    }

    pub fn artist(&self) -> Result<Artist, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.artist());
        }
        convert::artist(&self.raw("artist")?)
    }

    /// The recorded discography (the artist recording's albums, with its chips and sort
    /// orders), for any page asked; in the demo, the artist's albums and singles.
    pub fn artist_releases(&self) -> Result<Releases, ApiError> {
        if let Some(d) = &self.demo {
            let artist = d.artist();
            return Ok(Releases {
                items: artist
                    .albums
                    .into_iter()
                    .chain(artist.singles)
                    .map(|album| Release {
                        kind: Some(if album.single { "Single" } else { "Album" }.into()),
                        album,
                    })
                    .collect(),
                ..Releases::default()
            });
        }
        convert::artist_releases(&self.raw("artist_releases")?)
    }

    /// Override what YouTube Music's Videos search answers in tests.
    pub fn answer_music_videos(&self, answer: Option<Result<Vec<Track>, ApiError>>) {
        *self.music_videos.lock_or_recover() = answer;
    }

    /// Override what signed-out YouTube video search answers in tests.
    pub fn answer_youtube_videos(&self, answer: Option<Result<Vec<Track>, ApiError>>) {
        *self.youtube_videos.lock_or_recover() = answer;
    }

    /// Songs, videos and playlists are recorded; albums and artists come from the album and
    /// artist recordings.
    pub fn search(&self, filter: SearchFilter) -> Result<SearchResults, ApiError> {
        if filter == SearchFilter::Videos
            && let Some(answer) = self.music_videos.lock_or_recover().clone()
        {
            *self
                .reads
                .lock_or_recover()
                .entry("search_videos".into())
                .or_default() += 1;
            return Ok(SearchResults {
                songs: answer?,
                ..SearchResults::default()
            });
        }
        if let Some(d) = &self.demo {
            if filter == SearchFilter::Videos {
                *self
                    .reads
                    .lock_or_recover()
                    .entry("search_videos".into())
                    .or_default() += 1;
            }
            return Ok(d.search(filter));
        }
        let read = |name| convert::search_results(&self.raw(name)?, filter);
        let mut out = SearchResults::default();
        match filter {
            SearchFilter::All => return read("search_all"),
            SearchFilter::Songs => return read("search_songs"),
            SearchFilter::Videos => return read("search_videos"),
            SearchFilter::Playlists => return read("search_playlists"),
            SearchFilter::Podcasts => out.podcasts = self.library_podcasts()?,
            SearchFilter::Episodes => {
                out.episodes = self.playlist(&PlaylistId("MPSPPLtest".into()))?.tracks
            }
            SearchFilter::Albums => out.albums = self.library_albums()?,
            SearchFilter::Artists => out.artists = self.library_artists()?,
        }
        Ok(out)
    }

    /// Signed-out YouTube video search (`search_all_videos` fixture or demo uploads).
    pub fn search_youtube_videos(&self) -> Result<Vec<Track>, ApiError> {
        if let Some(answer) = self.youtube_videos.lock_or_recover().clone() {
            *self
                .reads
                .lock_or_recover()
                .entry("search_all_videos".into())
                .or_default() += 1;
            return answer;
        }
        if let Some(d) = &self.demo {
            *self
                .reads
                .lock_or_recover()
                .entry("search_all_videos".into())
                .or_default() += 1;
            return Ok(d.search_youtube_videos());
        }
        convert::search_all_videos(&self.raw("search_all_videos")?)
    }

    /// The recorded suggestions for "daft pu", whatever `query` is; the demo set's are made
    /// up for `query` from its songs.
    pub fn search_suggestions(&self, query: &str) -> Result<SearchSuggestions, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.search_suggestions(query));
        }
        convert::search_suggestions(&self.raw("search_suggestions")?)
    }

    /// The scrubbed account recording (a placeholder name). Its photo URL is a
    /// placeholder too, so the avatar is the artist's picture, or the album cover when
    /// that one wasn't downloaded.
    pub fn account_info(&self) -> Result<AccountInfo, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.account_info());
        }
        let mut info = convert::account_info(&self.raw("account_menu")?)?;
        let artist = self.artist()?.summary.thumbnail;
        let album = self.album(&AlbumId(ALBUM_ID.into()))?.summary.thumbnail;
        info.photo = [artist, album]
            .into_iter()
            .flatten()
            .find(|url| self.cover_file(url).is_some());
        Ok(info)
    }

    /// The scrubbed account switcher (placeholder identities). Its photo URLs are
    /// placeholders, so the photos are the fixtures' covers that were downloaded, or none.
    pub fn accounts(&self) -> Result<Vec<AccountIdentity>, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.accounts());
        }
        let mut list = convert::accounts(&self.raw("account_switcher")?, &Identity::default())?;
        let mut covers = [
            self.artist()?.summary.thumbnail,
            self.album(&AlbumId(ALBUM_ID.into()))?.summary.thumbnail,
        ]
        .into_iter()
        .flatten()
        .filter(|url| self.cover_file(url).is_some());
        for a in &mut list {
            a.photo = covers.next();
        }
        Ok(list)
    }

    pub fn new_releases(&self) -> Result<Vec<HomeShelf>, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.new_releases());
        }
        convert::new_releases(&self.raw("explore_new_releases")?)
    }

    pub fn charts(&self) -> Result<Charts, ApiError> {
        convert::charts(&self.raw("explore_charts")?)
    }

    pub fn moods(&self) -> Result<Vec<MoodSection>, ApiError> {
        convert::moods(&self.raw("explore_moods")?)
    }

    pub fn mood_playlists(&self) -> Result<MoodPage, ApiError> {
        convert::mood_playlists(&self.raw("explore_mood_playlists")?)
    }

    pub fn history(&self) -> Result<Vec<HistoryDay>, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.history());
        }
        convert::history(&self.raw("history")?)
    }

    pub fn radio_page(&self) -> Result<featherplay_core::radio::RadioPage, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.radio().into());
        }
        convert::radio_page(&self.raw("radio")?)
    }

    pub fn radio(&self) -> Result<Vec<Track>, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.radio());
        }
        convert::radio(&self.raw("radio")?)
    }

    /// A track of the radio recordings (seeded on the song, and on its music video).
    pub fn track(&self, id: &TrackId) -> Result<Option<Track>, ApiError> {
        if let Some(d) = &self.demo {
            return Ok(d.track(id));
        }
        for name in ["radio", "radio_mv"] {
            if let Some(track) = convert::seed_track(&self.raw(name)?, id)? {
                return Ok(Some(track));
            }
        }
        Ok(None)
    }

    /// The demo set answers (`FixtureSet::Demo`).
    pub fn is_demo(&self) -> bool {
        self.demo.is_some()
    }

    /// The demo set's timed lyrics for a song and the line crediting them; `None` for a song
    /// without lyrics, and outside the demo set.
    pub fn demo_lyrics(
        &self,
        id: &TrackId,
    ) -> Result<Option<(Vec<featherplay_lyrics::Line>, String)>, ApiError> {
        match &self.demo {
            Some(d) => d.lyrics(id),
            None => Ok(None),
        }
    }
}

/// Maps every thumbnail URL in the fixtures to a design cover, when one of the URLs of
/// the same thumbnail set was downloaded (one size per set was saved).
fn index_covers(fixtures: &Path, covers: &Path) -> HashMap<String, PathBuf> {
    let mut sets = Vec::new();
    let Ok(entries) = std::fs::read_dir(fixtures) else {
        return HashMap::new();
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "json")
            && let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(json) = serde_json::from_str::<Value>(&text)
        {
            thumbnail_sets(&json, &mut sets);
        }
    }
    let mut map = HashMap::new();
    for urls in sets {
        let file = urls.iter().find_map(|u| {
            let f = covers.join(cover_name(u));
            f.is_file().then_some(f)
        });
        if let Some(file) = file {
            for u in urls {
                map.insert(u, file.clone());
            }
        }
    }
    map
}

/// The files in `dir`, sorted, so a URL always gets the same one.
fn list_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        log!("fixtures: no {}, fallback covers stay empty", dir.display());
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    files
}

/// A design cover's file name: the first 12 hex digits of the URL's SHA-1, `.jpg`.
fn cover_name(url: &str) -> String {
    let digest = Sha1::digest(url.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}.jpg", &hex[..12])
}

fn thumbnail_sets(v: &Value, out: &mut Vec<Vec<String>>) {
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                if k == "thumbnails"
                    && let Value::Array(items) = child
                {
                    let urls: Vec<String> = items
                        .iter()
                        .filter_map(|t| t.get("url")?.as_str().map(str::to_string))
                        .collect();
                    if !urls.is_empty() {
                        out.push(urls);
                    }
                }
                thumbnail_sets(child, out);
            }
        }
        Value::Array(items) => {
            for child in items {
                thumbnail_sets(child, out);
            }
        }
        _ => {}
    }
}

/// Fictional text only. No account or image server for the offline player.
pub(crate) fn comments(
    at: Option<&featherplay_ytm::comments::Cursor>,
    parent: Option<&str>,
) -> featherplay_ytm::comments::Page {
    use featherplay_ytm::comments::{Comment, Cursor, Destination, Link, Page};
    let mut page = Page {
        count: "124 comments".into(),
        sorts: [Some(Cursor::fixture(0)), Some(Cursor::fixture(1))],
        newest: at == Some(&Cursor::fixture(1)),
        ..Default::default()
    };
    let make = |id: &str, author: &str, when: &str, text: &str, likes: &str| Comment {
        id: id.into(),
        author: author.into(),
        when: when.into(),
        text: text.into(),
        likes: likes.into(),
        parent: parent.map(str::to_owned),
        ..Default::default()
    };
    if parent.is_some() {
        page.rows.push(make(
            "reply",
            "@mira",
            "yesterday",
            "I hear it in the last verse too.",
            "6",
        ));
    } else if at == Some(&Cursor::fixture(2)) {
        page.rows.push(make(
            "next",
            "@iris",
            "last week",
            "This was the first song I learned to play.",
            "18",
        ));
    } else {
        let mut first = make(
            "one",
            "@river",
            "2 days ago",
            "Listen for the second guitar at 1:23. It plays the same notes as the vocal.",
            "38",
        );
        let start = first.text.find("1:23").unwrap();
        first.links.push(Link {
            range: start..start + 4,
            to: Destination::Seek(83000),
        });
        first.more = Some(Cursor::fixture(3));
        first.replies = "1".into();
        first.pinned = true;
        page.rows = vec![
            first,
            make("two", "@noor", "yesterday", "أحب صوت الغيتار هنا 🎶", "12"),
            make(
                "three",
                "@sylvie",
                "3 days ago",
                "My dad used to sing this one on the drive home. I thought he had made it up until I heard it on the radio years later.",
                "22",
            ),
            make(
                "four",
                "@nico",
                "4 days ago",
                "A rainy afternoon and this song on repeat.",
                "9",
            ),
            make(
                "five",
                "@arun",
                "last week",
                "The harmonies in the bridge still get me.",
                "7",
            ),
        ];
        if page.newest {
            // Top pins @river above yesterday's newer comment.
            page.rows.swap(0, 1);
        }
        page.more = Some(Cursor::fixture(2));
    }
    page.fixture_actions();
    page
}
