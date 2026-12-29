//! Every setting, once. The page, the search, the suggestions in the music
//! search and the tests all go through this list. What a row holds is in
//! `rows`, by its name.

use featherplay_platform::{Feature, supports};
use featherplay_store::{ColourTheme, Settings};

use super::State;
#[cfg(not(feature = "probe"))]
use super::update::downloads;
use crate::ui::parts::Glyph;

#[cfg(feature = "probe")]
fn downloads() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Playback,
    Sound,
    Lyrics,
    Scrobbling,
    Discord,
    Look,
    General,
    Keyboard,
    Network,
    Account,
    About,
}

/// A question and its answer.
pub(super) type Asked = [&'static str; 2];

pub(super) struct Entry {
    pub name: &'static str,
    /// What it does, unless its state says more.
    pub text: &'static str,
    /// A question about it with its answer, beside the form or under the row.
    pub asks: Option<Asked>,
    /// The rest of it, for whoever opens it.
    pub more: &'static str,
    /// That rest is what goes to somebody else.
    pub sent: bool,
    /// What people type for it, besides what it says.
    pub words: &'static str,
    /// The setting that has to be on for this one to do anything.
    pub under: &'static str,
    /// It stands under that one and can be used without it.
    pub free: bool,
}

const fn row(name: &'static str) -> Entry {
    Entry {
        name,
        text: "",
        more: "",
        sent: false,
        asks: None,
        words: "",
        under: "",
        free: false,
    }
}

impl Entry {
    const fn text(self, text: &'static str) -> Self {
        Self { text, ..self }
    }

    const fn asks(self, question: &'static str, answer: &'static str) -> Self {
        Self {
            asks: Some([question, answer]),
            ..self
        }
    }

    const fn more(self, more: &'static str) -> Self {
        Self { more, ..self }
    }

    const fn sent(self, more: &'static str) -> Self {
        Self {
            more,
            sent: true,
            ..self
        }
    }

    const fn words(self, words: &'static str) -> Self {
        Self { words, ..self }
    }

    const fn under(self, under: &'static str) -> Self {
        Self { under, ..self }
    }

    const fn within(self, under: &'static str) -> Self {
        Self {
            under,
            free: true,
            ..self
        }
    }
}

pub(super) struct Group {
    /// None for rows that need no name over them.
    pub name: &'static str,
    /// What cannot be taken back keeps away from the rest.
    pub apart: bool,
    pub rows: &'static [Entry],
    /// What holds for all of them, under their panel.
    pub note: &'static str,
}

const GROUP: Group = Group {
    name: "",
    apart: false,
    rows: &[],
    note: "",
};

pub(super) struct Section {
    pub tab: Tab,
    pub name: &'static str,
    /// What is in it, under its name where the list has the room.
    pub hint: &'static str,
    pub glyph: Glyph,
    /// Whether a line stands before it in the list of sections.
    pub starts: bool,
    /// The question somebody comes with, before they are at one of its rows.
    pub asks: Option<Asked>,
    pub groups: &'static [Group],
}

pub(super) const LOGIN: &str = if cfg!(windows) {
    "Start when you sign in to Windows"
} else {
    "Start when you log in"
};
pub(super) const HOTKEYS: &str = "Global hotkeys";
pub(super) const DISLIKED: &str = /* tr */ "Skip songs marked “Not for me”";
pub(super) const DEVICE_CHANGE: &str = "Keep playing when the output device changes";
pub(super) const CORNER: &str = /* tr */ "Mini player opens at";
pub(super) const AWAKE: &str = "Keep the PC awake while playing on a speaker";

pub(super) const ROOM_CONTROL: &str = /* tr */ "Who can pause and skip in your rooms";
pub(super) const ROOM_SKIP: &str = "Skip songs most guests can't hear";

pub(super) const COUNT: usize = 11;

pub(super) static SECTIONS: [Section; COUNT] = [
    Section {
        tab: Tab::Playback,
        name: "Playback",
        hint: /* tr */ "Autoplay, skips, crossfade",
        glyph: Glyph::Playback,
        starts: false,
        asks: Some([
            /* tr */ "What happens at the end of a list?",
            /* tr */ "With Repeat off, Autoplay looks for songs like the last one. Turn Autoplay off to start the list again.",
        ]),
        groups: &[
            Group { name: /* tr */ "What plays", rows: &[
                row("Prefer song versions")
                    .text("The song in place of its music video, if there is one.")
                        .asks(
                            /* tr */ "Why does a song have an intro?",
                            /* tr */ "Music videos sometimes include dialogue or skits. If you're listening to a video, SponsorBlock can skip intros and outros that listeners have marked.",
                        ),
                row("Autoplay similar songs when a list ends")
                        .asks(
                            /* tr */ "What if Repeat is on?",
                            /* tr */ "“Repeat the list” plays what you chose again, a radio or a single song too, and adds nothing. “Repeat this song” keeps playing the current song.",
                        ),
                row("SponsorBlock")
                    .text("Skips marked intros and outros in music videos.")
                        .asks(
                            /* tr */ "Who chooses what to skip?",
                            /* tr */ "SponsorBlock listeners mark the start and end of each part. An unmarked intro still plays.",
                        )
                        .words("skip non-music parts intros outros"),
            ], ..GROUP },
            Group { name: /* tr */ "Songs to skip", rows: &[
                row("Skip non-music in radio")
                    .text("No user uploads or podcasts in radio and autoplay.")
                        .asks(
                            /* tr */ "What about my playlists?",
                            /* tr */ "This filter only affects radio and Autoplay. You can still pick a podcast or an upload from a playlist.",
                        )
                        .words("filters no rádio"),
                row(DISLIKED)
                    .text("In playlists, albums and radio.")
                        .asks(
                            /* tr */ "Prefer to skip an artist?",
                            /* tr */ "Block the artist from a song's menu or the artist's page. You can undo that under Blocked artists.",
                        )
                        .words("filters dislike disliked"),
                row("Skip explicit songs")
                    .text("In playlists, albums and radio. Lists dim them.")
                        .asks(
                            /* tr */ "Why is a song dimmed?",
                            /* tr */ "You can still choose the song yourself. Songs by blocked artists also appear dimmed.",
                        )
                        .words("filters"),
                row("Blocked artists")
                    .text("Skipped, and dimmed in lists.")
                        .asks(
                            /* tr */ "How do I add an artist?",
                            /* tr */ "Open the artist's page or the menu on one of their songs. Come back here to remove them from the list.",
                        )
                        .words("filters unblock"),
            ], ..GROUP },
            Group { name: /* tr */ "Between songs", rows: &[
                row("Skip silence")
                    .text("Before a song starts and after it ends.")
                        .asks(
                            /* tr */ "Listening to live recordings?",
                            /* tr */ "Choose Start and end to keep pauses inside the recording. Everywhere shortens those pauses when they last at least two seconds.",
                        ),
                row("Crossfade")
                    .text("The end of a song fades into the next.")
                        .asks(
                            /* tr */ "Why didn't the songs blend?",
                            /* tr */ "The player skips the automatic fade when it recognises both songs as part of the same album. For manual changes, turn on Fade on skip.",
                        )
                        .words("crossfade gapless transition"),
                row("Fade on skip")
                    .text("Applies to Next, Previous and picking a song.")
                        .asks(
                            /* tr */ "How long is a manual fade?",
                            /* tr */ "When you skip during playback, the fade lasts up to two seconds, even if you've set a longer Crossfade.",
                        )
                        .words("crossfade gapless transition")
                        .under("Crossfade"),
            ], ..GROUP },
            Group { name: /* tr */ "Speed and volume", rows: &[
                row("Playback speed")
                    .text("Shown in the bar unless it's 1×.")
                        .asks(
                            /* tr */ "Back to normal speed",
                            /* tr */ "Choose 1× to play at the recorded speed and clear the speed indicator from the bar.",
                        ),
                row("Pitch follows speed")
                    .text("Slower songs sound lower, faster songs higher.")
                        .asks(
                            /* tr */ "Does this affect podcasts?",
                            /* tr */ "No. Episodes keep their original pitch at every speed.",
                        ),
                row("Volume step")
                    .text("For the wheel and the Up and Down keys.")
                        .asks(
                            /* tr */ "Fine volume control",
                            /* tr */ "With a 5% step, two presses of the Up key take the volume from 30% to 40%.",
                        ),
            ], ..GROUP },
            Group { name: /* tr */ "At night", rows: &[
                row("Sleep timer")
                    .text("Adds a timer to More in the player bar.")
                        .asks(
                            /* tr */ "When does the countdown start?",
                            /* tr */ "The countdown starts when you choose a time. When it ends, the music pauses.",
                        ),
                row("Fade out")
                    .text("How long the music fades before it pauses.")
                        .asks(
                            /* tr */ "A quieter ending",
                            /* tr */ "A longer fade starts turning the volume down earlier. The timer still decides when the music pauses.",
                        )
                        .words("sleep timer")
                        .under("Sleep timer"),
            ], ..GROUP },
            Group { name: /* tr */ "With friends", rows: &[
                row("Listen together")
                    .text("The same song at the same moment. Start a room, or join one.")
                        .asks(
                            /* tr */ "Joining a friend",
                            /* tr */ "Open Listen together and choose to join their room. To invite people to your own session, start a room instead.",
                        )
                    .words("rooms name privacy relay"),
                row(ROOM_CONTROL)
                    .text("Anyone can still pause for themselves.")
                    .words("listen together host friends"),
                row(ROOM_SKIP)
                    .text("If off, guests who can't hear a song wait for the next one.")
                    .words("listen together country unavailable someone algum participante"),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::Sound,
        name: "Sound",
        hint: /* tr */ "Volume, equalizer, output",
        glyph: Glyph::Volume,
        starts: false,
        asks: Some([
            /* tr */ "Which volume setting?",
            /* tr */ "If one song is louder than the next, match song volumes. If the chorus drowns out a quiet verse, try Light under Even out loudness.",
        ]),
        groups: &[
            Group { name: "Volume", rows: &[
                row("Match song volumes")
                        .asks(
                            /* tr */ "What happens to quiet songs?",
                            /* tr */ "Matching turns louder songs down. To hear quiet passages within a single song more clearly, try Even out loudness.",
                        )
                        .text("Turns louder songs down to the same level, as YouTube Music's own player does.")
                        .words("volume normalization normalisation loudness replaygain tracks"),
                row("Even out loudness")
                    .text("Quiet parts up, loud parts down.")
                        .asks(
                            /* tr */ "Listening in a noisy room?",
                            /* tr */ "Try Light first. Strong brings the quietest and loudest parts closer together, so the music loses more of its dynamics.",
                        )
                        .words("compressor dynamic range"),
            ], ..GROUP },
            Group { name: "Equalizer", rows: &[
                row("Equalizer")
                        .asks(
                            /* tr */ "Adjust one band",
                            /* tr */ "Low notes are on the left, high notes on the right. Drag a handle or use Up and Down to adjust just that band. Home returns it to 0 dB. The curve becomes Custom.",
                        )
                        .words("equalizer eq bass treble 60 hz 250 hz 1 khz 4 khz 12 khz"),
            ], note: /* tr */ "Boosts turn the overall level down a little, so nothing distorts.", ..GROUP },
            Group { name: /* tr */ "Left and right", rows: &[
                row("Mono")
                    .text("Both channels in each ear, and on speakers.")
                        .asks(
                            /* tr */ "Using one earbud?",
                            /* tr */ "In stereo, an instrument might only play on the side you're missing. Mono lets you hear it on either side.",
                        )
                        .words("accessibility"),
                row("Balance")
                        .asks(
                            /* tr */ "Centre the sound",
                            /* tr */ "Press Home on the slider or drag it to Centre to hear both sides at full volume.",
                        )
                        .words("accessibility left right"),
            ], ..GROUP },
            Group { name: "Where it plays", rows: &[
                row("Output device")
                        .asks(
                            /* tr */ "Where's my speaker?",
                            /* tr */ "Turn on Find speakers on the network, then open Play on to look for speakers and TVs.",
                        )
                        .words("speakers headphones sound card"),
                row(DEVICE_CHANGE)
                    .text("Goes on through the system default.")
                        .asks(
                            /* tr */ "Changing headphones?",
                            /* tr */ "Leave this off to pause before switching to another output. If no output is available, playback pauses either way.",
                        )
                        .words("unplug disconnect bluetooth headphones speakers default device pause"),
                row("Streaming quality")
                    .text("High sounds better and uses about the same data.")
                        .asks(
                            /* tr */ "Which format will I hear?",
                            /* tr */ "High tries Opus first and falls back to AAC. Standard uses AAC. Songs already loaded keep their quality.",
                        ),
                row("Find speakers on the network")
                    .text("DLNA speakers and TVs, in Play on. Experimental.")
                        .asks(
                            /* tr */ "When does scanning run?",
                            /* tr */ "With this on, the player looks for speakers and TVs while Play on is open. Closing the menu stops further scans.",
                        )
                        .words("dlna tv cast play on"),
                row(AWAKE)
                    .text("The music comes from this PC. Sleep would stop it.")
                        .asks(
                            /* tr */ "Why keep this PC awake?",
                            /* tr */ "The speaker still needs a stream from this PC. If the PC sleeps, the speaker loses its source.",
                        )
                        .under("Find speakers on the network"),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::Lyrics,
        name: "Lyrics",
        hint: /* tr */ "Words, timing, translations",
        glyph: Glyph::Lyrics,
        starts: false,
        asks: None,
        groups: &[
            Group { name: "", rows: &[
                row("Show lyrics")
                    .text("Off hides them everywhere, and none are looked up."),
            ], ..GROUP },
            Group { name: "Finding lyrics", rows: &[
                row("Look up synced lyrics on LRCLIB")
                    .text("Lines that follow the song.")
                    .sent("While lyrics are on screen, LRCLIB gets the song's title, artist, album and length. Turning this off still allows lyrics timed by the word.")
                        .under("Show lyrics"),
                row("Lyrics timed by the word")
                    .text("Asks Unison (Better Lyrics) and uses word timings from LRCLIB when available.")
                    .sent("Each word lights up as it's sung. Unison gets the video ID when lyrics are shown or shared on Discord. If it can't match a music video, it also gets the title, artist, album and length. Turn this off to stop requests to Unison.")
                        .under("Show lyrics"),
            ], ..GROUP },
            Group { name: "Translation", rows: &[
                row("Translate")
                    .text("Shows a translation below each line.")
                    .sent("Google Translate gets the first eight lines while lyrics are on screen, then the rest unless it detects your chosen language.")
                        .under("Show lyrics"),
                row("Translation language")
                    .text("You can choose a language before turning on Translate.")
                        .within("Translate"),
                row("Romanize")
                    .text("Shows Japanese, Korean and other languages in Latin letters.")
                    .sent("If there's no matching romanization, lines in other scripts go to Google Translate while lyrics are on screen, even when Translate is off.")
                        .under("Show lyrics"),
            ], ..GROUP },
            Group { name: ON_SCREEN, rows: &[
                row("Text size")
                    .text("Beside the song and in the whole window.")
                        .under("Show lyrics"),
                row("Lyrics glow and depth")
                    .text("The sung words glow, the lines around them blur.")
                    .more("Point at the lines or scroll, and they come into focus.")
                        .under("Show lyrics"),
                row("Mini player lyrics")
                    .text("Synced lines inside the mini player.")
                        .under("Show lyrics"),
                row("Desktop lyrics")
                    .text("The sung line in a strip above your other apps.")
                    .more("Drag it where you like. Lock it to let clicks through.")
                        .words("karaoke overlay floating strip")
                        .under("Show lyrics"),
                row("Lock desktop lyrics")
                    .text("Clicks go through to what is behind.")
                        .under("Desktop lyrics"),
                row("Desktop lyrics size").under("Desktop lyrics"),
            ], ..GROUP },
            Group { name: "", apart: true, rows: &[
                row("Reset lyrics settings")
                    .text("Text size, desktop lyrics, and the timing and lyrics you chose for songs.")
                        .under("Show lyrics"),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::Scrobbling,
        name: "Scrobbling",
        hint: /* tr */ "Last.fm and ListenBrainz",
        glyph: Glyph::Scrobble,
        starts: true,
        asks: Some([
            /* tr */ "Where do my plays go?",
            /* tr */ "Last.fm and ListenBrainz each have a switch. Listening stats can count plays on this PC even with Scrobble off.",
        ]),
        groups: &[
            Group { name: /* tr */ "What's sent", rows: &[
                row("Scrobble")
                    .text("Sends a song after half of it, or 4 minutes.")
                        .asks(
                            /* tr */ "Which services get a play?",
                            /* tr */ "Only the profiles connected and enabled below. Listening stats can keep counting locally even with Scrobble off.",
                        ),
                row("Scrobble other media")
                    .text("User uploads and podcasts too.")
                        .asks(
                            /* tr */ "Only want music on your profile?",
                            /* tr */ "Leave this off to send songs and official music videos without including podcasts or user uploads.",
                        )
                        .under("Scrobble"),
                row("Use alternative titles")
                    .text("The video's original title, not the translated one.")
                        .asks(
                            /* tr */ "Which title reaches my profile?",
                            /* tr */ "If the original title is missing, the player uses the title shown here. For videos, it can also remove “(Lyrics)” from the end.",
                        )
                        .under("Scrobble"),
                row("Use alternative artists")
                    .text("The artist as the label spells it.")
                        .asks(
                            /* tr */ "What if several artists are listed?",
                            /* tr */ "The player uses the first video tag when available. With no tag or with this off, it uses the first artist listed here.",
                        )
                        .under("Scrobble"),
            ], ..GROUP },
            Group { name: /* tr */ "Where to", rows: &[
                row("Scrobble to Last.fm")
                        .asks(
                            /* tr */ "Taking a break from Last.fm?",
                            /* tr */ "Once connected, switch it off to pause submissions and keep the connection. Disconnect if you want to sign in again next time.",
                        ).words("last fm connect disconnect services"),
                row("Last.fm API settings")
                    .text("featherplay's API account is in use.")
                        .asks(
                            /* tr */ "Do I need my own key?",
                            /* tr */ "If you're using featherplay's API account, you can keep it. Saving your own key signs you out of Last.fm.",
                        )
                        .words("api key shared secret chave segredo compartilhado").within("Scrobble to Last.fm"),
                row("Scrobble to ListenBrainz")
                        .asks(
                            /* tr */ "Where's my user token?",
                            /* tr */ "Open your ListenBrainz settings and copy your user token. You can pause submissions later without removing it.",
                        )
                    .words("listenbrainz user token connect disconnect services"),
            ], ..GROUP },
            Group { name: /* tr */ "Kept on this PC", rows: &[
                row("Listening stats")
                    .text("Counts your plays. Nothing is sent.")
                        .asks(
                            /* tr */ "Where are the counts?",
                            /* tr */ "Open Stats in the sidebar, or look on artist and album pages and in a song's menu. Turning this off hides the counts and stops recording plays.",
                        ),
                row("Stats")
                        .asks(
                            /* tr */ "Missing earlier plays?",
                            /* tr */ "If you used ListenBrainz before featherplay, you can bring those plays into your stats under Past listens.",
                        )
                        .text("Your songs, artists and hours.")
                        .under("Listening stats"),
                row("Past listens")
                        .asks(
                            /* tr */ "Can I undo an import?",
                            /* tr */ "Choose Take them out to remove all imported plays from your local stats. Plays recorded here stay.",
                        )
                        .words("import listenbrainz bring in")
                        .under("Listening stats"),
            ], ..GROUP },
            Group { name: "", apart: true, rows: &[
                row("Clear listening stats")
                    .text("Removes every play kept here. Sent scrobbles stay.")
                        .asks(
                            /* tr */ "Only want to hide the counts?",
                            /* tr */ "Turn off Listening stats to hide them and stop counting. Clearing removes the plays stored here.",
                        ),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::Discord,
        name: "Discord",
        hint: /* tr */ "Activity and privacy",
        glyph: Glyph::Chat,
        starts: false,
        asks: None,
        groups: &[
            Group { name: "", rows: &[
                row("Discord status")
                    .text("Friends see the song you're listening to."),
                row("Reconnect automatically")
                    .text("Tries again while music plays.")
                        .words("discord status")
                        .under("Discord status"),
            ], ..GROUP },
            Group { name: PROFILE, rows: &[
                row("Status text")
                    .text("In member lists and direct messages.")
                        .words("discord status")
                        .under("Discord status"),
                row("Time")
                        .words("discord status")
                        .under("Discord status"),
                row("Links")
                    .text("On the title, the artist and the cover.")
                    .more("The title opens the song, the artist their page and the cover the album.")
                        .words("discord status")
                        .under("Discord status"),
                row("Play song button")
                    .text("Lets friends open the song in their browser.")
                        .words("discord status")
                        .under("Discord status"),
            ], ..GROUP },
            Group { name: /* tr */ "Synced lyrics", rows: &[
                row("Live lyrics")
                    .text("Preview the current line here. Sharing needs Discord status and Show lyrics.")
                    .sent("Fast lines may be skipped. Lyrics can load in the background.")
                    .words("discord status synced lines"),
                row("Romanize lyrics")
                    .text("Google Translate may receive lyrics to put them in Latin letters.")
                    .sent("Uses readings that come with the lyrics first. Other lines can go to Google Translate in the background.")
                    .words("discord status")
                    .under("Live lyrics"),
                row("Lyric format")
                    .text("Use {lyrics}, {title} and {artist}. Leave blank for the default.")
                    .words("discord status emoji template")
                    .under("Live lyrics"),
                row("Lyrics offset")
                    .text("Milliseconds. Positive shows lines earlier, negative later.")
                    .words("discord status timing delay")
                    .under("Live lyrics"),
            ], ..GROUP },
            Group { name: "Clearing", rows: &[
                row("Clear after a pause")
                    .text("Takes the song off your profile.")
                        .words("discord status")
                        .under("Discord status"),
                row("Minutes")
                        .text("Set to 0 to clear immediately. Maximum 1440 minutes.")
                        .words("discord status clear after a pause")
                        .under("Clear after a pause"),
                row("Clear activity")
                    .text("Until the next song starts, or you resume.")
                        .words("discord status")
                        .under("Discord status"),
            ], ..GROUP },
            Group { name: /* tr */ "Your own app", rows: &[
                row("Custom app ID")
                    .text("Your status shows its name. Blank is featherplay.")
                        .words("discord status"),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::Look,
        name: /* tr */ "Look",
        hint: /* tr */ "Theme, colour, size",
        glyph: Glyph::Look,
        starts: true,
        asks: None,
        groups: &[
            Group { name: /* tr */ "Colours", rows: &[
                row("Appearance")
                        .text(if cfg!(windows) {
                            /* tr */ "System follows Windows' light or dark mode."
                        } else {
                            /* tr */ "System follows your desktop's light or dark mode."
                        })
                        .words("theme dark mode light mode night"),
                row("Theme")
                    .text("Default follows Appearance. Add custom themes in the folder.")
                        .words("palette colour custom themes own folder refresh"),
                row("High contrast")
                    .text("Black and white with a bright focus ring. Follows Appearance.")
                        .words("accessibility dark light"),
                row("Accent")
                    .text("From the cover. Grey when it has no colour.")
                        .words("accent custom colour hue use the theme's accent"),
            ], ..GROUP },
            Group { name: /* tr */ "Glass and background", rows: &[
                row("Background")
                    .text("Mica picks up your wallpaper colours. Mica Alt adds more tint.")
                        .words("mica mica alt wallpaper solid"),
                row("Frosted glass")
                    .text("Colours show softly through the player bar, menus and dialogs.")
                    .more(if cfg!(windows) {
                        /* tr */ "Also the mini player and quick search, with the Default theme and a solid background. Needs a graphics card, and transparency switched on in Windows."
                    } else {
                        /* tr */ "Needs a graphics card."
                    })
                        .words("blur transparency acrylic"),
            ], ..GROUP },
            Group { name: /* tr */ "Size and motion", rows: &[
                row("Zoom")
                        .words("accessibility"),
                row("Card size")
                    .text("In Library, Search and discographies.")
                        .words("compact standard"),
                row("Show library as a list")
                    .text("Rows in place of cards."),
                row("Reduce motion")
                    .text("On keeps only short fades. System follows your desktop.")
                        .words("accessibility animation"),
            ], ..GROUP },
            Group { name: /* tr */ "Home and player", rows: &[
                row("Shortcuts")
                    .text("Liked songs, pins and recent plays, first on Home.")
                        .words("home"),
                row("Suggest from what you play")
                    .text("Off, only Liked songs and your pins.")
                        .words("home")
                        .under("Shortcuts"),
                row("Continue listening")
                    .text("Show unfinished podcast episodes on Home. Progress stays on this PC.")
                        .words("home podcasts resume"),
                row("Player bar visualizer")
                    .text("Moves in the player bar while music plays."),
                row("Collapse sidebar")
                    .text("Icons only."),
                row("Now playing side panel")
                        .text("Up next opens beside the song."),
            ], ..GROUP },
            Group { name: "", apart: true, rows: &[
                row(/* tr */ "Forget suggestions")
                        .text("What Shortcuts learned from your plays. Pins stay.")
                        .words("home shortcuts"),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::General,
        name: /* tr */ "General",
        hint: /* tr */ "Language, startup, tray",
        glyph: Glyph::Window,
        starts: false,
        asks: Some([
            /* tr */ "How do I quit?",
            /* tr */ "If music keeps playing when you close the window, right-click the tray icon and choose Quit.",
        ]),
        groups: &[
            Group { rows: &[
                row("Language")
                    .text(if cfg!(windows) {
                        /* tr */ "System follows Windows."
                    } else {
                        /* tr */ "System follows your desktop."
                    })
                        .asks(
                            /* tr */ "What if my language is missing?",
                            /* tr */ "System uses your display language when available and falls back to English.",
                        ),
                row("Settings file")
                    .text("Includes service choices and shortcuts. Sign-ins and passwords stay here.")
                    .words("save load export import backup restore transfer copy settings preferences json copiar salvar carregar importar exportar restaurar"),
            ], ..GROUP },
            Group { name: "Start and close", rows: &[
                row(LOGIN)
                    .text("Nothing plays until you press play.")
                        .asks(
                            /* tr */ "Want a quiet start?",
                            /* tr */ "If your desktop has a tray, turn on Start in the tray to keep the main window closed at sign-in.",
                        )
                        .words("startup autostart boot login"),
                row("Start in the tray")
                    .text("No window, only the tray icon.")
                        .asks(
                            /* tr */ "How do I open the player?",
                            /* tr */ "Click the tray icon to show or hide the mini player. With the mini player off, that click opens the main window.",
                        )
                        .words("startup autostart boot login sign in tray minimized")
                        .under(LOGIN),
                row("Show in the app menu")
                    .text("Also opens featherplay links.")
                        .asks(
                            /* tr */ "What if I turn this off?",
                            /* tr */ "The AppImage removes its menu entry and icons. It also gives up its place as the default for featherplay links.",
                        ),
                row("When I close the window")
                    .text("In the tray, the music goes on.")
                        .asks(
                            /* tr */ "How do I quit from the tray?",
                            /* tr */ "Right-click the tray icon and choose Quit. Choose Ask here if you want to decide each time you close the window.",
                        )
                        .words("tray minimise minimize background quit"),
                row("Turn off the mini player")
                    .text("The tray icon opens the main window.")
                        .asks(
                            /* tr */ "What about the tray menu?",
                            /* tr */ "Right-click the icon to open its menu. This choice only changes what happens on a regular click.",
                        )
                        .words("tray"),
                row(CORNER)
                    .text(/* tr */ "Where it comes up on the screen.")
                        .words("tray position place location corner edge top bottom left right screen"),
            ], ..GROUP },
            Group { name: "Notifications and hints", rows: &[
                row("Song notifications")
                    .text("When the song changes.")
                        .asks(
                            /* tr */ "What's in the notification?",
                            /* tr */ "The title appears above the artist's name. If the album is known, it appears beside the artist.",
                        )
                        .words("track faixas"),
                row("Show tooltips")
                    .text("Names and keys, when you rest on a button.")
                        .asks(
                            /* tr */ "Looking for a shortcut?",
                            /* tr */ "Press Ctrl+/ to see the keyboard shortcuts together, even with tooltips off.",
                        ),
                row("Show settings in search suggestions")
                    .text("Below the music results.")
                        .asks(
                            /* tr */ "Search only settings",
                            /* tr */ "Press Ctrl+F on this page to find a setting without looking through music results.",
                        ),
            ], ..GROUP },
            Group { name: /* tr */ "Drawing", rows: &[
                row("Title bar")
                    .text("Integrated puts everything in one row.")
                        .asks(
                            /* tr */ "What changes at the top?",
                            /* tr */ "Integrated puts Back, search and the window buttons together. System uses the title bar drawn by your desktop.",
                        ),
                row("Draw with")
                    .text("The graphics card is smoothest, the processor lighter.")
                        .asks(
                            /* tr */ "What needs the graphics card?",
                            /* tr */ "Frosted glass needs the graphics card and permission to show transparency. Choose Processor if saving memory matters more.",
                        )
                        .words("renderer processor cpu graphics card gpu"),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::Keyboard,
        name: /* tr */ "Keyboard",
        hint: /* tr */ "Shortcuts and media keys",
        glyph: Glyph::Keyboard,
        starts: false,
        asks: None,
        groups: &[
            Group { name: "", rows: &[
                row("Keyboard shortcuts")
                    .text("All of them, in one list.")
                        .words("hotkeys keys"),
                row("Global hotkeys")
                    .text("Play, pause and skip from any app.")
                    .more(if cfg!(windows) {
                        /* tr */ "Each key needs Ctrl, Alt, Shift or Win."
                    } else {
                        /* tr */ "Each key needs Ctrl, Alt, Shift or Super."
                    }),
                row("Play or pause")
                        .words("global hotkeys")
                        .under("Global hotkeys"),
                row("Next").words("global hotkeys").under("Global hotkeys"),
                row("Previous")
                        .words("global hotkeys")
                        .under("Global hotkeys"),
                row("Quick search from anywhere")
                    .text("Find a song and play it, from any app.")
                        .words("quick search from anywhere launcher hotkey shortcut partir"),
                row("Quick search")
                        .words("quick search from anywhere launcher hotkey shortcut")
                        .under("Quick search from anywhere"),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::Network,
        name: /* tr */ "Network",
        hint: /* tr */ "Connection and proxy",
        glyph: Glyph::Globe,
        starts: false,
        asks: Some([
            /* tr */ "Can't play a song?",
            /* tr */ "If several songs fail, try a direct lookup. Using a proxy? Check its address first. It does the lookup itself.",
        ]),
        groups: &[
            Group { name: "Connection", rows: &[
                row("Look up YouTube directly")
                    .text("If songs can't play. Asks Google or Cloudflare.")
                        .asks(
                            /* tr */ "Who gets the lookup?",
                            /* tr */ "With direct lookup on, the player asks Google's DNS service first, then Cloudflare's if needed. With a proxy the proxy does the lookup, and this has no effect.",
                        )
                        .words("dns network unavailable region dns over https"),
                row("Proxy")
                    .text("HTTP, HTTPS or SOCKS. Blank follows the system.")
                        .asks(
                            /* tr */ "What does an address look like?",
                            /* tr */ "For example, socks5://127.0.0.1:1080. If the proxy needs a username and password, add them separately below.",
                        )
                        .words("socks socks4 socks5 http https vpn network"),
                row("Proxy credentials")
                    .text("If the proxy asks for them.")
                        .asks(
                            /* tr */ "When do I add credentials?",
                            /* tr */ "Enter the proxy address first. Use the sign-in details provided by the proxy operator.",
                        )
                        .words("proxy username password")
                        .under("Proxy"),
            ], ..GROUP },
            Group { name: "Local API", rows: &[
                row("API server")
                    .text("For stream overlays, Stream Deck and scripts.")
                        .asks(
                            /* tr */ "Which tools can connect?",
                            /* tr */ "Local tools built for Pear Desktop's API can read the current song and control playback. Give a tool the port and access token to connect.",
                        )
                        .words("local api server"),
                row("Port")
                    .text("26538 is the one Pear Desktop uses.")
                        .asks(
                            /* tr */ "Port already in use?",
                            /* tr */ "Choose a free port from 1024 to 65535, except 9863. That one is reserved for Amuse. Set the same port in your tool.",
                        )
                        .words("local api server").within("API server"),
                row("Access token")
                    .text("Only its end shows, so it's safe on stream.")
                        .asks(
                            /* tr */ "How does a script use it?",
                            /* tr */ "Send an Authorization header with the word Bearer, a space and the token. Keep the token out of screenshots and shared scripts.",
                        )
                        .words("local api server")
                        .under("API server"),
                row("Amuse")
                    .text("Apps on this PC see what's playing, without a token.")
                        .asks(
                            /* tr */ "Who can see the song?",
                            /* tr */ "Apps on this PC and pages at https://6klabs.com can read the current song without a token. They can't control playback through Amuse.",
                        )
                        .words("local api"),
            ], ..GROUP },
            Group { name: "", apart: true, rows: &[
                row(/* tr */ "Regenerate access token")
                        .asks(
                            /* tr */ "After changing the token",
                            /* tr */ "Copy the replacement into each tool you want to reconnect. The old token stops working.",
                        )
                        .text("Apps using the current one are disconnected.")
                        .words("local api server")
                        .under("API server"),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::Account,
        name: "Account",
        hint: /* tr */ "Profiles and history",
        glyph: Glyph::Artist,
        starts: true,
        asks: None,
        groups: &[
            Group { name: "", rows: &[
                row("Music account")
                    .words("sign in sign out switch google channel"),
            ], ..GROUP },
            Group { name: "History", rows: &[
                row("Add what I play to my history")
                    .text("In your music account, as on the web and phone.")
                    .more("Songs you play for more than a few seconds. Listen again and your recommendations learn from them."),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::About,
        name: "About",
        hint: /* tr */ "Updates and licences",
        glyph: Glyph::Info,
        starts: false,
        asks: None,
        groups: &[
            Group { name: "Updates", rows: &[
                row("Updates")
                        .words("about featherplay version check for updates check now restart to update website source code"),
                row("Check for updates")
                    .text("Asks GitHub once a day, and when songs keep failing.")
                    .more("When this is off, use Check now to look for updates."),
                row("Download updates automatically")
                    .text("You choose when to install them.")
                    .more("Downloads a newer version in the background and checks it.")
                        .words("install instalar").under("Check for updates"),
            ], ..GROUP },
            Group { name: /* tr */ "If something goes wrong", rows: &[
                row("Logs and bug reports")
                    .text("Neither names your account.")
                    .more("The log folder holds the ids of songs played, settings changed, times and errors, with a crash file for each crash. Copy diagnostics puts on the clipboard the versions, whether you're signed in, which services are on, whether you chose a sound device, the kind of proxy, the DNS check, the country YouTube sees you in, the last errors, and when and how the last songs got their stream.")
                    .words("copy diagnostics open log folder"),
            ], ..GROUP },
            Group { name: /* tr */ "Licences", rows: &[
                row(LICENCES).words("licence license open source credits"),
            ], ..GROUP },
        ],
    },
];

/// Not a setting but the list of them.
pub(super) const LICENCES: &str = "Licences";

/// The group that starts with the picture of the profile.
pub(super) const PROFILE: &str = "On your profile";
/// The group that starts with three lines of lyrics.
pub(super) const ON_SCREEN: &str = /* tr */ "On screen";

pub(super) fn section(tab: Tab) -> &'static Section {
    &SECTIONS[tab as usize]
}

pub(super) fn all() -> impl Iterator<Item = (Tab, &'static Entry)> {
    SECTIONS.iter().flat_map(|section| {
        section
            .groups
            .iter()
            .flat_map(|group| group.rows)
            .map(|entry| (section.tab, entry))
    })
}

pub(super) fn find(name: &str) -> Option<(Tab, &'static Entry)> {
    all().find(|(_, entry)| entry.name == name)
}

impl Section {
    pub(super) fn asked(&self, s: &State) -> Option<Asked> {
        if self.tab == Tab::General && !crate::desktop::can_hide(s) {
            return find("Show settings in search suggestions")?.1.asks;
        }
        self.asks
    }
}

impl Group {
    /// Whether its name stands over it. A lone row says the same itself.
    pub(super) fn named(&self) -> bool {
        !self.name.is_empty()
            && !matches!(self.rows, [only] if only.name == self.name && only.name != LICENCES)
    }
}

impl Entry {
    /// The question that somebody at this row may have.
    pub(super) fn asked(&self, s: &State) -> Option<Asked> {
        if self.name == "Crossfade" && s.settings.crossfade > 0 && s.settings.fade_on_skip {
            return Some([
                /* tr */ "Why didn't the songs blend?",
                /* tr */
                "The player skips the automatic fade when it recognises both songs as part of the same album. Manual skips can still fade for up to two seconds.",
            ]);
        }
        if self.name == "Start in the tray" && !crate::desktop::can_hide(s) {
            return Some([
                /* tr */ "How do I open the player?",
                /* tr */ "Choose featherplay in your dock or taskbar.",
            ]);
        }
        self.asks
    }

    /// Options that fold into their switch.
    pub(super) fn opens(&self) -> bool {
        matches!(self.under, HOTKEYS | "Live lyrics")
    }

    pub(super) fn folded(&self, s: &State) -> bool {
        self.opens() && !opens(s, self.under)
    }

    /// Set in under the setting it depends on, in the same group.
    pub(super) fn hangs(&self, group: &Group) -> bool {
        group.rows.iter().any(|e| e.name == self.under)
    }

    pub(super) fn label(&self, s: &State) -> String {
        match self.name {
            "Start in the tray" if !crate::desktop::can_hide(s) => s.tr("Start minimised"),
            "Updates" => s.tr("Check for updates"),
            "Check for updates" => s.tr("Check automatically"),
            name => s.tr(name),
        }
    }

    /// The searches for music offer it. The keys of the global hotkeys are named
    /// like what they do.
    pub(super) fn offered(&self, s: &State) -> bool {
        self.under != HOTKEYS && self.name != "Quick search" && self.available(s)
    }

    /// Whether this PC has such a thing at all.
    pub(super) fn available(&self, s: &State) -> bool {
        match self.name {
            "When I close the window" | "Turn off the mini player" => crate::desktop::can_hide(s),
            "Global hotkeys" | "Play or pause" | "Next" | "Previous" | "Quick search" => {
                hears_keys(s)
            }
            // On Wayland the first of them says why.
            "Desktop lyrics" => {
                floats(s) || cfg!(target_os = "linux") || s.preferences.wayland == Some(true)
            }
            "Lock desktop lyrics" | "Desktop lyrics size" => floats(s),
            AWAKE => cfg!(windows),
            "Song notifications" => s.preferences.system.notifies,
            "Title bar" => supports(Feature::OwnTitleBar),
            "Background" => supports(Feature::Backdrop),
            CORNER => supports(Feature::MiniPlayerCorner),
            "Show in the app menu" => super::startup_apps::menu_shown(s),
            "Download updates automatically" => downloads(),
            _ => true,
        }
    }

    /// The setting to turn on first, the outermost of those that are off.
    pub(super) fn blocker(&self, s: &State) -> Option<&'static str> {
        let (_, parent) = find(self.under)?;
        parent
            .blocker(s)
            .or_else(|| (!self.free && !opens(s, parent.name)).then_some(parent.name))
    }

    /// What else keeps it from doing anything.
    pub(super) fn bar(&self, s: &State) -> Option<&'static str> {
        match self.name {
            "Look up YouTube directly" if proxied(s) => Some(/* tr */ "A proxy is in use."),
            "Crossfade" | "Fade on skip" | "Playback speed" | "Pitch follows speed"
                if crate::rooms::paced(s) =>
            {
                Some(crate::rooms::PACED)
            }
            "Accent" if s.system_contrast.is_some() => {
                Some(/* tr */ "A Windows contrast theme sets the colours.")
            }
            _ => None,
        }
    }
}

/// Whether this setting can be used now, for its row and for a press in it.
pub(super) fn usable(s: &State, name: &str) -> bool {
    find(name).is_none_or(|(_, e)| e.available(s) && e.blocker(s).is_none() && e.bar(s).is_none())
}

/// Whether a proxy finds YouTube's servers, one's own or the system's.
pub(super) fn proxied(s: &State) -> bool {
    !s.settings.proxy.is_empty() || s.preferences.system.routed
}

/// Whether what hangs under this setting can be used.
fn opens(s: &State, name: &str) -> bool {
    let p = &s.settings;
    match name {
        "Crossfade" => p.crossfade > 0,
        "Sleep timer" => p.sleep_timer,
        "Find speakers on the network" => p.find_speakers,
        "Show lyrics" => p.lyrics,
        "Translate" => p.lyrics_translation,
        "Desktop lyrics" => p.desktop_lyrics.on,
        "Scrobble" => p.scrobbling,
        "Listening stats" => p.keep_listening_stats,
        "Discord status" => p.discord && super::services::has_discord(s),
        "Live lyrics" => p.discord_options.live_lyrics,
        "Clear after a pause" => p.discord_options.clear_on_pause,
        "Shortcuts" => p.shortcuts,
        "Global hotkeys" => p.hotkeys.is_some(),
        "Quick search from anywhere" => p.quick_search,
        "Proxy" => !p.proxy.is_empty(),
        "API server" => p.local_api,
        "Check for updates" => p.check_for_updates,
        LOGIN => super::startup_apps::at_login(s) == Some(true),
        _ => true,
    }
}

/// Whether keys that are pressed in other apps can be heard. Wayland does not let
/// them be.
pub(super) fn hears_keys(s: &State) -> bool {
    let wayland = s.preferences.wayland;
    wayland.map_or_else(|| supports(Feature::GlobalHotkeys), |on| !on)
}

/// Whether a strip of lyrics can stand over other apps. On Wayland it cannot.
pub(super) fn floats(s: &State) -> bool {
    let wayland = s.preferences.wayland;
    wayland.map_or_else(|| supports(Feature::DesktopLyrics), |on| !on)
}

/// The theme brings its own light or dark, and an accent. One's own does as long
/// as its file can be used.
pub(super) fn own_colours(p: &Settings) -> bool {
    match p.colour_theme {
        ColourTheme::Custom => super::window::own_theme(p).is_some_and(|t| t.wrong().is_none()),
        theme => theme != ColourTheme::Default && !theme.high_contrast(),
    }
}
