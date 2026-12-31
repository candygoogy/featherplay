//! What every OS's tray shares: the icon's events, the menu's entries and labels, the hover
//! text's limits, and the icon's drawings.

use std::io::Read;

use featherplay_core::{live::LiveState, model::RepeatMode, tr};
use flate2::read::DeflateDecoder;

/// Windows keeps 128 UTF-16 units of tooltip, including the terminator.
pub const TOOLTIP_MAX_UTF16: usize = 127;
/// The longest line of hover text, in UTF-16 units: longer ones are cut with "…", so the
/// tooltip stays two lines of a sensible width.
pub const TOOLTIP_LINE_UTF16: usize = 64;

/// What the tray icon reports to the UI thread itself (the window procedure calls the
/// handler on Windows, the D-Bus thread on Linux; it should only post the event on).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// A left click, released at this point of the screen (physical pixels). On Linux, the
    /// desktop's activation of the icon, at the point it gives (in points on Wayland), else
    /// at the pointer, else at 0, 0.
    Click { x: i32, y: i32 },
    /// A double click with the left button (on Linux, a middle click: the desktop's secondary
    /// activation): the app brings back a window hidden to the tray.
    DoubleClick,
    /// A right click: the menu opens.
    Menu,
    /// The pointer came onto the icon or moved over it: the hover text may show. Windows
    /// only.
    Hover,
    /// An entry of the right-click menu was chosen.
    Chose(TrayChoice),
    /// The desktop's tray took the icon again (`true`) or let it go (`false`): on Linux, the
    /// StatusNotifierWatcher came back or went away. Never on Windows.
    Shown(bool),
}

/// What the menu shows: the player's state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    pub title: String,
    pub artist: String,
    pub has_track: bool,
    pub playing: bool,
    pub live: Option<LiveState>,
    pub has_previous: bool,
    pub has_upcoming: bool,
    pub liked: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    /// Shuffle and Repeat aren't the listener's to set now: the host of the room does, say.
    pub fixed: bool,
    /// The desktop lyrics' entries: offered (lyrics are on and the desktop can keep a strip
    /// on top), whether the strip shows, and whether it lets clicks through.
    pub desktop_lyrics: DesktopLyricsMenu,
    /// The sleep timer's submenu; `None` while its setting is off.
    pub sleep: Option<SleepMenu>,
    /// While in a Listen together room: its entry, so a window closed to the tray still says
    /// the room goes on, and leaves it.
    pub room: Option<RoomMenu>,
    /// The language the labels are in (`i18n::selected`): a change sets the entries whose
    /// words never change otherwise, such as Quit.
    pub language: &'static str,
}

impl MenuState {
    pub fn can_previous(&self) -> bool {
        self.live.is_none() || self.has_previous
    }

    pub fn can_next(&self) -> bool {
        self.live.is_none() || self.has_upcoming
    }
}

/// The desktop lyrics' group of the menu: "Desktop lyrics" (checked while the strip shows)
/// and, while it shows, "Lock desktop lyrics" or "Unlock desktop lyrics".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DesktopLyricsMenu {
    pub offered: bool,
    pub on: bool,
    pub locked: bool,
}

impl DesktopLyricsMenu {
    /// The lock entry's label while the strip shows, else `None` (the entry is left out).
    pub fn lock_label(self) -> Option<&'static str> {
        (self.offered && self.on).then(|| {
            if self.locked {
                tr!("Unlock desktop lyrics")
            } else {
                tr!("Lock desktop lyrics")
            }
        })
    }
}

/// Listen together's entry while in a room: End the room for its host, else Leave the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomMenu {
    pub host: bool,
}

impl RoomMenu {
    pub fn label(self) -> &'static str {
        if self.host {
            tr!("End the room")
        } else {
            tr!("Leave the room")
        }
    }
}

/// What the sleep timer's submenu shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SleepMenu {
    pub episode: bool,
    /// Adding time would extend the current timer.
    pub can_extend: bool,
    /// While it runs, the time left: "24 min left", "Fading out".
    pub left: Option<String>,
    /// The end of the current album (`Some(true)`) or other list (`Some(false)`).
    /// `None` hides it (a radio has no end).
    pub list: Option<bool>,
}

/// An entry of the menu that does something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayChoice {
    PlayPause,
    Previous,
    Next,
    Shuffle,
    /// Repeat's submenu.
    RepeatOff,
    RepeatAll,
    RepeatOne,
    Like,
    NotForMe,
    /// Desktop lyrics on or off.
    DesktopLyrics,
    /// The shown strip locked (clicks go through it) or unlocked.
    LockDesktopLyrics,
    /// Leave the Listen together room (the host ends it).
    LeaveRoom,
    Show,
    Quit,
    /// The sleep timer's submenu: pause in 15, 30, 45 or 60 minutes, at the end of the song
    /// or of the list, 15 minutes more, off.
    Sleep15,
    Sleep30,
    Sleep45,
    Sleep60,
    SleepSongEnd,
    SleepListEnd,
    SleepAdd,
    SleepOff,
}

impl TrayChoice {
    const ALL: [TrayChoice; 22] = [
        TrayChoice::PlayPause,
        TrayChoice::Previous,
        TrayChoice::Next,
        TrayChoice::Shuffle,
        TrayChoice::RepeatOff,
        TrayChoice::RepeatAll,
        TrayChoice::RepeatOne,
        TrayChoice::Like,
        TrayChoice::NotForMe,
        TrayChoice::DesktopLyrics,
        TrayChoice::LockDesktopLyrics,
        TrayChoice::LeaveRoom,
        TrayChoice::Show,
        TrayChoice::Quit,
        TrayChoice::Sleep15,
        TrayChoice::Sleep30,
        TrayChoice::Sleep45,
        TrayChoice::Sleep60,
        TrayChoice::SleepSongEnd,
        TrayChoice::SleepListEnd,
        TrayChoice::SleepAdd,
        TrayChoice::SleepOff,
    ];

    /// The entry's muda id.
    pub fn id(self) -> &'static str {
        match self {
            TrayChoice::PlayPause => "play-pause",
            TrayChoice::Previous => "previous",
            TrayChoice::Next => "next",
            TrayChoice::Shuffle => "shuffle",
            TrayChoice::RepeatOff => "repeat-off",
            TrayChoice::RepeatAll => "repeat-all",
            TrayChoice::RepeatOne => "repeat-one",
            TrayChoice::Like => "like",
            TrayChoice::NotForMe => "not-for-me",
            TrayChoice::DesktopLyrics => "desktop-lyrics",
            TrayChoice::LockDesktopLyrics => "lock-desktop-lyrics",
            TrayChoice::LeaveRoom => "leave-room",
            TrayChoice::Show => "show",
            TrayChoice::Quit => "quit",
            TrayChoice::Sleep15 => "sleep-15",
            TrayChoice::Sleep30 => "sleep-30",
            TrayChoice::Sleep45 => "sleep-45",
            TrayChoice::Sleep60 => "sleep-60",
            TrayChoice::SleepSongEnd => "sleep-song-end",
            TrayChoice::SleepListEnd => "sleep-list-end",
            TrayChoice::SleepAdd => "sleep-add",
            TrayChoice::SleepOff => "sleep-off",
        }
    }

    /// The entry of a muda id, if it's one of these.
    pub fn from_id(id: &str) -> Option<TrayChoice> {
        TrayChoice::ALL.into_iter().find(|c| c.id() == id)
    }
}

/// The longest first line, in UTF-16 units.
pub const HEADER_UTF16: usize = 48;

/// The labels and states that follow the player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Labels {
    /// The grey first line, ready for a Win32 menu ("&" doubled).
    pub header: String,
    pub play: &'static str,
    pub can_play: bool,
    pub can_previous: bool,
    pub can_next: bool,
    pub like: &'static str,
    pub liked: bool,
    /// Whether the rating controls work.
    pub controls: bool,
    pub order: OrderLabels,
    /// The sleep timer's submenu, while its setting is on.
    pub sleep: Option<SleepLabels>,
}

/// Shuffle's entry and Repeat's submenu. Both say what is set even while they are greyed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderLabels {
    pub shuffle: bool,
    /// "Repeat", or while it is on "Repeat · The list".
    pub item: String,
    pub repeat: RepeatMode,
    pub enabled: bool,
    pub offer_one: bool,
}

impl OrderLabels {
    fn new(s: &MenuState) -> Self {
        let name = tr!("Repeat");
        let repeat = s.repeat.for_playback(s.live.is_some());
        let said = match repeat {
            RepeatMode::Off => None,
            RepeatMode::All => Some(tr!("The list")),
            RepeatMode::One => Some(tr!("This song")),
        };
        Self {
            shuffle: s.shuffle,
            item: said.map_or(name.into(), |said| format!("{name} · {said}")),
            repeat,
            offer_one: s.live.is_none(),
            enabled: s.has_track && !s.fixed,
        }
    }

    /// The submenu's entries, and which one is ticked.
    pub fn entries(&self) -> [(TrayChoice, &'static str, bool); 3] {
        let is = |mode| self.repeat == mode;
        [
            (TrayChoice::RepeatOff, tr!("Off"), is(RepeatMode::Off)),
            (TrayChoice::RepeatAll, tr!("The list"), is(RepeatMode::All)),
            (TrayChoice::RepeatOne, tr!("This song"), is(RepeatMode::One)),
        ]
    }
}

/// The sleep timer's submenu as the menus show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SleepLabels {
    /// "Sleep timer", or while it runs "Sleep timer · 24 min left".
    pub item: String,
    /// Greyed with nothing playing, unless it runs.
    pub enabled: bool,
    /// Choice, label and whether the entry is enabled. `None` is a separator.
    pub entries: Vec<Option<(TrayChoice, &'static str, bool)>>,
}

/// The labels for the player's state `s`.
pub fn labels(s: &MenuState) -> Labels {
    let sleep = s.sleep.as_ref().map(|m| sleep_labels(m, s.has_track));
    let order = OrderLabels::new(s);
    if !s.has_track {
        return Labels {
            header: tr!("Nothing playing").into(),
            play: tr!("Play"),
            can_play: false,
            can_previous: false,
            can_next: false,
            like: tr!("Like"),
            liked: false,
            controls: false,
            order,
            sleep,
        };
    }
    Labels {
        header: header(&s.title, &s.artist),
        play: match s.live {
            Some(LiveState::Paused) => tr!("Resume live"),
            Some(LiveState::Ended) => tr!("Station ended"),
            Some(LiveState::NoLongerLive) => tr!("No longer live"),
            Some(state) if state.stopped() => tr!("Try again"),
            _ if s.playing => tr!("Pause"),
            _ => tr!("Play"),
        },
        can_play: !s.live.is_some_and(LiveState::ended),
        can_previous: s.can_previous(),
        can_next: s.can_next(),
        like: if s.liked { tr!("Liked") } else { tr!("Like") },
        liked: s.liked,
        controls: true,
        order,
        sleep,
    }
}

/// The sleep timer's submenu: while it runs, Add 15 min and Turn off first; then the times,
/// and the song's and the list's end.
fn sleep_labels(m: &SleepMenu, has_track: bool) -> SleepLabels {
    let mut entries = Vec::new();
    let item = |choice, text| Some((choice, text, choice != TrayChoice::SleepAdd || m.can_extend));
    if m.left.is_some() {
        entries.push(item(TrayChoice::SleepAdd, tr!("Add 15 min")));
        entries.push(item(TrayChoice::SleepOff, tr!("Turn off")));
        entries.push(None);
    }
    entries.extend([
        item(TrayChoice::Sleep15, tr!("Pause in 15 min")),
        item(TrayChoice::Sleep30, tr!("Pause in 30 min")),
        item(TrayChoice::Sleep45, tr!("Pause in 45 min")),
        item(TrayChoice::Sleep60, tr!("Pause in 1 hour")),
        None,
        item(
            TrayChoice::SleepSongEnd,
            if m.episode {
                tr!("Pause at the end of this episode")
            } else {
                tr!("Pause at the end of this song")
            },
        ),
    ]);
    let list = match m.list {
        Some(true) => Some(tr!("Pause at the end of this album")),
        Some(false) => Some(tr!("Pause at the end of this list")),
        None => None,
    };
    entries.extend(list.map(|text| item(TrayChoice::SleepListEnd, text)));
    SleepLabels {
        item: match &m.left {
            Some(left) => tr!("Sleep timer · {}", left),
            None => tr!("Sleep timer").into(),
        },
        enabled: has_track || m.left.is_some(),
        entries,
    }
}

/// The menu's first line as plain text, for a menu that shows "&" as it is: `labels`'s
/// header without the "&" doubled.
pub fn header_text(s: &MenuState) -> String {
    if s.has_track {
        one_line_header(&s.title, &s.artist)
    } else {
        tr!("Nothing playing").into()
    }
}

/// "title (artist)" on one line within `HEADER_UTF16` (`one_line_header`), and "&" doubled
/// so Windows shows it rather than underlining the next letter.
fn header(title: &str, artist: &str) -> String {
    one_line_header(title, artist).replace('&', "&&")
}

/// "title (artist)" on one line within `HEADER_UTF16`, each cut with "…" as needed (the
/// artist keeps two fifths of the room).
fn one_line_header(title: &str, artist: &str) -> String {
    let one_line = |s: &str| s.replace(['\r', '\n', '\t'], " ").trim().to_string();
    let (title, artist) = (one_line(title), one_line(artist));
    if artist.is_empty() {
        ellipsize(&title, HEADER_UTF16)
    } else {
        // " (" and ")".
        let room = HEADER_UTF16 - 3;
        let (t, a) = (utf16_len(&title), utf16_len(&artist));
        let artist_room = if t + a <= room {
            a
        } else {
            a.min(room.saturating_sub(t).max(room * 2 / 5))
        };
        format!(
            "{} ({})",
            ellipsize(&title, room - artist_room),
            ellipsize(&artist, artist_room)
        )
    }
}

/// The sizes `build.rs` renders the tray icon at, in order.
const ICON_SIZES: [u32; 7] = [16, 20, 24, 32, 40, 48, 64];
/// The colour Tri-vane, for a dark taskbar and (the play on a crimson ring) a light one:
/// every size's RGBA in turn, deflated by `build.rs` (41 KB each raw, mostly transparent).
const ICON_DARK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tray-dark.rgba.deflate"));
const ICON_LIGHT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tray-light.rgba.deflate"));

/// The tray icon's drawings for a dark taskbar, or a `light` one: each size of `ICON_SIZES`
/// with its straight-alpha RGBA, smallest first.
pub(crate) fn drawings(light: bool) -> Vec<(u32, Vec<u8>)> {
    let mut all = Vec::new();
    DeflateDecoder::new(if light { ICON_LIGHT } else { ICON_DARK })
        .read_to_end(&mut all)
        .expect("build.rs deflates the tray icons");
    let mut rest = all.as_slice();
    ICON_SIZES
        .iter()
        .map(|&px| {
            let (one, more) = rest.split_at((px * px * 4) as usize);
            rest = more;
            (px, one.to_vec())
        })
        .collect()
}

/// The length of `s` in UTF-16 units, as Windows counts it.
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s` in at most `max` UTF-16 units, ending in "…" when it had to be cut.
pub fn ellipsize(s: &str, max: usize) -> String {
    if utf16_len(s) <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    format!("{}…", cut_utf16(s, max - 1).trim_end())
}

/// `s` cut to at most `max` UTF-16 units, on a character boundary.
pub fn cut_utf16(s: &str, max: usize) -> &str {
    let mut units = 0;
    let end = s
        .char_indices()
        .find(|(_, c)| {
            units += c.len_utf16();
            units > max
        })
        .map_or(s.len(), |(i, _)| i);
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(title: &str, artist: &str, playing: bool, liked: bool) -> MenuState {
        MenuState {
            title: title.into(),
            artist: artist.into(),
            has_track: true,
            playing,
            liked,
            ..MenuState::default()
        }
    }

    #[test]
    fn only_a_confirmed_end_disables_play_and_leaves_next_alone() {
        let mut s = state("Radio", "Studio", false, false);
        for (live, label, enabled) in [
            (LiveState::Paused, "Resume live", true),
            (LiveState::Offline, "Try again", true),
            (LiveState::Ended, "Station ended", false),
            (LiveState::NoLongerLive, "No longer live", false),
        ] {
            s.live = Some(live);
            let menu = labels(&s);
            assert_eq!(menu.play, label);
            assert_eq!(menu.can_play, enabled);
            assert!(!menu.can_previous);
            assert!(menu.controls);
        }
    }

    #[test]
    fn the_lock_entry_shows_only_while_the_strip_does_and_says_what_it_will_do() {
        let menu = |offered, on, locked| DesktopLyricsMenu {
            offered,
            on,
            locked,
        };
        assert_eq!(menu(true, false, false).lock_label(), None);
        assert_eq!(menu(false, true, true).lock_label(), None, "not offered");
        assert_eq!(
            menu(true, true, false).lock_label(),
            Some("Lock desktop lyrics")
        );
        assert_eq!(
            menu(true, true, true).lock_label(),
            Some("Unlock desktop lyrics")
        );
    }

    #[test]
    fn the_labels_follow_the_players_state() {
        // (case, state, header, play, like, liked, controls)
        let cases = [
            (
                "playing offers Pause and names the song",
                state("faceplant", "LØLØ", true, false),
                "faceplant (LØLØ)",
                "Pause",
                "Like",
                false,
                true,
            ),
            (
                "paused offers Play",
                state("T", "A", false, false),
                "T (A)",
                "Play",
                "Like",
                false,
                true,
            ),
            (
                "a liked song is checked and says Liked",
                state("T", "A", true, true),
                "T (A)",
                "Pause",
                "Liked",
                true,
                true,
            ),
            (
                "with nothing loaded the controls rest",
                MenuState::default(),
                "Nothing playing",
                "Play",
                "Like",
                false,
                false,
            ),
        ];
        for (case, s, header, play, like, liked, controls) in cases {
            let expected = Labels {
                header: header.into(),
                play,
                can_play: controls,
                can_previous: controls,
                can_next: controls,
                like,
                liked,
                controls,
                order: OrderLabels::new(&s),
                sleep: None,
            };
            assert_eq!(labels(&s), expected, "{case}");
        }
    }

    #[test]
    fn shuffle_and_repeat_say_what_is_set_also_where_they_cannot_be_changed() {
        for (mode, item) in [
            (RepeatMode::Off, "Repeat"),
            (RepeatMode::All, "Repeat · The list"),
            (RepeatMode::One, "Repeat · This song"),
        ] {
            for (has_track, fixed) in [(true, false), (true, true), (false, false)] {
                let order = labels(&MenuState {
                    has_track,
                    fixed,
                    shuffle: true,
                    repeat: mode,
                    ..MenuState::default()
                })
                .order;
                assert_eq!((order.item.as_str(), order.shuffle), (item, true));
                assert_eq!(order.enabled, has_track && !fixed, "{has_track}, {fixed}");
                let ticked = order.entries().map(|(.., ticked)| ticked);
                assert_eq!(ticked.iter().filter(|on| **on).count(), 1);
                assert!(ticked[mode as usize], "{mode:?}");
            }
        }
    }

    #[test]
    fn the_sleep_timer_shows_only_while_its_setting_is_on() {
        assert_eq!(labels(&state("T", "A", true, false)).sleep, None);
        let s = MenuState {
            sleep: Some(SleepMenu {
                episode: false,
                can_extend: false,
                left: None,
                list: Some(false),
            }),
            ..state("T", "A", true, false)
        };
        let sleep = labels(&s).sleep.expect("the submenu");
        assert_eq!(sleep.item, "Sleep timer");
        assert!(sleep.enabled);
        assert_eq!(sleep.entries.len(), 7);
        assert_eq!(
            sleep.entries.last(),
            Some(&Some((
                TrayChoice::SleepListEnd,
                "Pause at the end of this list",
                true
            )))
        );
    }

    #[test]
    fn a_running_sleep_timer_says_whats_left_and_offers_more_and_off() {
        let mut s = MenuState {
            sleep: Some(SleepMenu {
                episode: false,
                can_extend: true,
                left: Some("24 min left".into()),
                list: None,
            }),
            ..MenuState::default()
        };
        let sleep = labels(&s).sleep.expect("the submenu");
        assert_eq!(sleep.item, "Sleep timer · 24 min left");
        // Nothing playing, but it runs: it can still be turned off.
        assert!(sleep.enabled);
        assert_eq!(
            sleep.entries[0],
            Some((TrayChoice::SleepAdd, "Add 15 min", true))
        );
        assert_eq!(
            sleep.entries[1],
            Some((TrayChoice::SleepOff, "Turn off", true))
        );
        // A radio: no list's end.
        assert!(
            !sleep
                .entries
                .iter()
                .any(|e| matches!(e, Some((TrayChoice::SleepListEnd, ..))))
        );
        let timer = s.sleep.as_mut().unwrap();
        timer.left = Some("720 min left".into());
        timer.can_extend = false;
        let capped = labels(&s).sleep.unwrap();
        assert_eq!(
            capped.entries[0],
            Some((TrayChoice::SleepAdd, "Add 15 min", false))
        );
        assert_eq!(capped.entries[1], sleep.entries[1]);
    }

    #[test]
    fn the_header_is_title_then_artist_on_one_line_with_ampersands_doubled() {
        // (case, title, artist, header)
        let cases = [
            (
                "without an artist the title stands alone",
                "Title",
                "",
                "Title",
            ),
            (
                "an ampersand shows as itself, not as a shortcut",
                "Rock & Roll",
                "A&B",
                "Rock && Roll (A&&B)",
            ),
            (
                "a title keeps to one line",
                "Two\nlines\tand a tab",
                "A",
                "Two lines and a tab (A)",
            ),
        ];
        for (case, title, artist, header) in cases {
            let l = labels(&state(title, artist, true, false));
            assert_eq!(l.header, header, "{case}");
        }
    }

    #[test]
    fn a_long_title_is_cut_and_keeps_the_artist() {
        let title = "Very long title ".repeat(8);
        let long = "x".repeat(100);
        for (title, artist, end) in [(&title, "LØLØ", "… (LØLØ)"), (&long, long.as_str(), "…)")]
        {
            let header = labels(&state(title, artist, true, false)).header;
            assert!(utf16_len(&header) <= HEADER_UTF16, "{header}");
            assert!(header.ends_with(end), "{header}");
        }
    }

    #[test]
    fn every_choice_comes_back_from_its_id() {
        for c in TrayChoice::ALL {
            assert_eq!(TrayChoice::from_id(c.id()), Some(c));
        }
        assert_eq!(TrayChoice::from_id("header"), None);
    }

    #[test]
    fn cut_keeps_short_text_whole_and_never_splits_a_surrogate_pair() {
        let cases = [
            (
                "short text stays whole",
                "featherplay",
                TOOLTIP_MAX_UTF16,
                "featherplay",
            ),
            // "𝄞" is two UTF-16 units: with room for three, the second one doesn't fit.
            ("a surrogate pair stays whole", "a𝄞𝄞", 3, "a𝄞"),
        ];
        for (case, text, max, cut) in cases {
            assert_eq!(cut_utf16(text, max), cut, "{case}");
        }
    }
}
