//! What the window and the controller send each other: the `Options` at the start, the
//! window's `Action`s, the `UiEvent`s back with the `PlayerState`, and the `UiLink` that
//! carries them.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Deref;
use std::sync::Arc;
use std::time::Duration;

use featherplay_core::model::{
    AlbumRef, ArtistRef, LikeStatus, PlaylistId, RepeatMode, Track, TrackId,
};
use featherplay_core::queue::EntryId;
use featherplay_integrations::UiCommand;
use featherplay_streams::ResolvedStream;
use tokio::sync::mpsc;

use super::{
    AccountAction, LocalApiNotice, Mark, PlaylistAction, PlaylistEvent, QueueAction, QueueInfo,
    SleepAction, SleepState, SpeakerAction, SpeakersState, account,
};
use crate::catalog::Catalog;
use crate::place::Place;
use crate::updates;

#[derive(Debug, Default)]
pub struct Options {
    /// Play this track's radio instead of restoring the session.
    pub play: Option<TrackId>,
    /// Volume for this run, instead of the one in the settings (which is left alone).
    pub volume: Option<f32>,
    /// Start the first track here.
    pub start_at: Option<Duration>,
    /// Stand-in data instead of an account, set by the app's performance harness: no
    /// account is read and nothing is asked of YouTube (no helpers, no resolves); a song
    /// plays the stream this gives (a local file), or nothing.
    pub fixture_stream: Option<fn() -> Option<ResolvedStream>>,
}

impl Action {
    /// Stamp the selection before it enters the channel. A later card may still
    /// be loading when the controller receives this action or its reply.
    pub fn radio(catalog: &Catalog, seed: TrackId) -> Self {
        Self::Radio {
            seed,
            origin: Arc::new(catalog.source()),
            request: catalog.request_play(),
        }
    }

    /// Explicit selections invalidate earlier radio and catalog answers. Queue edits
    /// that only add or reorder tracks must not cancel an in-flight selection.
    pub fn selects_playback(&self) -> bool {
        matches!(
            self,
            Self::Play { .. }
                | Self::Next
                | Self::Previous
                | Self::Radio { .. }
                | Self::BackTo { .. }
                | Self::Queue(
                    QueueAction::PlayFrom { .. }
                        | QueueAction::Chapter(..)
                        | QueueAction::RadioFrom { .. }
                        | QueueAction::Replay(_)
                        | QueueAction::SkipTo(_)
                )
        )
    }
}

/// What the window asks for (pages, the bar). The integrations still send `UiCommand`s.
#[derive(Debug)]
pub enum Action {
    /// One timed sheet per song, also used with the window hidden.
    DiscordLyric(Option<Arc<crate::presence::TimedLyrics>>),
    /// The transport, as the media keys send it.
    Toggle,
    Next,
    Previous,
    /// Play `tracks` from `start`; `radio` marks a radio queue (it continues by itself).
    Play {
        tracks: Vec<Track>,
        start: usize,
        radio: bool,
    },
    /// Fetch the radio of a track and play it.
    Radio {
        seed: TrackId,
        origin: Arc<crate::catalog::Source>,
        request: u64,
    },
    SeekTo(Duration),
    /// Listen to this song beside the queue (`aside.rs`).
    Listen(Track),
    /// Back to what was there before it.
    ListenedEnough,
    /// The 0..1 slider value. `save` (on release) also stores it in the settings.
    /// `asked` comes back as `PlayerState::volume_asked`. 0 is none of the window's.
    SetVolume {
        value: f32,
        save: bool,
        asked: u64,
    },
    /// While dragging, only for this entry. None restores the saved speed.
    PreviewSpeed(Option<EntryId>, Option<u8>),
    /// Like or unlike: one write to the account.
    Rate(TrackId, LikeStatus),
    /// Local bookmark edits are scoped like the menu that offered them.
    MarkEpisode(TrackId, bool, Arc<crate::catalog::Source>),
    EpisodeCards(Vec<Track>, Arc<crate::catalog::Source>),
    ShowSpeed(EntryId, PlaylistId, Option<u8>, Arc<crate::catalog::Source>),
    UndoEpisode(u64, Arc<crate::catalog::Source>),
    /// A window click belongs to the login and identity that displayed the button.
    RateFrom(TrackId, LikeStatus, Arc<crate::catalog::Source>),
    /// Reserve all affected songs in one turn, in order with individual clicks.
    RateAlbum(Vec<TrackId>, LikeStatus, Arc<crate::catalog::Source>),
    /// Undo after "Not for me": back to `track`, at `at` (`queue::back_to_inputs`).
    BackTo {
        track: Track,
        at: Duration,
        source: Arc<crate::catalog::Source>,
    },
    /// The album of a queued song that came without one, as this source has it.
    AlbumFound(TrackId, AlbumRef, Arc<crate::catalog::Source>),
    /// A confirmed rename or permanent deletion (None) of a playlist that may be playing.
    PlaylistChanged(PlaylistId, Option<String>, Arc<crate::catalog::Source>),
    /// The song menu and the artist page: block this artist (`true`), so moving on passes
    /// over the songs where they're the main artist, or unblock it (`filters.rs`).
    BlockArtist(ArtistRef, bool),
    /// The song menu: play this track after the current one (`QueueAction::PlayNext`).
    PlayNext(Track),
    /// The song menu: add this track at the end of the queue (`QueueAction::Enqueue`).
    AddToQueue(Track),
    /// The song menu: one write to the account, adding the tracks to a playlist.
    AddToPlaylist {
        playlist: PlaylistId,
        tracks: Vec<TrackId>,
    },
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    /// The Up next panel's edits.
    Queue(QueueAction),
    /// Reject late catalog selections and edits to an outdated Up next list.
    QueueFrom(QueueAction, Arc<crate::catalog::Source>, Asked),
    /// A show read belongs to the queue entry it will extend.
    ShowPage {
        last: EntryId,
        reading: bool,
    },
    /// Sign-in, sign-out and settings.
    Account(AccountAction),
    /// Resolve this track ahead of a click: a row the pointer rests on, Home's featured
    /// song. `track` when the window has it (it gives the song version to play).
    Prefetch {
        id: TrackId,
        track: Option<Track>,
    },
    /// The pointer rests on a song: while paused, the audio output starts if Windows may have
    /// let its device go idle, so a click then plays at once (`AudioEngine::wake`).
    WakeOutput,
    /// The song rows on screen, the likeliest click first, each with its track when the
    /// window has it: resolved ahead while a song plays (`streams.rs`). Replaces the last;
    /// empty when none shows (a page without songs, the window minimised or hidden).
    Prepare(Vec<(TrackId, Option<Track>)>),
    /// The sleep timer's popup and tray submenu: start it, add to it, turn it off.
    Sleep(SleepAction),
    /// The current entry and only the verified chapter offsets from its notes.
    SleepChapter(EntryId, Arc<[Duration]>),
    /// Playlist tools: undoable song removal and saving the queue as a playlist.
    Playlist(PlaylistAction),
    /// A playlist edit or queue save belongs to the login and identity that requested it.
    PlaylistFrom(PlaylistAction, Arc<crate::catalog::Source>),
    /// The Play on menu: find speakers while it's open, play on one, back to This PC.
    Speakers(SpeakerAction),
    /// Settings › Stats: bring the ListenBrainz listens in, or stop bringing them in.
    PastListens(bool),
    /// Settings requested a full clear, including listens still waiting for a title.
    ClearStats,
    /// A page's Try again while the stored session can't connect (`Source::Unreachable`):
    /// connect with it again (`reconnect.rs`).
    Reconnect,
    /// Window hidden / idle memory trim: drops cached stats month rows, prunes expired
    /// radio lookups, and (when paused) clears the audio engine's prefetched stream heads.
    TrimMemory,
    /// Listen together: start, look up, join or leave a room, and the room's settings.
    Together(super::TogetherAction),
    /// Headphone correction per output and the read-only Sound path view.
    Headphones(super::HeadphoneAction),
    /// Keeps an already inflated headphone catalogue alive until the preceding choice runs.
    HeadphoneCatalogue(Arc<crate::headphones::HeadphoneCatalogue>),
    /// Quit, as the tray's Quit does. It comes after the actions sent before it (a setting
    /// the close dialog saved), so it travels on this channel rather than as a `UiCommand`.
    Quit,
}

/// The player as the window shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerState {
    /// With likes the user changed this session applied.
    pub current: Option<Track>,
    pub format: Option<super::SoundPathFormat>,
    pub upcoming: SharedTracks,
    /// Audible, or loading with the intent to play: what the buttons show.
    pub playing: bool,
    /// Sound is coming out; the progress line advances only then (not while the stream
    /// stalls).
    pub audible: bool,
    /// Resolving or buffering the current track to play it (not while paused): the
    /// progress line shimmers.
    pub loading: bool,
    pub position: Duration,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub radio: bool,
    /// The 0..1 slider value.
    pub volume: f32,
    /// The last `Action::SetVolume` that `volume` knows of.
    pub volume_asked: u64,
    /// "Playing from …" and the Autoplay divider.
    pub queue: QueueInfo,
    /// The playback speed (1.0 is normal): the position advances this much per second.
    pub speed: f32,
    /// The current track came in by a crossfade, this long, that's still on: from the
    /// crossfade's start until a load, a seek or a pause. `None` after a cut. The window
    /// turns the colours at its middle (`turn` in the app).
    pub crossfade: Option<Duration>,
}

impl PlayerState {
    /// Current broadcast transport, independent of the queue's radio mix.
    pub fn live(&self) -> Option<featherplay_core::live::LiveState> {
        self.queue.live
    }

    /// Mirrors the player's Next rule for every control surface.
    pub fn can_next(&self) -> bool {
        self.live().is_none() || !self.upcoming.is_empty()
    }

    pub fn can_previous(&self) -> bool {
        self.live().is_none() || self.queue.has_previous
    }

    /// Something is queued (the current track or Up next), so "Save queue as a playlist"
    /// has songs to save (`PlaylistAction::SaveQueueAsPlaylist`): the button is off without.
    pub fn queue_savable(&self) -> bool {
        self.current
            .iter()
            .chain(self.upcoming.iter())
            .any(|t| !t.is_live())
    }
}

/// What an edit of the queue was asked for with (`Action::QueueFrom`).
#[derive(Clone, Debug, Default)]
pub struct Asked {
    /// The playlist's own entries in the order of this batch, if known.
    pub playlist: Vec<Option<featherplay_ytm::EntryId>>,
    /// Up next as the window shows it.
    pub shown: SharedTracks,
    /// The edit's own number, which the state it led to has too (`QueueInfo::answered`).
    /// Later edits have higher ones.
    pub number: u64,
}

/// Tracks shared by every copy of the state that has them (each one sent, the window's,
/// `Ctx::player`'s): a clone counts a reference instead of copying a long queue. Reads as a
/// `&[Track]`. A song change keeps the copy too: what's left of it after the tracks played
/// (`tail`). Up next shares the queue's own entries (`Queue::shared`) when it shows them as
/// they are.
#[derive(Clone)]
pub struct SharedTracks {
    all: Arc<Vec<Track>>,
    /// Which entry of the queue each of them is.
    ids: Arc<Vec<EntryId>>,
    /// Where these start in both.
    from: usize,
}

impl SharedTracks {
    /// Tracks that are in no queue (a test's). Two lists with the same songs have the same
    /// ones, and so has the second copy of a song in both.
    fn new(all: Arc<Vec<Track>>) -> Self {
        let mut seen = HashMap::new();
        let ids = all.iter().map(|t| {
            let copy = seen.entry(&t.id).and_modify(|n| *n += 1).or_insert(0u32);
            let mut hash = DefaultHasher::new();
            (&t.id, *copy).hash(&mut hash);
            EntryId(hash.finish() | 1 << 63)
        });
        SharedTracks {
            ids: Arc::new(ids.collect()),
            all,
            from: 0,
        }
    }

    /// `all` from `from` on (at most its length), sharing them.
    pub(super) fn of(all: Arc<Vec<Track>>, ids: Arc<Vec<EntryId>>, from: usize) -> Self {
        assert_eq!(all.len(), ids.len());
        let from = from.min(all.len());
        SharedTracks { all, ids, from }
    }

    /// These tracks, which are those entries.
    pub fn numbered(tracks: Vec<Track>, ids: Vec<EntryId>) -> Self {
        Self::of(Arc::new(tracks), Arc::new(ids), 0)
    }

    pub fn ids(&self) -> &[EntryId] {
        &self.ids[self.from..]
    }

    /// Where this entry is, when it is one of these.
    pub fn row(&self, id: EntryId) -> Option<usize> {
        self.ids().iter().position(|&i| i == id)
    }

    /// The last `len` of these, sharing them (`len` at most `self.len()`).
    pub(super) fn tail(&self, len: usize) -> SharedTracks {
        SharedTracks {
            all: self.all.clone(),
            ids: self.ids.clone(),
            from: self.from + (self.len() - len),
        }
    }
}

impl Default for SharedTracks {
    fn default() -> Self {
        SharedTracks::new(Arc::default())
    }
}

impl Deref for SharedTracks {
    type Target = [Track];

    fn deref(&self) -> &[Track] {
        &self.all[self.from..]
    }
}

/// The same entries with the same tracks, as one when they're shared.
impl PartialEq for SharedTracks {
    fn eq(&self, other: &Self) -> bool {
        let shared = Arc::ptr_eq(&self.all, &other.all) && Arc::ptr_eq(&self.ids, &other.ids);
        (shared && self.from == other.from) || (self.ids() == other.ids() && **self == **other)
    }
}

impl Eq for SharedTracks {}

impl std::fmt::Debug for SharedTracks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SharedTracks").field(&&**self).finish()
    }
}

impl<'a> IntoIterator for &'a SharedTracks {
    type Item = &'a Track;
    type IntoIter = std::slice::Iter<'a, Track>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl From<Vec<Track>> for SharedTracks {
    fn from(tracks: Vec<Track>) -> Self {
        SharedTracks::new(Arc::new(tracks))
    }
}

impl From<&[Track]> for SharedTracks {
    fn from(tracks: &[Track]) -> Self {
        SharedTracks::new(Arc::new(tracks.to_vec()))
    }
}

impl FromIterator<Track> for SharedTracks {
    fn from_iter<I: IntoIterator<Item = Track>>(tracks: I) -> Self {
        SharedTracks::new(Arc::new(tracks.into_iter().collect()))
    }
}

/// A damaged settings file was set aside. A file still held by another
/// program stays in place and can't be written to during this run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileProblem {
    DamagedSettings(std::path::PathBuf),
    HeldSettings,
    HeldFiles,
    /// Old copies or the last signed-in episode marks could not be removed.
    PodcastsLeft,
    /// Playlist folders a sign-out was asked to clear are still in this directory.
    FoldersLeft(std::path::PathBuf),
}

/// Sent to the UI thread through `UiLink::events`.
#[derive(Clone, Debug)]
pub enum UiEvent {
    /// Whether a settings import or its Undo reached disk.
    SettingsApplied(bool),
    Player(Box<PlayerState>),
    EpisodeProgress(
        Box<featherplay_core::player::EpisodeProgress>,
        Arc<crate::catalog::Source>,
    ),
    EpisodeMarked(bool, u64, Arc<crate::catalog::Source>),
    /// The song listened to beside the queue, which holds the player meanwhile.
    Aside(Option<Box<super::Aside>>),
    /// Once the audio starts, independently of selection, retries and position updates.
    TrackStarted(Box<Track>),
    /// The account confirmed this rating, or rejected the optimistic change.
    RatingResult(TrackId, Option<LikeStatus>),
    /// A refusal with specific recovery advice, unlike a lost acknowledgement.
    RatingRefused(TrackId, featherplay_ytm::ApiError),
    /// Album progress must not acknowledge an optimistic single-song click.
    AlbumRating {
        id: TrackId,
        result: Result<LikeStatus, featherplay_ytm::ApiError>,
        finished: bool,
    },
    /// `signed_in` is also true while a stored session can't connect
    /// (`Source::Unreachable`): the window keeps its signed-in look and pages offer Try
    /// again.
    Account {
        signed_in: bool,
    },
    /// A reconnect with the stored session failed again; the source stays `Unreachable`.
    Unreachable,
    /// The tray icon or its menu asked for the window.
    ShowWindow,
    /// Ctrl+C or a desktop's Quit. The window saves what it holds and answers with
    /// `Action::Quit`.
    Quit,
    /// Sign-in, session and Last.fm news for the account pages.
    AccountNotice(account::AccountEvent),
    /// The Discord connection, for Settings.
    Discord(crate::presence::Status),
    /// The local API's state and token, for Settings.
    LocalApi(LocalApiNotice),
    /// The app acts as another identity of the session (the account menu, the first
    /// sign-in's picker): the window reloads what belongs to the account. Also sent with the
    /// identity unchanged when a switch fails, so a picker waiting for it carries on.
    Identity(featherplay_ytm::Identity),
    /// A new sign-in, just before its `Account { signed_in: true }`: the window asks which
    /// identity to act as when the session has several (`account_picker`).
    AskIdentity,
    /// That new sign-in works for this run, but Windows wouldn't store it for the next
    /// start; sent just before its `Account { signed_in: true }`. The window says so once
    /// the sign-in shows.
    SignInNotSaved,
    /// Playback stopped after failures: what to say, and a link to offer.
    Stopped {
        text: &'static str,
        help: Option<updates::Help>,
        /// A connection notice ends when this song starts sounding again.
        network_song: Option<TrackId>,
    },
    /// Playback stopped because the helpers couldn't be downloaded: what to say, with a Copy
    /// diagnostics button.
    HelpersFailed(&'static str),
    /// Keep each file warning until it's dismissed.
    FilesHeld(FileProblem),
    /// A fresh update check found a newer release (About's banner).
    Release(updates::Release),
    /// A plain toast: a song waits for the helpers' first download.
    Toast(&'static str),
    /// An age-restricted song that was to play was passed over; `signed_in`: the account's
    /// own answer was an age check too. The window explains it (`failure::age_restricted`).
    AgeRestricted {
        signed_in: bool,
    },
    /// A toast saying something went wrong: no sound output.
    ToastError(&'static str),
    /// Last.fm refused featherplay's built-in key while connected with it: the window says
    /// so once. Sent at the refusal and at each start until the window answers
    /// `AccountAction::LastfmRefusalShown` (`scrobbler::Refused`).
    LastfmKeyRefused,
    /// YouTube refuses songs while the DNS sends its hosts abroad: an error toast whose
    /// button turns on "Look up YouTube directly" (`Change::DnsOverHttps`).
    RefusedByDns(&'static str),
    /// What Skip silence drops from the current track, for the seek bar (`silences.rs`);
    /// empty while it's off, and from a track change until the new track is scanned.
    Silences(Vec<Mark>),
    /// The sleep timer started, changed its minutes or fade, or stopped (`None`).
    Sleep(Option<SleepState>),
    /// Play on speakers: the speakers found, the search, where playback goes.
    Speakers(SpeakersState),
    /// A song played long enough to count (`scrobble::play_threshold`) from an album, a
    /// playlist or an artist (`place`, which Up next calls `label`): Home's Shortcuts
    /// suggest what's played.
    Played {
        place: Place,
        label: String,
        track: Box<Track>,
    },
    /// The songs YouTube refuses to play now, all of them, each time one comes or goes:
    /// their rows show greyed (`streams.rs`).
    Refused(Vec<TrackId>),
    /// The listening filters, each time they change and at the start: the rows they pick
    /// show dimmed, and Settings lists the blocked artists (`filters.rs`).
    Filters(featherplay_core::filters::ListenFilters),
    /// Bringing the ListenBrainz listens in (`plays.rs`), for Settings › Stats.
    PastListens(PastListens),
    /// A sign-out can also clear the stats while Settings waits for its own answer.
    StatsCleared {
        from_settings: bool,
        ok: bool,
    },
    /// Playlist tools: pending removal (Undo toast), removal result, and saved queue.
    Playlist(PlaylistEvent),
    /// The listen-together room changed (the pill, the details), `None`: not in one.
    Together(Option<Box<super::TogetherView>>),
    /// A room's news: a toast or the "Join Ana's room?" dialog.
    TogetherNotice(super::TogetherNotice),
    /// Active sound output and its headphone correction state.
    Headphones(Box<super::HeadphoneState>),
    /// Read-only snapshot of all seven stages of the active sound path.
    SoundPath(Box<super::SoundPath>),
}

/// How bringing the ListenBrainz listens in goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PastListens {
    /// So many brought in, of the user's listens (when ListenBrainz said how many).
    Going(u32, Option<u32>),
    /// Done (or stopped), with so many brought in.
    Done(u32),
    /// It stopped on an error, said in the log.
    Failed,
}

/// The controller's side of the UI thread.
pub struct UiLink {
    pub commands: mpsc::UnboundedReceiver<UiCommand>,
    /// A sender on `commands`, for the local API's controls. Weak, so `commands` still ends
    /// when the UI's senders are gone, unless the local API is running.
    pub controls: mpsc::WeakUnboundedSender<UiCommand>,
    pub actions: mpsc::UnboundedReceiver<Action>,
    /// Hands an event to the UI thread; must not block.
    pub events: Box<dyn Fn(UiEvent) + Send>,
    /// Set to the signed-in API once there is one.
    pub catalog: Catalog,
}
