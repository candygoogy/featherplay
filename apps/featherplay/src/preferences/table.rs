//! Every setting, once. The page, the search, the suggestions in the music
//! search and the tests all go through this list. What a row holds is in
//! `rows`, by its name.

use featherplay_platform::{Feature, supports};
use featherplay_store::{ColourTheme, Settings};

use super::State;
#[cfg(not(feature = "probe"))]
pub(super) use super::update::downloads;
use crate::ui::parts::Glyph;

#[cfg(feature = "probe")]
pub(super) fn downloads() -> bool {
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

pub(super) struct Entry {
    pub name: &'static str,
    /// What it does, unless its state says more.
    pub text: &'static str,
    /// The rest of it, for whoever opens it.
    pub more: &'static str,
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
        words: "",
        under: "",
        free: false,
    }
}

impl Entry {
    const fn text(self, text: &'static str) -> Self {
        Self { text, ..self }
    }

    const fn more(self, more: &'static str) -> Self {
        Self { more, ..self }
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
        groups: &[
            Group { name: /* tr */ "What plays", rows: &[
                row("Prefer song versions")
                    .text("Plays the song instead of its video when both are available.")
                    .words("skits dialogue diálogos esquetes"),
                row("Autoplay similar songs when a list ends")
                    .more("**With Repeat off,** Autoplay finds songs like the last one.\n**Turn Autoplay off** to restart the list.\n**Repeat the list** loops your selection, even a radio or one song.\n**Repeat this song** loops the current song.\n**Neither repeat mode** adds music."),
                row("SponsorBlock")
                    .text("Skips music video intros and outros only where listeners marked their start and end.")
                        .words("skip non-music parts intros outros"),
            ], ..GROUP },
            Group { name: /* tr */ "Songs to skip", rows: &[
                row("Skip non-music in radio")
                    .text("Excludes uploads and podcasts from radio and autoplay. You can still pick them in playlists.")
                        .words("filters no rádio"),
                row(DISLIKED)
                    .text("Skips them in playlists, albums and radio.")
                        .words("filters dislike disliked"),
                row("Skip explicit songs")
                    .text("Skips them in playlists, albums and radio. You can still select dimmed songs.")
                        .words("filters"),
                row("Blocked artists")
                    .text("Their songs appear dimmed and are skipped. Block artists on their page or in a song's menu. Unblock them here.")
                        .words("filters unblock"),
            ], ..GROUP },
            Group { name: /* tr */ "Between songs", rows: &[
                row("Skip silence")
                    .text("Start and end trims silence before and after a song. Everywhere also shortens pauses of 2 seconds or more.")
                    .words("live recording gravação ao vivo"),
                row("Crossfade")
                    .text("Blends one song into the next, except on the same album. For manual changes, use Fade on skip.")
                        .words("crossfade gapless transition"),
                row("Fade on skip")
                    .text("Fades for up to two seconds when you choose Next, Previous or another song.")
                        .words("crossfade gapless transition")
                        .under("Crossfade"),
            ], ..GROUP },
            Group { name: /* tr */ "Speed and volume", rows: &[
                row("Playback speed")
                    .text("Choose 1× for the recorded speed and to hide the speed indicator in the player bar.")
                    .words("normal speed velocidade normal"),
                row("Pitch follows speed")
                    .text("Slower songs sound lower, faster songs higher. Podcasts keep their pitch."),
                row("Volume step")
                    .text("For the wheel and the Up and Down keys. At 5%, two presses take the volume from 30% to 40%."),
            ], ..GROUP },
            Group { name: /* tr */ "At night", rows: &[
                row("Sleep timer")
                    .text("Adds a timer to More in the player bar. The music pauses when it ends.")
                    .words("countdown contagem regressiva"),
                row("Fade out")
                    .text("A longer fade lowers the volume earlier. The timer still decides when the music pauses.")
                        .words("sleep timer")
                        .under("Sleep timer"),
            ], ..GROUP },
            Group { name: /* tr */ "With friends", rows: &[
                row("Listen together")
                    .text("Start a room to invite friends or join theirs to hear the same song at the same time.")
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
        groups: &[
            Group { rows: &[
                row(/* tr */ "Sound path")
                    .words("signal chain limiter reduction peaks caminho áudio limitador picos"),
                row("Output device")
                    .more("For speakers and TVs, turn on Find speakers on the network and open Play on.")
                    .words("speakers headphones sound card"),
                row(/* tr */ "Tuned for your headphones")
                    .more("**Choose a model** to save it for this output. Your equalizer stays as you set it.\n**Strength** adjusts how much of the curve you hear. At 0% there’s no correction.\n**Original and Tuned** let you compare at about the same loudness. Press again to switch back.")
                    .words("opra autoeq model curve strength original tuned earbuds headphones dac fones ajuste intensidade original ajustado curva modelo"),
                row("Equalizer")
                    .more("**Low notes** are on the left, high notes on the right.\n**Drag a handle** or use Up and Down to adjust just that band.\n**Home** returns it to 0 dB.\n**The curve** becomes Custom.")
                    .words("equalizer eq bass treble 60 hz 250 hz 1 khz 4 khz 12 khz"),
            ], note: /* tr */ "Boosts turn the overall level down a little, so nothing distorts.", ..GROUP },
            Group { name: "Volume", rows: &[
                row("Match song volumes")
                    .text("Turns down louder songs, as YouTube Music does. Use Even out loudness for changes within a song.")
                        .words("volume normalization normalisation loudness replaygain tracks"),
                row("Even out loudness")
                    .text("Raises quiet parts and lowers loud ones. Strong reduces the music's dynamics more than Light.")
                        .words("compressor dynamic range dynamics noisy dinâmica barulho"),
            ], ..GROUP },
            Group { name: /* tr */ "Left and right", rows: &[
                row("Mono")
                    .text("Plays both channels in each speaker or earbud, so you hear everything even with one earbud.")
                        .words("accessibility stereo estéreo"),
                row("Balance")
                    .text("Press Home on the slider or drag it to Centre to hear both sides at full volume.")
                        .words("accessibility left right"),
            ], ..GROUP },
            Group { name: "Where it plays", rows: &[
                row(DEVICE_CHANGE)
                    .text("Switches to the system default. When off or if no output is available, playback pauses.")
                        .words("unplug disconnect bluetooth headphones speakers default device pause"),
                row("Streaming quality")
                    .text("High can sound better with similar data use. It tries Opus, then AAC. Standard uses AAC. Loaded songs keep their quality.")
                    .words("format formato premium bitrate kbps 256 160 128"),
                row("Find speakers on the network")
                    .text("Scans for DLNA speakers and TVs only while Play on is open. Experimental.")
                        .words("dlna tv cast play on scanning procurando busca"),
                row(AWAKE)
                    .text("The music comes from this PC. Sleep would stop it.")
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
        groups: &[
            Group { name: "", rows: &[
                row("Show lyrics")
                    .text("Off hides them everywhere, and none are looked up."),
            ], ..GROUP },
            Group { name: "Finding lyrics", rows: &[
                row("Look up synced lyrics on LRCLIB")
                    .text("Lines that follow the song.")
                    .more("**For lyrics** on screen, on the desktop or on Discord, LRCLIB gets the title, artist, album and length.\n**It also gets** your searches in Choose other lyrics.\n**Turning this off** still allows word timing from Unison.")
                        .under("Show lyrics"),
                row("Lyrics timed by the word")
                    .text("Lights up each word as it's sung. Uses Unison (Better Lyrics) and word timings from LRCLIB when available.")
                    .more("**Unison** gets the video ID when lyrics are shown or shared on Discord.\n**If it can't match** a music video, it also gets the title, artist, album and length.\n**Turn this off** to stop requests to Unison.")
                        .under("Show lyrics"),
            ], ..GROUP },
            Group { name: "Translation", rows: &[
                row("Translate")
                    .text("Shows translations below the lyrics. While lyrics are visible, Google Translate gets up to eight lines first, then the rest unless it detects your chosen language.")
                        .under("Show lyrics"),
                row("Translation language")
                    .text("You can choose a language before turning on Translate.")
                        .within("Translate"),
                row("Romanize")
                    .text("Shows how to pronounce the lyrics in Latin letters, just below the original.")
                    .more("**While lyrics are visible,** Google Translate may receive lines in other scripts that lack a reading, even with Translate off.\n**Missing lines** may be sent again.")
                        .under("Show lyrics"),
            ], ..GROUP },
            Group { name: ON_SCREEN, rows: &[
                row("Text size")
                    .text("Beside the song and in the whole window.")
                        .under("Show lyrics"),
                row("Lyrics glow and depth")
                    .text("Sung words glow. Other lines blur until you point at them or scroll.")
                        .under("Show lyrics"),
                row("Mini player lyrics")
                    .text("Synced lines inside the mini player.")
                        .under("Show lyrics"),
                row("Desktop lyrics")
                    .text("Shows the current line above other apps. Drag it to move it.")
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
        groups: &[
            Group { name: /* tr */ "What's sent", rows: &[
                row("Scrobble")
                    .text("Sends a play to each connected service you enable after half a song or 4 minutes. Local stats work independently."),
                row("Scrobble other media")
                    .text("Includes podcasts and user uploads alongside songs and official music videos.")
                        .under("Scrobble"),
                row("Use alternative titles")
                    .text("Sends the original title when available instead of the translation. May drop “(Lyrics)” from video titles.")
                        .words("translated traduzido tradução")
                        .under("Scrobble"),
                row("Use alternative artists")
                    .text("Uses the first video tag for the artist's name. Without a tag or with this off, uses the first listed artist.")
                        .under("Scrobble"),
            ], ..GROUP },
            Group { name: /* tr */ "Where to", rows: &[
                row("Scrobble to Last.fm").words("last fm connect disconnect services pause pausar"),
                row("Last.fm API settings")
                    .text("featherplay's API account is in use. Saving your own key signs you out of Last.fm.")
                        .words("api key shared secret chave segredo compartilhado").within("Scrobble to Last.fm"),
                row("Scrobble to ListenBrainz")
                    .words("listenbrainz user token connect disconnect services pause pausar"),
            ], ..GROUP },
            Group { name: /* tr */ "Kept on this PC", rows: &[
                row("Listening stats")
                    .text("Nothing is sent. See counts in Stats, on artist and album pages or in a song's menu. Turning this off hides them and stops counting."),
                row("Stats")
                    .text("Your songs, artists and hours. Use Past listens to add earlier plays from ListenBrainz.")
                        .under("Listening stats"),
                row("Past listens")
                        .words("import listenbrainz bring in imported undo desfazer importadas importados")
                        .under("Listening stats"),
            ], ..GROUP },
            Group { name: "", apart: true, rows: &[
                row("Clear listening stats")
                    .text("Removes plays stored here. Sent scrobbles stay. To hide counts without deleting them, turn off Listening stats."),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::Discord,
        name: "Discord",
        hint: /* tr */ "Activity and privacy",
        glyph: Glyph::Chat,
        starts: false,
        groups: &[
            Group { name: "", rows: &[
                row("Discord status")
                    .text("Friends see the song you're listening to.")
                    .more("**Discord** gets the song title, artist, album and cover link.\n**To check that the cover loaded,** featherplay asks Discord's picture server for it without sending account details or a token."),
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
                    .text("The title opens the song, the artist opens their page, the cover opens the album.")
                        .words("discord status")
                        .under("Discord status"),
                row("Play song button")
                    .text("Lets friends open the song in their browser.")
                        .words("discord status")
                        .under("Discord status"),
            ], ..GROUP },
            Group { name: /* tr */ "Synced lyrics", rows: &[
                row("Live lyrics")
                    .text("Shows the current line on your profile. Try it here with Discord status off. Fast lines may be skipped.")
                    .more("**With Discord status and Show lyrics on,** Discord gets the current line and any text in your format.\n**Lyrics can load** in the background, even when the player is hidden.")
                    .words("discord status synced lines"),
                row("Romanize lyrics")
                    .text("Uses readings in the lyrics first. Google Translate may receive other lines in the background to put them in Latin letters.")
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
                    .text(if cfg!(windows) {
                        /* tr */ "Colours show softly through the player bar, menus and dialogs."
                    } else {
                        /* tr */ "Colours show softly through the player bar, menus and dialogs. Needs a graphics card."
                    })
                    .more(if cfg!(windows) {
                        /* tr */ "**Also** the mini player and quick search, with the Default theme and a solid background.\n**Needs** a graphics card, and transparency switched on in Windows."
                    } else {
                        ""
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
        groups: &[
            Group { rows: &[
                row("Language")
                    .text("System uses your display language when available and falls back to English."),
                row("Settings file")
                    .text("Includes service choices and shortcuts. Sign-ins and passwords stay on this PC.")
                    .more("**Playlist folders** stay on this PC, separate for each account. A playlist can be in one folder. Deleting the folder keeps its playlists.\n**When saving,** you can include folder names and playlist IDs. Anyone with the file can read them.\n**Loading a file** adds folders without moving your playlists or changing YouTube Music.")
                    .words("folders pastas save load export import backup restore transfer copy settings preferences json copiar salvar carregar importar exportar restaurar"),
            ], ..GROUP },
            Group { name: "Start and close", rows: &[
                row(LOGIN)
                    .text("Nothing plays until you press play.")
                        .words("startup autostart boot login"),
                row("Start in the tray")
                    .text("Starts with only the tray icon. Click it to show or hide the mini player, or open the main window if the mini player is off.")
                        .words("startup autostart boot login sign in tray minimized")
                        .under(LOGIN),
                row("Show in the app menu")
                    .text("Turning this off removes the AppImage entry and icons and stops featherplay opening its links by default."),
                row("When I close the window")
                    .text("Choose Ask to decide each time. If you keep playing in the tray, right-click the icon to quit.")
                        .words("tray minimise minimize background quit"),
                row("Turn off the mini player")
                    .text("Click the tray icon to open the main window. Right-click still opens the menu.")
                        .words("tray"),
                row(CORNER)
                    .text(/* tr */ "Where it comes up on the screen.")
                        .words("tray position place location corner edge top bottom left right screen"),
            ], ..GROUP },
            Group { name: "Notifications and hints", rows: &[
                row("Song notifications")
                    .text("Shows the title above the artist and album, when known, as each song starts.")
                        .words("track faixas"),
                row("Show tooltips")
                    .text("Rest on a button to see its name and keys. Ctrl+/ lists shortcuts even with tooltips off."),
                row("Show settings in search suggestions")
                    .text("Lists settings below music results. Press Ctrl+F on this page to search settings alone."),
            ], ..GROUP },
            Group { name: /* tr */ "Drawing", rows: &[
                row("Title bar")
                    .text("Integrated puts Back, search and window buttons together. System uses your desktop's title bar."),
                row("Draw with")
                    .text("The graphics card gives smoother motion and supports frosted glass. The processor uses less memory.")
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
        groups: &[
            Group { name: "", rows: &[
                row("Keyboard shortcuts")
                    .text("All of them, in one list.")
                        .words("hotkeys keys"),
                row("Global hotkeys")
                    .text(if cfg!(windows) {
                        /* tr */ "Play, pause and skip from any app. Each key needs Ctrl, Alt, Shift or Win."
                    } else {
                        /* tr */ "Play, pause and skip from any app. Each key needs Ctrl, Alt, Shift or Super."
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
        groups: &[
            Group { name: "Connection", rows: &[
                row("Look up YouTube directly")
                    .text("If songs fail, tries Google DNS, then Cloudflare. A proxy handles lookups itself, so check its address first.")
                        .words("dns network unavailable region dns over https"),
                row("Proxy")
                    .text("HTTP, HTTPS or SOCKS, for example socks5://127.0.0.1:1080. Leave blank for the system proxy.")
                        .words("socks socks4 socks5 http https vpn network"),
                row("Proxy credentials")
                    .text("Enter the username and password separately if the proxy requires them.")
                        .words("proxy username password")
                        .under("Proxy"),
            ], ..GROUP },
            Group { name: "Local API", rows: &[
                row("API server")
                    .text("Lets local tools read the current song and control playback with the port and access token.")
                    .more("**For stream overlays,** Stream Deck and scripts that use Pear Desktop's API.\n**Give the tool** the port and token.\n**Only apps** on this PC can connect.")
                        .words("local api server"),
                row("Port")
                    .text("Use the same free port in your tool. Choose 1024 to 65535, except 9863 for Amuse. Pear Desktop uses 26538.")
                        .words("local api server").within("API server"),
                row("Access token")
                    .text("Only the end shows on stream. Keep the token out of screenshots and shared scripts.")
                    .more("**In scripts,** send an Authorization header containing the word Bearer, a space and your token.\n**Regenerate the token** if someone else has seen it.")
                        .words("local api server")
                        .under("API server"),
                row("Amuse")
                    .text("Apps on this PC and pages at https://6klabs.com can read the current song without a token. They can't control playback.")
                        .words("local api"),
            ], ..GROUP },
            Group { name: "", apart: true, rows: &[
                row(/* tr */ "Regenerate access token")
                    .text("Disconnects apps using the old token. Copy the replacement into each tool you want to reconnect.")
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
        groups: &[
            Group { name: "", rows: &[
                row("Music account")
                    .words("sign in sign out switch google channel"),
            ], ..GROUP },
            Group { name: "History", rows: &[
                row("Add what I play to my history")
                    .text("Adds songs you play for more than a few seconds to your music account, as on the web and phone. This shapes Listen again and recommendations.")
                    .words("listen again ouvir novamente ouvir de novo"),
            ], ..GROUP },
        ],
    },
    Section {
        tab: Tab::About,
        name: "About",
        hint: /* tr */ "Updates and licences",
        glyph: Glyph::Info,
        starts: false,
        groups: &[
            Group { name: "Updates", rows: &[
                row("Updates")
                        .words("about featherplay version check for updates check now restart to update website source code"),
                row("Check for updates")
                    .text("Asks GitHub daily and when songs keep failing. You can always use Check now."),
                row("Download updates automatically")
                    .text("Downloads and checks new versions in the background. You choose when to install them.")
                        .words("install instalar").under("Check for updates"),
            ], ..GROUP },
            Group { name: /* tr */ "If something goes wrong", rows: &[
                row("Logs and bug reports")
                    .text("Neither names your account.")
                    .more("**The log folder** holds the ids of songs played, settings changed, times and errors, with a crash file for each crash.\n**Copy diagnostics** puts on the clipboard the versions, whether you're signed in, which services are on, whether you chose a sound device, the kind of proxy, the DNS check, the country YouTube sees you in, the last errors, and when and how the last songs got their stream.")
                    .words("copy diagnostics open log folder"),
            ], ..GROUP },
            Group { name: /* tr */ "Licences", rows: &[
                row(LICENCES).words("licence license open source credits OPRA AutoEQ"),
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

impl Group {
    /// Whether its name stands over it. A lone row says the same itself.
    pub(super) fn named(&self) -> bool {
        !self.name.is_empty()
            && !matches!(self.rows, [only] if only.name == self.name && only.name != LICENCES)
    }
}

impl Entry {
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
            "Skip silence"
            | "Crossfade"
            | "Fade on skip"
            | "Playback speed"
            | "Pitch follows speed"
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
