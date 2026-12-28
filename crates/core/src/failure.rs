//! Why tracks fail to play, and what the window says when playback stops because of it.
//! Pure: the controller and engine classify failures, the player counts them, and `notice`
//! picks the words.

/// Carry a 429 across an imminent track change, not across the whole song.
pub const RECENT_RATE_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Why a track couldn't be made playable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailKind {
    /// The song itself can't be played (deleted, private, region-locked): one song is gone.
    Unavailable,
    /// YouTube said the song isn't available to featherplay's clients: since 2026-11-11 it
    /// answers so for some songs to every client but its own music web player. The player
    /// passes over the song from then on and plays on (`Player::fail`).
    Refused,
    /// Every way to the stream failed on our side (yt-dlp failed after the direct request):
    /// YouTube has likely changed something.
    Broken,
    /// Anything else: the stream wouldn't open, decode or download, a helper is missing.
    Other,
    /// The helpers (yt-dlp and deno) couldn't be downloaded: every song would fail the same
    /// way until they are, so the player stops on this one instead of skipping on.
    Setup(HelperFault),
    /// YouTube asked to sign in to confirm the viewer isn't a bot (often on a VPN or proxy
    /// IP): every song on this network fails the same way until the user signs in or changes
    /// VPN/proxy, so the player stops on this one instead of skipping on.
    BotCheck { signed_in: bool },
    /// YouTube didn't answer after several tries. Other songs need the same connection.
    Network,
    /// The configured proxy rejected the connection (HTTP 407).
    ProxyLogin,
    /// YouTube asked us to wait (HTTP 429). Trying other songs would
    /// only send it more requests.
    RateLimited,
    /// The stream server kept answering with HTTP 5xx or sent the wrong bytes.
    StreamServer,
    /// The audio cache can't be created or written to.
    Cache { full: bool },
}

impl FailKind {
    /// What stops the whole queue at once. Stay here so Play retries this track.
    pub fn immediate_stop(self) -> Option<StopCause> {
        Some(match self {
            Self::Setup(fault) => StopCause::Setup(fault),
            Self::BotCheck { signed_in } => StopCause::BotCheck { signed_in },
            Self::Network => StopCause::Network,
            Self::ProxyLogin => StopCause::ProxyLogin,
            Self::RateLimited => StopCause::RateLimited,
            Self::StreamServer => StopCause::StreamServer,
            Self::Cache { full } => StopCause::Cache { full },
            Self::Unavailable | Self::Refused | Self::Broken | Self::Other => return None,
        })
    }
}

/// Why the helpers couldn't be downloaded, which picks the toast's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelperFault {
    /// No connection, a name that didn't resolve, a timeout or an HTTP error, from every
    /// source.
    Unreachable,
    /// A new file stayed locked ("access denied" or "in use") through the retries, or
    /// vanished right after it was saved: antivirus, usually.
    Blocked,
    /// A download didn't match its pinned sha256.
    Damaged,
    /// The disk is full, or the helpers' folder can't be written to.
    NoSpace,
}

impl HelperFault {
    /// For the log and Copy diagnostics.
    pub fn name(self) -> &'static str {
        match self {
            HelperFault::Unreachable => "unreachable",
            HelperFault::Blocked => "blocked",
            HelperFault::Damaged => "damaged",
            HelperFault::NoSpace => "no space",
        }
    }
}

/// A track that failed: its kind, and the raw text for the log (never shown).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailKind,
    pub detail: String,
}

impl Failure {
    pub fn other(detail: impl Into<String>) -> Failure {
        Failure {
            kind: FailKind::Other,
            detail: detail.into(),
        }
    }

    pub fn network(detail: impl Into<String>) -> Failure {
        Failure {
            kind: FailKind::Network,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

/// Why playback stopped, from the failures in a row that stopped it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopCause {
    /// Only songs that are gone.
    Unavailable,
    /// The resolver broke for at least one of them.
    Broken,
    Network,
    ProxyLogin,
    RateLimited,
    StreamServer,
    Cache {
        full: bool,
    },
    Other,
    /// The helpers couldn't be downloaded.
    Setup(HelperFault),
    /// YouTube asked for a bot-check sign-in on this network/VPN.
    BotCheck {
        signed_in: bool,
    },
}

/// The latest failure shared by the whole queue decides. Otherwise one broken resolve
/// is enough: the songs around it were likely caught by the same change.
pub fn stop_cause(streak: &[FailKind]) -> StopCause {
    if let Some(cause) = streak
        .iter()
        .rev()
        .copied()
        .find_map(FailKind::immediate_stop)
    {
        cause
    } else if streak.contains(&FailKind::Broken) {
        StopCause::Broken
    } else if !streak.is_empty()
        && streak
            .iter()
            .all(|k| matches!(k, FailKind::Unavailable | FailKind::Refused))
    {
        StopCause::Unavailable
    } else {
        StopCause::Other
    }
}

/// What the window says when playback stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The resolver broke and the helpers are being brought up to date.
    Updating,
    /// The resolver broke though the helpers were updated this session.
    UpdateNeeded,
    /// The song is gone.
    Unavailable,
    CouldNotPlay,
    Network,
    ProxyLogin,
    RateLimited,
    StreamServer,
    Cache {
        full: bool,
    },
    /// The helpers couldn't be downloaded, and why. The next song played tries again.
    HelpersFailed(HelperFault),
    /// YouTube asked for a bot-check sign-in on this network/VPN. `signed_in`: an account
    /// was already signed in and its request failed too.
    BotCheck {
        signed_in: bool,
    },
}

/// The toast while a first run downloads the helpers and a song waits for them.
pub fn getting_ready() -> &'static str {
    crate::tr!("Getting ready to play: downloading helpers (one time)…")
}

/// The toast when songs YouTube won't play were passed over, once a queue.
pub fn songs_refused() -> &'static str {
    crate::tr!("Some songs here can't play right now. featherplay skips them.")
}

/// The last radio page had nothing the listener's settings allowed.
pub fn songs_skipped() -> &'static str {
    crate::tr!("“Songs to skip” in Settings leaves nothing to play.")
}

/// The toast when an age-restricted song that was to play is passed over: YouTube plays
/// those only to a signed-in, age-verified account. `signed_in`: the account's own answer
/// said no too.
pub fn age_restricted(signed_in: bool) -> &'static str {
    if signed_in {
        crate::tr!("Verify your age on YouTube to play songs for adults.")
    } else {
        crate::tr!("Sign in to play songs marked for adults.")
    }
}

/// `songs_refused` when the DNS sends YouTube's hosts away from Google
/// (`featherplay_proxy::dns`), once a session: YouTube answers as if from another country,
/// as when a DNS service or filter routes it through its own servers. Short enough to share
/// the toast with its button, `look_up_directly`.
pub fn songs_refused_by_network() -> &'static str {
    crate::tr!("Songs can't play: DNS reroutes YouTube.")
}

/// The button of `songs_refused_by_network`'s toast, which turns on "Look up YouTube
/// directly" (Settings > Network).
pub fn look_up_directly() -> &'static str {
    crate::tr!("Look up directly")
}

/// The notice for a stop. `helpers_tried`: yt-dlp was already brought up to date after a
/// failure this session, so another update of the helpers won't help.
pub fn notice(cause: StopCause, helpers_tried: bool) -> Notice {
    match cause {
        StopCause::Broken if helpers_tried => Notice::UpdateNeeded,
        StopCause::Broken => Notice::Updating,
        StopCause::Unavailable => Notice::Unavailable,
        StopCause::Other => Notice::CouldNotPlay,
        StopCause::Network => Notice::Network,
        StopCause::ProxyLogin => Notice::ProxyLogin,
        StopCause::RateLimited => Notice::RateLimited,
        StopCause::StreamServer => Notice::StreamServer,
        StopCause::Cache { full } => Notice::Cache { full },
        StopCause::Setup(fault) => Notice::HelpersFailed(fault),
        StopCause::BotCheck { signed_in } => Notice::BotCheck { signed_in },
    }
}

impl Notice {
    /// One line for the toast: what happened, then what happens next.
    pub fn text(self) -> &'static str {
        match self {
            Notice::Updating => {
                crate::tr!("Songs can't play. featherplay is updating its helpers.")
            }
            Notice::UpdateNeeded => crate::tr!("Songs can't play. featherplay may need an update."),
            Notice::Unavailable => crate::tr!("This song isn't available."),
            Notice::CouldNotPlay => crate::tr!("Couldn't play this song. Check your connection."),
            Notice::Network => crate::tr!("Check your connection, then press Play to try again."),
            Notice::ProxyLogin => {
                crate::tr!("Check your proxy login in Settings, then press Play.")
            }
            Notice::RateLimited => {
                crate::tr!("YouTube is limiting requests. Wait, then press Play.")
            }
            Notice::StreamServer => {
                crate::tr!("YouTube couldn't send this song. Press Play to retry.")
            }
            Notice::Cache { full: true } => {
                crate::tr!("Free up some disk space, then press Play.")
            }
            Notice::Cache { full: false } => {
                crate::tr!("Allow writes to the audio cache, then press Play.")
            }
            Notice::HelpersFailed(HelperFault::Unreachable) => {
                crate::tr!("Couldn't download helpers. Check VPN or proxy.")
            }
            Notice::HelpersFailed(HelperFault::Blocked) => {
                crate::tr!("Your antivirus may have blocked the helpers.")
            }
            Notice::HelpersFailed(HelperFault::Damaged) => {
                crate::tr!("A helper download arrived damaged.")
            }
            Notice::HelpersFailed(HelperFault::NoSpace) => {
                crate::tr!("Couldn't save helpers. Is the disk full?")
            }
            Notice::BotCheck { signed_in: false } => {
                crate::tr!("YouTube wants a sign-in. Sign in or change VPN/proxy.")
            }
            Notice::BotCheck { signed_in: true } => {
                crate::tr!("YouTube blocked this network. Try another VPN or proxy.")
            }
        }
    }
}
