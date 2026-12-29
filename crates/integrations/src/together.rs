//! Listen together: the room's messages and codes, and the relay's WebSocket (`socket`).
//!
//! Each person's featherplay streams the song itself; only the room's state travels through
//! the relay (`relay/` in the repository): the song, its position, playing or paused, the
//! room's settings, and who is in it by display name. The relay keeps no more than the
//! room's last state, for whoever joins next, and forgets the room when it empties.
//!
//! Messages are JSON text frames with a `type`. Both sides ignore a `type` they don't know,
//! so a later protocol can add messages; a change that breaks them raises [`PROTOCOL`],
//! which the relay checks when a socket opens.

use serde::{Deserialize, Serialize};

pub mod socket;

/// The protocol this build speaks, sent as `protocol=` when a socket opens.
pub const PROTOCOL: u32 = 1;

/// Where a join link points: the site's join page, which offers the code and a download
/// when featherplay isn't there.
pub const JOIN_LINK: &str = "https://featherplay.candygoogy.dev/join/";

/// The letters a room code uses: no I, L or O, which read as 1 and 0.
pub const CODE_LETTERS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ";
/// The digits a room code uses: no 0 or 1, which read as O and I.
pub const CODE_DIGITS: &[u8] = b"23456789";
/// How many room codes there are: 23^4 x 8^4, below 2^31.
pub const CODE_COUNT: u32 = 23 * 23 * 23 * 23 * 8 * 8 * 8 * 8;
// A code's number fits in 31 bits, so it crosses as a non-negative window message parameter.
const _: () = assert!(CODE_COUNT < 1 << 31);

/// A room's code, `ABCD-2345`: four letters of [`CODE_LETTERS`], then four digits of
/// [`CODE_DIGITS`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RoomCode(String);

impl RoomCode {
    /// A code as typed or pasted: any case, with or without its dash or spaces, or a join
    /// link (`JOIN_LINK` plus the code, any host, a trailing slash or query, or
    /// `featherplay://join/` plus the code).
    pub fn parse(input: &str) -> Option<RoomCode> {
        let s = input.trim();
        let s = match s.find("/join/") {
            Some(i) => s[i + "/join/".len()..]
                .split(['/', '?', '#'])
                .next()
                .unwrap_or_default(),
            None => s,
        };
        let mut raw = [0u8; 9];
        let mut count = 0usize;
        for c in s.chars() {
            if matches!(c, '-' | ' ' | '\u{2010}'..='\u{2015}') {
                continue;
            }
            if count == 8 || !c.is_ascii() {
                return None;
            }
            let b = (c as u8).to_ascii_uppercase();
            let set = if count < 4 { CODE_LETTERS } else { CODE_DIGITS };
            if !set.contains(&b) {
                return None;
            }
            let at = if count < 4 { count } else { count + 1 };
            raw[at] = b;
            count += 1;
        }
        if count != 8 {
            return None;
        }
        raw[4] = b'-';
        let code = std::str::from_utf8(&raw).ok()?.to_owned();
        Some(RoomCode(code))
    }

    /// A `featherplay://join/<code>` link as Windows or a desktop hands it over on the
    /// command line: that scheme and path, then a code, nothing else (a trailing slash at
    /// most). Anything else is ignored, as outside input.
    pub fn from_app_link(arg: &str) -> Option<RoomCode> {
        let rest = arg.strip_prefix("featherplay://join/")?;
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        let canonical = rest.len() == 9 && rest.as_bytes()[4] == b'-';
        if !canonical {
            return None;
        }
        RoomCode::parse(rest).filter(|c| c.as_str() == rest.to_ascii_uppercase())
    }

    /// The code as one number below [`CODE_COUNT`], how a second launch hands a join link to
    /// the running featherplay (Windows passes it in a window message's parameter).
    pub fn to_number(&self) -> u32 {
        let digits = self.0.bytes().filter(|&b| b != b'-');
        digits.enumerate().fold(0, |n, (i, b)| {
            let set = if i < 4 { CODE_LETTERS } else { CODE_DIGITS };
            let place = set.iter().position(|&c| c == b).unwrap_or_default();
            n * set.len() as u32 + place as u32
        })
    }

    /// The code `to_number` gave `n`; None for a number no code has.
    pub fn from_number(n: u32) -> Option<RoomCode> {
        if n >= CODE_COUNT {
            return None;
        }
        let mut rest = n;
        let mut buf = [b'-'; 9];
        for i in (0..8).rev() {
            let set = if i < 4 { CODE_LETTERS } else { CODE_DIGITS };
            let at = if i < 4 { i } else { i + 1 };
            buf[at] = set[(rest % set.len() as u32) as usize];
            rest /= set.len() as u32;
        }
        let code = std::str::from_utf8(&buf).ok()?.to_owned();
        Some(RoomCode(code))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The link to send a friend.
    pub fn link(&self) -> String {
        format!("{JOIN_LINK}{}", self.0)
    }
}

impl std::fmt::Display for RoomCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The song a room plays, as much as a guest needs to show it and play it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomTrack {
    /// Its video id.
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
}

/// What the host plays: sent when it changes (another song, play or pause, a seek, or the
/// host's position drifting from what it last said), not as a tick.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayState {
    #[serde(default)]
    pub track: Option<RoomTrack>,
    #[serde(default)]
    pub position_ms: u64,
    #[serde(default)]
    pub playing: bool,
    /// The host's next songs (`UP_NEXT` at most, covers when they fit): a guest queues them, so
    /// the next song starts on time and stays their queue when the room ends.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub up_next: Vec<RoomTrack>,
}

/// The host's next songs a state carries at most.
pub const UP_NEXT: usize = 5;
/// A display name's length at most, in characters (the relay's rule too).
pub const NAME_MAX: usize = 24;

/// A display name as typed, the relay's rule: control and format characters (bidi
/// overrides, zero-width), private-use characters and soft hyphens dropped, spaces folded,
/// trimmed, `NAME_MAX` characters at most. Shown as plain text only.
pub fn clean_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(NAME_MAX * 4));
    let mut chars = 0usize;
    let mut pending_space = false;
    for c in raw.chars() {
        if hidden(c) {
            continue;
        }
        if c.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            if chars + 1 >= NAME_MAX {
                break;
            }
            out.push(' ');
            chars += 1;
            pending_space = false;
        }
        if chars >= NAME_MAX {
            break;
        }
        out.push(c);
        chars += 1;
    }
    out
}

/// A song's title or album, and an artist's name, at most, in characters; and its artists.
const TITLE_MAX: usize = 200;
const ARTIST_MAX: usize = 100;
const ARTISTS_MAX: usize = 4;

/// A song's text, the relay's rule (`str` in `relay/src/rules.ts`): the characters a name
/// drops dropped, `max` at most.
fn clean_text(raw: &str, max: usize) -> String {
    raw.chars().filter(|&c| !hidden(c)).take(max).collect()
}

/// Unicode's control, format and private-use characters (categories Cc, Cf, Co).
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{AD}' | '\u{600}'..='\u{605}' | '\u{61C}' | '\u{6DD}' | '\u{70F}' | '\u{890}'..='\u{891}'
            | '\u{8E2}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}' | '\u{110CD}' | '\u{13430}'..='\u{1343F}' | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}' | '\u{E0001}' | '\u{E0020}'..='\u{E007F}'
            | '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{10FFFF}')
}

/// A YouTube video id: exactly 11 of `A-Z a-z 0-9 _ -`.
pub fn is_video_id(s: &str) -> bool {
    s.len() == 11
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The longest wait for a host the app believes (the relay's is two minutes).
pub const MAX_GRACE_MS: u64 = 15 * 60 * 1000;

/// A song's length at most, and so a position's when the length isn't known (the relay's rule).
pub const MAX_LENGTH_MS: u64 = 24 * 3600 * 1000;

/// A cover from YouTube's image hosts (`ytimg.com`, `googleusercontent.com` or a subdomain),
/// as an https link: the relay's rule, so no host or relay points a guest's app elsewhere.
pub fn is_cover(url: &str) -> bool {
    let Some((host, path)) = url.strip_prefix("https://").and_then(|r| r.split_once('/')) else {
        return false;
    };
    url.len() <= 400
        && !path.is_empty()
        && path.bytes().all(|b| b.is_ascii_graphic())
        && host.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        && ["ytimg.com", "googleusercontent.com"].iter().any(|d| {
            host == *d
                || host
                    .strip_suffix(d)
                    .is_some_and(|sub| sub.len() > 1 && sub.ends_with('.'))
        })
}

/// A `PlayState` from the relay: `age_ms` is how long the relay has held it (0 when the host
/// just sent it), so a guest who joins later starts where the host is now.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(from = "WireRoomState")]
pub struct RoomState {
    pub play: PlayState,
    pub age_ms: u64,
}

/// Flat wire layout of [`RoomState`]: avoids `#[serde(flatten)]`'s dynamic `Content`
/// buffering and `FlatMapDeserializer` machinery.
#[derive(Deserialize)]
struct WireRoomState {
    #[serde(default)]
    track: Option<RoomTrack>,
    #[serde(default)]
    position_ms: u64,
    #[serde(default)]
    playing: bool,
    #[serde(default)]
    up_next: Vec<RoomTrack>,
    #[serde(default)]
    age_ms: u64,
}

impl From<WireRoomState> for RoomState {
    fn from(w: WireRoomState) -> Self {
        RoomState {
            play: PlayState {
                track: w.track,
                position_ms: w.position_ms,
                playing: w.playing,
                up_next: w.up_next,
            },
            age_ms: w.age_ms,
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Serialize for RoomState {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct WireRef<'a> {
            track: &'a Option<RoomTrack>,
            position_ms: u64,
            playing: bool,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            up_next: &'a Vec<RoomTrack>,
            age_ms: u64,
        }
        WireRef {
            track: &self.play.track,
            position_ms: self.play.position_ms,
            playing: self.play.playing,
            up_next: &self.play.up_next,
            age_ms: self.age_ms,
        }
        .serialize(serializer)
    }
}

/// Who may play, pause, skip and seek for the room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    /// Only the host (the default).
    #[default]
    Host,
    /// Everyone: a guest's press goes to the host's featherplay, which does it.
    Everyone,
}

/// The host's room settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomSettings {
    #[serde(default)]
    pub control: Control,
    /// The host skips a song a guest can't play in their country.
    #[serde(default)]
    pub skip_unplayable: bool,
    /// No new joins.
    #[serde(default)]
    pub locked: bool,
}

/// A guest's press, for the host's featherplay to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Toggle,
    Next,
    Previous,
    /// To `position_ms` of the control message.
    Seek,
}

/// Someone in the room, by the display name they gave; ids are the relay's, per room.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(any(test, feature = "test-support"), derive(Serialize))]
pub struct Member {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub host: bool,
}

/// What featherplay sends the relay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(any(test, feature = "test-support"), derive(Deserialize))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    /// The host's playback (the relay refuses it from a guest).
    State(PlayState),
    /// The host's room settings.
    Settings(RoomSettings),
    /// A guest's press, passed to the host when the room lets everyone control.
    Control {
        action: Command,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position_ms: Option<u64>,
    },
    /// A guest can't play the room's current song (by video id); the relay counts one per
    /// guest, and the host skips it when most guests can't play it.
    CantPlay { track: String },
    /// The host removes someone (by member id); their featherplay can't come back with its
    /// member token, but a fresh join can unless the room is locked.
    Remove { id: String },
    /// Leaving on purpose: from the host, it ends the room.
    Leave,
}

/// The first message on a socket: the room as it is.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(any(test, feature = "test-support"), derive(Serialize))]
pub struct Welcome {
    pub protocol: u32,
    pub code: String,
    /// This member's id.
    pub you: String,
    /// The host's only: brings the host back into the room after a lost connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_token: Option<String>,
    /// A guest's own: sent again on a reconnect to this room, and how the host's removal
    /// keeps this featherplay out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_token: Option<String>,
    #[serde(default)]
    pub members: Vec<Member>,
    #[serde(default)]
    pub settings: RoomSettings,
    #[serde(default)]
    pub state: Option<RoomState>,
    /// While the host is away: how long the relay still waits for it, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_grace_ms: Option<u64>,
}

/// What the relay sends.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(any(test, feature = "test-support"), derive(Serialize))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayMsg {
    Welcome(Welcome),
    /// Who's in the room now, after a join or a leave.
    Members {
        members: Vec<Member>,
    },
    /// The host's playback.
    State(RoomState),
    Settings(RoomSettings),
    /// To the host: a guest's press.
    Control {
        from: String,
        action: Command,
        #[serde(default)]
        position_ms: Option<u64>,
    },
    /// To the host: a guest can't play the current song; `reports` of the room's `guests`
    /// can't (one report each, counted by the relay).
    CantPlay {
        from: String,
        track: String,
        #[serde(default)]
        reports: u32,
        #[serde(default)]
        guests: u32,
    },
    /// The host's connection dropped; the room waits `grace_ms` for it (two minutes).
    HostAway {
        #[serde(default)]
        grace_ms: Option<u64>,
    },
    /// The room is over (`host_left`: the host ended it; `host_gone`: the host didn't come
    /// back; `idle`: nothing played for hours; `removed`: the host removed this person):
    /// the relay closes the socket next.
    Ended {
        reason: String,
    },
    /// A message the relay refused: `not_host`, `not_allowed`, `rate_limited`,
    /// `bad_message`.
    Error {
        code: String,
    },
    /// A message of a later protocol: ignored.
    #[serde(other)]
    Unknown,
}

/// A relay message from one text frame; `None` for anything else (the keep-alive's `pong`,
/// JSON that isn't a message).
pub fn read_message(text: &str) -> Option<RelayMsg> {
    serde_json::from_str(text).ok()
}

impl RoomTrack {
    /// The track if its id is a video id, with a length of a day at most and a cover only
    /// from YouTube's image hosts, and its text cleaned.
    fn checked(mut self) -> Option<RoomTrack> {
        self.title = clean_text(&self.title, TITLE_MAX);
        self.artists.truncate(ARTISTS_MAX);
        for a in &mut self.artists {
            *a = clean_text(a, ARTIST_MAX);
        }
        self.album = self.album.map(|a| clean_text(&a, TITLE_MAX));
        self.duration_ms = self.duration_ms.filter(|&d| d <= MAX_LENGTH_MS);
        self.thumbnail = self.thumbnail.filter(|u| is_cover(u));
        is_video_id(&self.id).then_some(self)
    }
}

impl PlayState {
    /// Tracks with bad ids dropped (a bad current track drops the state), and the position
    /// within the song.
    fn checked(mut self) -> Option<PlayState> {
        self.track = match self.track {
            Some(t) => Some(t.checked()?),
            None => None,
        };
        let len = self.track.as_ref().and_then(|t| t.duration_ms);
        self.position_ms = self.position_ms.min(len.unwrap_or(MAX_LENGTH_MS));
        self.up_next = self
            .up_next
            .into_iter()
            .filter_map(RoomTrack::checked)
            .take(UP_NEXT)
            .collect();
        Some(self)
    }
}

impl RoomState {
    fn checked(self) -> Option<RoomState> {
        Some(RoomState {
            play: self.play.checked()?,
            age_ms: self.age_ms,
        })
    }
}

impl Member {
    fn checked(mut self) -> Member {
        self.name = clean_name(&self.name);
        self
    }
}

impl RelayMsg {
    /// The app trusts the relay no more than the relay trusts it: all text cleaned, video ids
    /// checked, positions kept within the song. `None` drops the message.
    pub fn checked(self) -> Option<RelayMsg> {
        Some(match self {
            RelayMsg::Welcome(mut w) => {
                w.members = w.members.into_iter().map(Member::checked).collect();
                w.host_grace_ms = w.host_grace_ms.map(|g| g.min(MAX_GRACE_MS));
                w.state = match w.state {
                    Some(s) => Some(s.checked()?),
                    None => None,
                };
                RelayMsg::Welcome(w)
            }
            RelayMsg::Members { members } => RelayMsg::Members {
                members: members.into_iter().map(Member::checked).collect(),
            },
            RelayMsg::State(s) => RelayMsg::State(s.checked()?),
            RelayMsg::CantPlay { ref track, .. } if !is_video_id(track) => return None,
            RelayMsg::HostAway { grace_ms } => RelayMsg::HostAway {
                grace_ms: grace_ms.map(|g| g.min(MAX_GRACE_MS)),
            },
            other => other,
        })
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn codes_read_as_typed_or_linked() {
        let want = Some(RoomCode("ABCD-2345".into()));
        for s in [
            "ABCD-2345",
            "abcd2345",
            " abcd 2345 ",
            "ABCD\u{2013}2345",
            "https://featherplay.candygoogy.dev/join/ABCD-2345",
            "featherplay.candygoogy.dev/join/abcd-2345/?from=chat",
            "featherplay://join/ABCD-2345",
        ] {
            assert_eq!(RoomCode::parse(s), want, "{s}");
        }
        for s in [
            "",
            "ABC-2345",
            "ABCD-23456",
            "ILOA-2345",
            "ABCD-2304",
            "ABCD-I234",
            "2345-ABCD",
        ] {
            assert_eq!(RoomCode::parse(s), None, "{s}");
        }
        assert_eq!(
            RoomCode::parse("WXYZ-9999").unwrap().link(),
            "https://featherplay.candygoogy.dev/join/WXYZ-9999"
        );
    }

    #[test]
    fn messages_are_tagged_json() {
        let state = ClientMsg::State(PlayState {
            track: Some(RoomTrack {
                id: "dQw4w9WgXcQ".into(),
                title: "Song".into(),
                artists: vec!["Band".into()],
                album: None,
                duration_ms: Some(200_000),
                thumbnail: None,
            }),
            position_ms: 1500,
            playing: true,
            up_next: Vec::new(),
        });
        let json = serde_json::to_string(&state).unwrap();
        assert_eq!(
            json,
            r#"{"type":"state","track":{"id":"dQw4w9WgXcQ","title":"Song","artists":["Band"],"duration_ms":200000},"position_ms":1500,"playing":true}"#
        );
        let seek = ClientMsg::Control {
            action: Command::Seek,
            position_ms: Some(5),
        };
        assert_eq!(
            serde_json::to_string(&seek).unwrap(),
            r#"{"type":"control","action":"seek","position_ms":5}"#
        );
        assert_eq!(
            serde_json::to_string(&ClientMsg::Leave).unwrap(),
            r#"{"type":"leave"}"#
        );
    }

    #[test]
    fn relay_messages_read_back() {
        let welcome = r#"{"type":"welcome","protocol":1,"code":"ABCD-2345","you":"m2",
            "member_token":"0123456789abcdef0123456789abcdef",
            "members":[{"id":"m1","name":"Ana","host":true},{"id":"m2","name":"Bo"}],
            "settings":{"control":"everyone","skip_unplayable":true},
            "state":{"track":{"id":"v","title":"T"},"position_ms":9000,"playing":true,"age_ms":250}}"#;
        let Some(RelayMsg::Welcome(w)) = read_message(welcome) else {
            panic!("a welcome");
        };
        assert_eq!(w.members.len(), 2);
        assert!(!w.members[1].host);
        assert_eq!(
            (w.host_token, w.member_token.as_deref().map(str::len)),
            (None, Some(32))
        );
        assert_eq!(w.settings.control, Control::Everyone);
        let state = w.state.unwrap();
        assert_eq!((state.play.position_ms, state.age_ms), (9000, 250));
        assert_eq!(
            read_message(r#"{"type":"something_new","x":1}"#),
            Some(RelayMsg::Unknown)
        );
        assert_eq!(read_message("pong"), None);
        assert_eq!(
            read_message(r#"{"type":"host_away"}"#),
            Some(RelayMsg::HostAway { grace_ms: None })
        );
        assert_eq!(
            read_message(r#"{"type":"host_away","grace_ms":99999999999}"#)
                .and_then(RelayMsg::checked),
            Some(RelayMsg::HostAway {
                grace_ms: Some(MAX_GRACE_MS)
            })
        );
        assert_eq!(
            read_message(r#"{"type":"control","from":"m2","action":"next"}"#),
            Some(RelayMsg::Control {
                from: "m2".into(),
                action: Command::Next,
                position_ms: None
            })
        );
        assert_eq!(
            read_message(
                r#"{"type":"cant_play","from":"m3","track":"dQw4w9WgXcQ","reports":1,"guests":3}"#
            ),
            Some(RelayMsg::CantPlay {
                from: "m3".into(),
                track: "dQw4w9WgXcQ".into(),
                reports: 1,
                guests: 3
            })
        );
    }

    #[test]
    fn names_are_cleaned_as_the_relay_cleans_them() {
        assert_eq!(clean_name("  Ana\u{0}\n "), "Ana");
        assert_eq!(clean_name("\u{202E}evil\u{200B}\u{2066} one"), "evil one");
        assert_eq!(clean_name(&"x".repeat(50)).chars().count(), NAME_MAX);
        assert_eq!(clean_name(""), "");
    }

    #[test]
    fn forwarded_messages_are_checked() {
        let bad = r#"{"type":"state","track":{"id":"../../etc","title":"x"},"position_ms":1}"#;
        assert_eq!(read_message(bad).and_then(RelayMsg::checked), None);
        let long = r#"{"type":"state","track":{"id":"dQw4w9WgXcQ","title":"x","duration_ms":1000},
            "position_ms":99999,"up_next":[{"id":"nope","title":"y"},{"id":"dQw4w9WgXcQ","title":"z"}]}"#;
        let Some(RelayMsg::State(s)) = read_message(long).and_then(RelayMsg::checked) else {
            panic!("a state");
        };
        assert_eq!(s.play.position_ms, 1000);
        assert_eq!(s.play.up_next.len(), 1);
        let mut words = s.play.track.unwrap();
        words.title = format!("\u{202e}A\0\nB\u{200b}{}", "x".repeat(5000));
        words.artists = vec!["C\r\nD".into(); 8];
        words.album = Some("E\u{7}F".into());
        let words = words.checked().unwrap();
        assert_eq!(words.title, format!("AB{}", "x".repeat(198)));
        assert_eq!(words.artists, ["CD"; 4]);
        assert_eq!(words.album.as_deref(), Some("EF"));
        let far = r#"{"type":"state","track":{"id":"dQw4w9WgXcQ","title":"x","duration_ms":9007199254740991},
            "position_ms":9007199254740991}"#;
        let Some(RelayMsg::State(s)) = read_message(far).and_then(RelayMsg::checked) else {
            panic!("a state");
        };
        assert_eq!(
            (s.play.track.unwrap().duration_ms, s.play.position_ms),
            (None, MAX_LENGTH_MS)
        );
        let members =
            r#"{"type":"members","members":[{"id":"m1","name":"\u202eAna","host":true}]}"#;
        let Some(RelayMsg::Members { members }) = read_message(members).and_then(RelayMsg::checked)
        else {
            panic!("members");
        };
        assert_eq!(members[0].name, "Ana");
    }

    #[test]
    fn app_links_take_only_a_code() {
        let code = RoomCode::parse("ABCD-2345");
        assert_eq!(
            RoomCode::from_app_link("featherplay://join/ABCD-2345"),
            code
        );
        assert_eq!(
            RoomCode::from_app_link("featherplay://join/abcd-2345/"),
            code
        );
        for bad in [
            "featherplay://join/ABCD2345",
            "featherplay://join/ABCD-2345?x=1",
            "featherplay://join/ABCD-2345/../x",
            "featherplay://other/ABCD-2345",
            "https://featherplay.candygoogy.dev/join/ABCD-2345",
            "featherplay://join/ABCD-1234",
            "--quick-search",
            "",
        ] {
            assert_eq!(RoomCode::from_app_link(bad), None, "{bad}");
        }
    }

    #[test]
    fn covers_come_from_youtubes_image_hosts_only() {
        for ok in [
            "https://i.ytimg.com/vi/x.jpg",
            "https://ytimg.com/x",
            "https://lh3.googleusercontent.com/a=w120",
        ] {
            assert!(is_cover(ok), "{ok}");
        }
        for bad in [
            "https://evilytimg.com/x.jpg",
            "https://attacker-googleusercontent.com/x",
            "https://ytimg.com.evil.example/x",
            "https://evil.example?.ytimg.com/x",
            "https://evil.example#.ytimg.com/x",
            "https://i.ytimg.com@evil.example/x",
            "https://evil.example\\.ytimg.com/x",
            "https://.ytimg.com/x",
            "http://i.ytimg.com/x.jpg",
            "https://i.ytimg.com",
            "https://i.ytimg.com/",
            "https://i.ytimg.com/x\ny",
            "https://i..ytimg.com/x",
        ] {
            assert!(!is_cover(bad), "{bad}");
        }
        let msg = r#"{"type":"state","track":{"id":"dQw4w9WgXcQ","title":"x","thumbnail":"https://evilytimg.com/x.jpg"}}"#;
        let Some(RelayMsg::State(s)) = read_message(msg).and_then(RelayMsg::checked) else {
            panic!("a state");
        };
        assert_eq!(s.play.track.unwrap().thumbnail, None);
        assert!(!is_cover(&format!(
            "https://i.ytimg.com/{}",
            "a".repeat(400)
        )));
    }

    #[test]
    fn the_first_and_last_codes_are_the_ends_of_the_numbers() {
        assert_eq!(RoomCode::from_number(0).unwrap().as_str(), "AAAA-2222");
        let last = RoomCode::from_number(CODE_COUNT - 1).unwrap();
        assert_eq!(last.as_str(), "ZZZZ-9999");
        assert_eq!(last.to_number(), CODE_COUNT - 1);
        assert_eq!(RoomCode::from_number(CODE_COUNT), None);
    }

    proptest! {
        /// Any argument is a room code only when it's exactly the scheme, the path and a
        /// canonical code.
        #[test]
        fn app_links_are_strict(rest in "\\PC{0,20}") {
            let arg = format!("featherplay://join/{rest}");
            if let Some(code) = RoomCode::from_app_link(&arg) {
                let r = rest.strip_suffix('/').unwrap_or(&rest);
                prop_assert_eq!(code.as_str(), r.to_ascii_uppercase());
            }
            prop_assert_eq!(RoomCode::from_app_link(&rest).is_some(), false);
        }

        /// Every number below the count is one code and back; none above it is a code.
        #[test]
        fn codes_and_numbers_go_both_ways(n in any::<u32>()) {
            match RoomCode::from_number(n) {
                Some(code) => {
                    prop_assert!(n < CODE_COUNT);
                    prop_assert_eq!(RoomCode::parse(code.as_str()), Some(code.clone()));
                    prop_assert_eq!(code.to_number(), n);
                }
                None => prop_assert!(n >= CODE_COUNT),
            }
        }

        /// A cleaned name is short, has nothing hidden, no edge spaces, and cleans to itself.
        #[test]
        fn a_cleaned_name_is_short_and_visible(raw in "(\\PC|[\u{0}-\u{1F}\u{AD}\u{200B}-\u{200F}\u{202A}-\u{202E}\u{2066}-\u{2069}\u{FEFF}\u{E000} \t\n]){0,60}") {
            let name = clean_name(&raw);
            prop_assert!(name.chars().count() <= NAME_MAX);
            prop_assert!(!name.chars().any(hidden));
            prop_assert_eq!(name.trim(), name.as_str());
            prop_assert_eq!(clean_name(&name), name.clone());
        }

        /// Any id is a video id only in YouTube's shape.
        #[test]
        fn video_ids_have_youtubes_shape(s in "\\PC{0,14}") {
            let shaped = s.len() == 11 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            prop_assert_eq!(is_video_id(&s), shaped);
        }

        /// Any message that reads is checked without a panic, and a checked state's
        /// position is within its song.
        #[test]
        fn checked_states_stay_in_their_song(id in "[A-Za-z0-9_-]{11}", len in 0u64..1_000_000, pos in any::<u64>()) {
            let msg = RelayMsg::State(RoomState {
                play: PlayState {
                    track: Some(RoomTrack { id, title: "t".into(), artists: vec![], album: None, duration_ms: Some(len), thumbnail: None }),
                    position_ms: pos,
                    playing: true,
                    up_next: vec![],
                },
                age_ms: 0,
            });
            let Some(RelayMsg::State(s)) = msg.checked() else { panic!("kept") };
            prop_assert!(s.play.position_ms <= len);
        }

        /// Whatever is typed, a code that parses is in the canonical form, and parses to
        /// itself.
        #[test]
        fn a_parsed_code_is_canonical(s in "[A-Za-z0-9 /:.-]{0,60}") {
            if let Some(code) = RoomCode::parse(&s) {
                let c = code.as_str().as_bytes();
                prop_assert_eq!(c.len(), 9);
                prop_assert!(c[..4].iter().all(|b| CODE_LETTERS.contains(b)));
                prop_assert_eq!(c[4], b'-');
                prop_assert!(c[5..].iter().all(|b| CODE_DIGITS.contains(b)));
                prop_assert_eq!(RoomCode::parse(code.as_str()), Some(code.clone()));
                prop_assert_eq!(RoomCode::parse(&code.link()), Some(code));
            }
        }

        /// Any text gives a message or nothing, never a panic.
        #[test]
        fn any_text_reads_or_not(s in "\\PC{0,200}") {
            let _ = read_message(&s).and_then(RelayMsg::checked);
        }
    }
}
