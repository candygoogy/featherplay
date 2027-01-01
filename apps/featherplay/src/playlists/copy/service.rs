//! Where a copy is written: the account, or for pictures and tests one that only pretends.
use std::time::Duration;

use featherplay_controller::catalog::Catalog;
use featherplay_controller::playlist_write::{Account, Listed};

use super::*;
use featherplay_ytm::{PlaylistChange, PlaylistDetails};

pub(crate) struct Service {
    source: Arc<Source>,
    catalog: Catalog,
    #[cfg(feature = "probe")]
    book: Option<Arc<std::sync::Mutex<Book>>>,
}

/// What the pretended account has, and how it answers.
#[cfg(feature = "probe")]
#[derive(Default)]
pub(crate) struct Book {
    /// How long each answer takes, and each wait.
    pub takes: Duration,
    /// None is given for now.
    pub held: bool,
    /// The next write is answered, and nothing after it (`held`).
    pub holds: bool,
    /// What was made: the name, who sees it, and its songs.
    pub made: Vec<(String, PlaylistPrivacy, Vec<TrackId>)>,
    /// The songs at these places of a playlist lead nowhere.
    pub dead: Vec<usize>,
    pub unnamed: Option<usize>,
    /// Whose it is.
    pub whose: String,
    /// It takes no more songs than these, and says so.
    pub most: Option<usize>,
    /// The write with this number, from 1, gets no answer.
    pub loses: Option<usize>,
    /// The playlist was made, but its create reply was lost.
    pub lost_create: bool,
    /// What stops a read of the written playlist.
    pub check_failure: Option<ApiError>,
    pub writes: usize,
}

impl Service {
    pub(crate) fn new(s: &State, source: &Arc<Source>) -> Self {
        Self {
            source: source.clone(),
            catalog: s.transport.catalog.clone(),
            #[cfg(feature = "probe")]
            book: s.playlists.pretend.clone(),
        }
    }

    /// A check before editing reads the header alone, even for an unfinished copy.
    pub(crate) async fn head(&self, id: &PlaylistId) -> Result<PlaylistSummary, ApiError> {
        #[cfg(feature = "probe")]
        if let Some(book) = &self.book
            && let Some(index) = Book::at(id)
        {
            let book = book.lock().unwrap();
            let (name, ..) = book.made.get(index).ok_or(ApiError::NotFound)?;
            return Ok(PlaylistSummary {
                owned: true,
                ..dialog::named(&id.0, name)
            });
        }
        self.source.playlist_head(id).await
    }

    pub(crate) async fn details(&self, id: &PlaylistId) -> Result<PlaylistDetails, ApiError> {
        #[cfg(feature = "probe")]
        if self.book.is_some() && Book::at(id).is_some() {
            return Ok(PlaylistDetails {
                summary: self.head(id).await?,
                description: String::new(),
                privacy: None,
            });
        }
        self.source.playlist_details(id).await
    }

    pub(crate) async fn update(
        &self,
        id: &PlaylistId,
        change: &PlaylistChange,
    ) -> Result<(), ApiError> {
        #[cfg(feature = "probe")]
        if let Some(book) = &self.book
            && let Some(index) = Book::at(id)
        {
            let mut book = book.lock().unwrap();
            let (title, ..) = book.made.get_mut(index).ok_or(ApiError::NotFound)?;
            if let Some(name) = &change.title {
                title.clone_from(name);
            }
            return Ok(());
        }
        self.source.update_playlist(id, change).await
    }

    /// Whose sign-in it writes with, as `Source::whose` says it.
    pub(crate) async fn whose(&self) -> Result<String, ApiError> {
        #[cfg(feature = "probe")]
        if let Some(whose) = self.pretend(|book| book.whose.clone()).await {
            return Ok(whose);
        }
        self.source.whose().await
    }

    #[cfg(feature = "probe")]
    async fn pretend<T>(&self, act: impl FnOnce(&mut Book) -> T) -> Option<T> {
        let book = self.book.as_ref()?;
        let takes = book.lock().unwrap().takes;
        tokio::time::sleep(takes).await;
        while book.lock().unwrap().held {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        Some(act(&mut book.lock().unwrap()))
    }
}

#[cfg(feature = "probe")]
impl Book {
    fn write(&mut self) -> Result<(), ApiError> {
        self.writes += 1;
        self.held |= std::mem::take(&mut self.holds);
        if self.loses == Some(self.writes) {
            return Err(ApiError::Network("no answer".into()));
        }
        Ok(())
    }

    fn at(list: &PlaylistId) -> Option<usize> {
        list.0
            .strip_prefix("PLcopy")?
            .parse::<usize>()
            .ok()?
            .checked_sub(1)
    }

    fn append(&mut self, list: &PlaylistId, songs: &[TrackId]) -> Result<usize, ApiError> {
        self.write()?;
        let at = Self::at(list).ok_or(ApiError::NotFound)?;
        let target = self.made.get_mut(at).ok_or(ApiError::NotFound)?;
        if target.2.len() + songs.len() > self.most.unwrap_or(usize::MAX) {
            return Err(ApiError::Network("API error code 400".into()));
        }
        target.2.extend_from_slice(songs);
        Ok(songs.len())
    }

    fn songs(&self, list: &PlaylistId) -> Option<Listed> {
        let (_, privacy, songs) = self.made.get(Self::at(list)?)?;
        let songs = songs.iter().enumerate();
        let songs = songs.filter(|(at, _)| !self.dead.contains(at));
        Some(Listed(
            songs
                .map(|(at, song)| (Some(at) != self.unnamed).then(|| song.clone()))
                .collect(),
            Some(*privacy),
        ))
    }
}

impl Account for Service {
    fn may(&self) -> bool {
        self.catalog.accepts_write(&self.source)
    }

    async fn create(&self, new: &New) -> Result<PlaylistId, ApiError> {
        let songs = &new.songs;
        #[cfg(feature = "probe")]
        if let Some(answer) = self
            .pretend(|book| {
                book.write()?;
                book.made
                    .push((new.name.clone(), new.privacy, songs.to_vec()));
                if book.lost_create {
                    return Err(ApiError::Network("no answer".into()));
                }
                Ok(PlaylistId(format!("PLcopy{}", book.made.len())))
            })
            .await
        {
            return answer;
        }
        let made = self.source.create_playlist(&new.name, songs, new.privacy);
        made.await
    }

    async fn append(&self, list: &PlaylistId, songs: &[TrackId]) -> Result<usize, ApiError> {
        #[cfg(feature = "probe")]
        if let Some(answer) = self.pretend(|book| book.append(list, songs)).await {
            return answer;
        }
        self.source.append_to_playlist(list, songs).await
    }

    async fn songs(&self, list: &PlaylistId) -> Result<Listed, ApiError> {
        #[cfg(feature = "probe")]
        if let Some(answer) = self
            .pretend(|book| match &book.check_failure {
                Some(error) => Err(error.clone()),
                None => book.songs(list).ok_or(ApiError::NotFound),
            })
            .await
        {
            return answer;
        }
        let list = self.source.playlist(list).await?;
        let complete = !list.cut()
            && list
                .summary
                .count
                .is_none_or(|n| n as usize == list.tracks.len() + list.gone);
        if !complete {
            return Err(ApiError::Parse("incomplete playlist".into()));
        }
        let privacy = list.privacy;
        let songs = list.tracks.into_iter().map(|track| Some(track.id));
        let mut songs: Vec<_> = songs.collect();
        for at in &list.gone_at {
            songs.insert(songs.len().min(*at), None);
        }
        let more = list.gone.saturating_sub(list.gone_at.len());
        songs.extend(std::iter::repeat_n(None, more));
        Ok(Listed(songs, privacy))
    }

    async fn pause(&self, time: Duration) {
        #[cfg(feature = "probe")]
        if self.pretend(|_| ()).await.is_some() {
            return;
        }
        tokio::time::sleep(time).await;
    }
}
