//! Live broadcasts are distinct from a radio mix of finite songs.
//! Use `Track::is_live()` for rows and `PlayerState::live()` for transport.
//! A station has no timeline. Keep Next available even while connecting.
//! Pause discards the connection. Play always starts at the current edge.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveState {
    Connecting,
    Live,
    /// A read is late. There can still be sound in the buffer.
    WeakNetwork,
    Reconnecting,
    Paused,
    /// Retry with Play after bounded recovery is exhausted.
    Offline,
    /// Playback was under way when the broadcast finished. Wait for Next.
    Ended,
    /// The selected broadcast was over before playback could start.
    NoLongerLive,
    /// The service cannot deliver a supported stream.
    Unavailable,
}

impl LiveState {
    /// Only a confirmed end rules out retrying with Play.
    pub fn ended(self) -> bool {
        matches!(self, Self::Ended | Self::NoLongerLive)
    }

    pub fn stopped(self) -> bool {
        self.ended() || matches!(self, Self::Offline | Self::Unavailable)
    }
}
