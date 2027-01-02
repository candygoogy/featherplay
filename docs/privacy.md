# Privacy

featherplay sends no telemetry. It uses a relay for [Listen together](#listen-together).
Other connections depend on what you're playing and which features you use.

See [Privacy in 0.11.1](https://github.com/candygoogy/featherplay/blob/v0.11.1/docs/privacy.md)
for the older version.

## Comments

Opening **Comments** asks www.youtube.com for the current video's discussion.
It uses your selected session when signed in, and also checks your active channel on
both YouTube Music and YouTube (reusing that check across pages until the connection
route changes, and checking again before sending). While the tab stays visible it follows
the playing recording. Scrolling can load profile pictures from YouTube and Google
image hosts without account headers. Discussion pages and pictures stay in memory
and are cleared on sign-out, account changes or exit (pictures also clear when you
leave the tab or hide the window). They are never sent to a listening room.
Before you post, reply, edit, delete or vote, featherplay shows your active channel
and sends the action to www.youtube.com once. Comments and replies can be public. Editing or
deleting a comment cannot recall notifications already sent. Drafts stay in memory
and appear only on the verified channel where you wrote them. Signing out, starting
a new session or quitting clears them. A public action is never
retried automatically, even if the answer is lost.

Links in comments and comment menus open in your browser after confirmation.
**Create one** opens www.youtube.com directly in your browser. Your browser's account
can differ from the one you use in featherplay.

## What featherplay connects to

- **YouTube Music, YouTube and Google**, for your music, covers, streams and sign-in.
  When you tune a radio, featherplay asks YouTube Music for songs matching your choice.
  It saves the station options, your choice and the next page token with your queue.
  Tuning makes no changes to your account.
  If YouTube Music has no clear answer for a video link, featherplay can ask
  YouTube whether that video is live. It checks and streams live broadcasts
  signed out. The audio buffer stays in memory. Stations stay out of your saved
  queue, listening history and Listen together room.
  When you're signed in, featherplay also uses your session on www.youtube.com to check
  which playlists already contain a song and to find liked videos missing from YouTube Music.
  Opening **Podcasts**, **Playlists** or **All** in the Library, or showing
  playlists in the sidebar, also reads that channel’s own and saved playlists
  on www.youtube.com to find shows and playlists missing from YouTube Music.
  The same check can confirm a change after a lost reply or find a show
  missing from Music when you open it before the saved list loads.
  If a saved playlist shows up only on YouTube, opening its menu can read
  the first page of the playlist to check who owns it. This lets you know
  whether you can remove it from your library.
  The player caches the combined lists with your other library pages until
  you sign out. It also keeps the time and playlist details for up to 32
  recent saves on this channel until YouTube lists them or you remove them.
  This includes playlists you open here after saving them elsewhere.
  If a playlist is still missing after an hour, refreshing the Library can
  check its page once per session to see if you removed it elsewhere.
  If a signed-in request is refused, featherplay can ask for your account menu or
  channel list to check whether the session has expired.
  By default featherplay looks up streams without your account. It uses your account
  for age-restricted songs or if YouTube asks you to sign in to confirm you're human.
  If that check succeeds, the player keeps using your account on that route for 30
  minutes or until you change your proxy or DNS setting.
  At **High** or **Standard**, if YouTube refuses the anonymous requests for
  the current song or the next song in your queue, featherplay can send that
  song ID with your account. If YouTube refuses that too, featherplay doesn't repeat
  this last try for the song until you restart it, sign in again or switch account.
  The age and sign-in checks above can still use your account. It can try again if it
  got no answer, if you skipped the song before the answer came, or if you play the
  song later and its address has expired. Browsing or hovering alone doesn't trigger this last try.
  If you choose **Premium** in Settings > Sound > Streaming quality, featherplay
  asks YouTube for each song with your account, including songs prepared from
  your queue before you play them. At any quality, YouTube can associate these
  requests with your account even when you turn off play history. Looking up
  a stream doesn't add the song to your history.
  Signed in, a song you play for more
  than a few seconds goes in your account's History, as it does from the web player, with
  **Add what I play to my history** on (Settings > Account, on by default). Off or signed
  out, featherplay reports no plays.
  If the connection drops while a song plays, featherplay listens for up to two minutes
  for a notice from Windows or, on Linux, NetworkManager that it's back. It then asks for the
  same song once. It sends nothing to test the connection.
- Opening **Notes**, **Episode details**, **Now playing** or the queue during an
  episode asks YouTube Music for its notes and chapters. Episodes skip lyrics lookups.
  Choosing an external link in the notes opens that address in your browser.
  The queue can keep the show's name and ID and the episode date. Notes stay
  in memory while you browse.
- **Stats** looks up artist photos on YouTube Music. When a visible artist has no
  channel ID, for example after a ListenBrainz import, featherplay sends the artist's
  name to YouTube Music search to find the photo, as it did in 0.11.1.
- Only the **Videos** filter in Search asks www.youtube.com for additional results.
  It sends your search words when you open **Videos** or retry that part of the list,
  never as you type. This request goes without account cookies or sign-in details
  and stays out of your account's search history. YouTube sees your IP address or
  your proxy's. Your usual history setting applies when you play a result.
- **Playlist imports** use signed-out YouTube Music searches for the songs in your file.
  Stream addresses are left out of searches and saved imports. A stream needs a song
  title in the file. Keep the title separate from the address. A title containing
  a stream address is skipped, even if only punctuation separates them or the
  address starts with `//` followed by a host such as `radio.example`.
  A local audio file can supply the title from its filename.
  When the service returns a playlist ID, the import keeps it along with the visibility
  and which songs were sent. It also saves the last count and which songs it
  couldn't confirm. If the reply is lost, featherplay can check a batch of
  songs only when it already has that ID.
  A pasted link to another service opens the [import instructions](features.md#import-a-playlist)
  without sending the link. If you follow a link in the instructions, your browser opens
  the service or a third-party tool. Previews don't go into History, Stats or scrobbles.
- **Microsoft, or your browser's maker**, while you sign in. The sign-in window on Windows is
  Microsoft Edge WebView2, which includes Microsoft Defender SmartScreen: to check a page it
  doesn't know, it sends Microsoft the page's address and an ID of your device
  ([what Edge says about it](https://learn.microsoft.com/legal/microsoft-edge/privacy#smartscreen)).
  WebView2 also updates itself, and sends the diagnostic data you allow in Windows under
  Settings > Privacy & security > Diagnostics & feedback. **Use Microsoft Edge** and the other
  browsers open with a new profile, and can contact their maker as they do on any first start;
- **GitHub**, to download yt-dlp and Deno in the background on the first run and to update
  yt-dlp; **featherplay's site and dl.deno.land** only when GitHub can't be reached on the
  first run (on Linux, yt-dlp comes from GitHub only);
- **GitHub, for featherplay's own updates.** With **Check automatically** on in Settings >
  About (the default), featherplay checks daily and when songs keep failing. It looks for a
  newer version or a known playback problem, and sends nothing but its own version.
  **Check now** asks on demand. With **Download updates automatically** on,
  the Windows installation, a writable AppImage and the
  `.deb`, `.rpm` or `.pisi` copy download the new version from the release
  (the setup, the AppImage, or the package of the same kind) into featherplay's cache, only
  from the project's release files on GitHub, and only after the release's signed checksums
  match. Choose **Restart to update** on Windows or in the AppImage. For a package,
  **Install update** opens your desktop's installer or shows the command to copy.
- **Unison** (Better Lyrics' community lyrics, unison.betterlyrics.org), only with
  **Lyrics timed by the word** on (Settings > Lyrics, or **Word by word** in **More**
  on the song's page, off by default). While lyrics are on screen, on the desktop or
  enabled for Discord, Unison gets the song's YouTube video ID. If it can't match a
  music video, it also gets the title, artist, album and length. It gets no cookies
  or account details. Turn off word timing to stop requests to Unison.
- **LRCLIB**, for lyrics on screen, on the desktop or enabled for Discord. With **Look up synced
  lyrics on LRCLIB** off in Settings > Lyrics, it isn't contacted at all. It gets the
  song's title, artist, album and length (for a version such as a slowed or live one also the
  original's title, with up to three of the song's artists), and in **Choose other lyrics…** the
  words you search for. If LRCLIB doesn't answer and YouTube Music returns plain lyrics or
  says it has none, featherplay can ask LRCLIB once more after a minute while the lyrics
  view stays open. If both services fail, there's no automatic retry.
  With **Lyrics timed by the word** on, lyrics you picked in an older version are asked
  for once more, by their number on LRCLIB;
- **Google Translate**, while lyrics are on screen and **Translate** or **Romanize** is
  on. This includes desktop lyrics. Turning on **Romanize lyrics** under Discord also
  lets Google receive synced lines in the background while sharing is enabled.
  **Translate** sends up to eight nonblank lines first, then the rest unless the
  detected language matches your choice. In that case, any translations from
  the first group can still appear on matching lines later without sending more
  text. The lines sent can include translations already in the lyrics.
  **Romanize** uses matching Japanese or Korean readings that share a timestamp
  with the original lines. It can send lines in other scripts that still need
  readings, including in plain lyrics. If an answer can't be matched to every
  line, it can send the missing lines in smaller groups, with a limit of eight
  requests per lookup. A retry can send unanswered lines again. If Google
  limits requests, both features pause new requests for 5 to 60 minutes.
  Answers for up to 64 songs stay in memory for the session and are never
  written to disk. A line may be sent again after a song leaves that cache,
  after many different versions or for a different translation language;
- **SponsorBlock**, on by default, only for music videos and uploads (songs have nothing to
  skip). It asks by the first four characters of a hash of the video's ID, so the server
  doesn't learn which video you play;
- **Google's or Cloudflare's DNS over HTTPS**, only with Look up YouTube directly on, and only
  for YouTube's server names, and not while a `socks4://` or `socks5://` proxy is set, in
  Settings or by `HTTPS_PROXY` or `ALL_PROXY` (those lookups would go around the proxy, so
  the system looks the names up instead);
- **Last.fm and ListenBrainz**, when you connect them for scrobbling or import past listens
  from ListenBrainz. Disconnect these separately from YouTube Music. Waiting scrobbles
  stay with the account that heard them. Connecting a different account discards them.
  Scrobbles from 0.11.1 or earlier have no account name. They go to the current account
  or, if its login expired, the next one you connect. If you disconnect first, those
  unnamed entries are discarded when you connect again.
- **Discord**, only if you turn on the status, through the Discord app you run on your PC.
  With Discord status on, featherplay checks the cover link Discord returns on
  `media.discordapp.net` (with no account or Discord token) so it can fall back to the
  video's picture if Discord can't load the cover. **Live lyrics** is off by default. If you enable it as well as **Discord status** and
  **Show lyrics**, the player can look up lyrics while hidden and send the current line
  and any text in your format to Discord. The format is saved in settings. Turning off
  **Live lyrics** keeps the ordinary song card. No Discord user token is needed.
- **featherplay's relay** for Listen together, when you check an invitation, start a room
  or join one. Opening an invite link looks up the room before you confirm joining.
- **Speakers on your own network** (DLNA), for Play on speakers: a search for them on the
  local network (an SSDP multicast) only while the Play on menu is open (and never with
  **Find speakers on the network** off in Settings > Sound), and while playing on
  one, its control requests and the stream it fetches from featherplay. The stream is your
  music as featherplay plays it, served on your local network only, at an address with a
  random part, and only while that speaker plays. Nothing about it leaves your network.

The DNS check, which runs shortly after featherplay starts and sometimes again when YouTube
refuses songs, asks only your system's own resolver; Copy diagnostics shows what it found. The
[local API](local-api.md), off by default, listens on 127.0.0.1 and, when available, ::1
for apps on your PC that have its token. The [Amuse](local-api.md#amuse) endpoint, off by default too, has no
token: while it's on, any app on your PC, and the Amuse widget's page, can see what's playing.
Other websites can't.

## Listen together

A room goes through featherplay's relay, a Cloudflare Worker run by featherplay's developer
(see the [relay code](../relay/)). Everyone in the room receives details of the current
song and up to five more. These include the YouTube video ID, title, artists and, when
available, album, duration and cover link. The relay also shares playback
position, whether the song is playing, room settings and the name you typed for rooms.
Leave it empty to appear as "Host" or a numbered guest. featherplay sends the relay no
account name, cookies or credentials. The relay carries no audio or chat. If a guest's
featherplay can't play the current song, it says so through the relay, and the host's
featherplay learns which guests can't hear it. Each of you streams the song
from YouTube yourself, so a guest's plays go in their own History as usual. A guest's
featherplay also asks YouTube Music what each song of the room is, by its video ID, and only that
answer goes to Last.fm, ListenBrainz, Discord and your Stats, never what the host's
featherplay wrote. If YouTube Music can't answer, featherplay keeps up to 512 pending
Stats entries and scrobbles in memory for up to 24 hours. The oldest go first.

The relay keeps the last state for whoever joins next and deletes the room's storage when
the room ends. The relay code writes no logs. Against abuse it uses a hash
of your IP address mixed with a random value that changes every day (so what it keeps isn't
your address, and can't be matched from one day to the next): to limit how many rooms one
address makes or tries, and to turn away an address that guesses codes. The people in
the room never see your address. The relay uses a random token to recognise a guest who reconnects. Removing
a guest cancels that token. Lock the room to prevent a fresh join with the code.
Cloudflare sees your IP address while you're connected.

## The helpers

The helpers are [yt-dlp](https://github.com/yt-dlp/yt-dlp) and
[Deno](https://github.com/denoland/deno) (yt-dlp's JavaScript runtime), from their GitHub
releases, or when GitHub can't be reached, Deno from its own download server and, on Windows,
yt-dlp from featherplay's site. Each file is checked against a SHA256 written into
featherplay's code, and one that doesn't match is deleted, not run. A song waits for them only
if it needs them before they're there. featherplay then updates yt-dlp at most once a day, and
once more the first time a song fails after it starts,
because YouTube changes often. They live in `%LOCALAPPDATA%\featherplay\sidecars`, or
`~/.cache/featherplay/sidecars` on Linux.

If featherplay can't read its settings when it starts, or finds the file damaged, it can't know
what you chose. It says so, and scrobbling, the Discord status, adding to your YouTube history,
SponsorBlock and the update check are off until you turn them on. A proxy you had set in
featherplay isn't used then. If the file or the listening stats setting can't be read,
featherplay also records no plays for Stats until you turn them on, or until a later start
can read your choice. An unfinished play from the previous run waits until then.

## Settings you save to a file

**Save to file…** in **Settings > General** writes a readable JSON file where you choose.
It includes service switches, shortcuts and Discord options, including the application ID
and any text you typed for live lyrics. Check that text before sharing your file. Signing
out leaves the copy where you saved it. On Linux a new file can be read by your user only.

**Include playlist folders in this file** is off by default. If you turn it on for a save,
anyone with the file can read the folder names and playlist IDs. Loading adds folders
to the current account on this computer and leaves YouTube Music unchanged.

The file contains no accounts, channel names, cookies, passwords, session keys, API tokens,
proxy settings, network addresses, file paths, pins, searches or listening history.
It can show whether device settings were left out. It cannot change your sign-in, the
local API, Amuse, room address or name, proxy or DNS settings.
**Start when you sign in to Windows** (or **Start when you log in**) stays on each PC.
The file carries **Start in the tray**, which applies only where startup at sign-in is on.

**Load from file…** reads the file locally. Before you choose **Apply**, featherplay names
newly enabled services and recording choices. This can include sharing plays or lyrics,
looking up speakers, checking for updates and keeping listening stats. Services that need
a connection still require your own account. The review also warns you if your Discord
status will use a different app or show different text with live lyrics.
A file cannot sign you in or open a browser.
If you host a room, the room follows changes to its playback controls and skip setting.
**Undo** restores your preferences. It cannot recall data already sent or erase plays
already recorded. featherplay never sends the file to these services.

## Where it keeps things

featherplay uses Windows Credential Manager, the desktop keyring on Linux or the login
keychain on [macOS](macos.md). It stores your YouTube Music session, your Last.fm session
and any API key and secret you set, your ListenBrainz token, your usernames at those two
services, the local API token and your proxy's username and password there.

| | Windows | Linux |
|---|---|---|
| Settings, including translation, romanization, pins, any custom proxy URL, Discord app ID, Discord lyric format and mini player size. The queue, any radio tuning choices and the name and ID of the playlist, album or artist you started from. Waiting scrobbles and their account names, lyrics choices and timing, blocked artists, and podcast positions, played marks and recent episode details | `%APPDATA%\featherplay` | `~/.config/featherplay` |
| Listening history for the Stats page, with the song playing now in a file of its own until it ends (stored locally, with optional ListenBrainz import and artist photo lookups as described above) | `%APPDATA%\featherplay\stats` | `~/.config/featherplay/stats` |
| Playlist imports that aren't finished: the names of the playlists and songs in your file, what was found for them, up to 20 lines of the file that weren't songs, and a hash that tells whether you are in the same account (nobody can read your account in it). Folders in your file are left out. Once the import is complete or you remove it, featherplay deletes the main file first | `%APPDATA%\featherplay\imports` | `~/.config/featherplay/imports` |
| Covers, your account's photo, library pages, suggestions for Home shortcuts, your last picks in Quick search (separately for each identity and for use without an account), where the last 500 songs played with Skip silence on are silent (by video ID; **Clear listening stats** leaves it), helpers and, on Windows, WebView2 sign-in data | `%LOCALAPPDATA%\featherplay` | `~/.cache/featherplay` |
| Logs of the last 5 runs: the IDs of the songs played, settings changed, times and errors. No titles, artists or names of playlists, sound devices or speakers | `%LOCALAPPDATA%\featherplay\logs` | `~/.local/state/featherplay/logs` |

On macOS, see [the folder locations](macos.md#building).

Headphone searches and tuning run offline. The settings folder holds `headphones.json`,
which pairs each local output’s device ID with the model, curve and strength you chose.
Those choices stay on this computer and are excluded from settings exports.
**Forget this model** removes the choice for the current output.

Playlist folders are local to this computer and account. featherplay checks which account
is in use and stores folder names, playlist IDs, their order and which folders are open.
For offline use the library cache pairs the account ID hash with a fingerprint of your
saved sign-in. Neither the cache entry nor a settings export contains your sign-in.
Moving playlists between folders never changes a playlist on YouTube Music.

A damaged settings file stays in the settings folder as `settings.toml.broken-<date>-<time>`,
with what it holds, your pins included, until you delete it. Signing out leaves it there too.
A damaged import stays beside the others in the same way. If another program has its file,
featherplay tries again at the next start. Changes to an import are saved in separate
`.more` files. If one of these files cannot be deleted with the import, it can still
contain song details. At startup featherplay tries to delete any left without a main
file. It keeps those belonging to damaged imports too.

On this PC, featherplay keeps up to 256 unfinished podcast positions, 1,000
played marks and 64 show speeds across all listeners. The latest 12 unfinished
entries can also hold the title, artist, show, date, duration and cover address.
If the file reaches 512 KiB, display details go first, then the oldest played
marks and finally show speeds. Episodes with no saved mark appear unplayed.
Version 0.12 can read the positions but drops played marks, display details and
show speeds on its next save.
If a row is damaged, featherplay keeps the other readable entries. If the
whole list is broken or exceeds 512 KiB, it starts again with an empty file
and keeps no damaged copy.

Signing out of YouTube Music removes the session, the library pages and the
podcast positions, marks, show speeds and details saved while signed in.
At sign-out and each start, featherplay also deletes damaged copies left by
older versions, including any signed-out positions in those copies. If it
can't finish, it warns you. Close any program using the files and restart
featherplay before someone else uses this profile.

The queue, the pins, the playlist folders, the listening history, the
unfinished imports (damaged ones too) and the older logs go only if you
turn on **Also stop playback and clear the queue, pins, playlist folders,
listening stats, unfinished imports and old logs for every account used
here** when it asks. The pins and folders of every account used in this
profile go, along with damaged copies of the folders. If the folders can't
all be deleted, featherplay warns you and can open the place they're kept.
Last.fm and ListenBrainz stay connected until you disconnect them in Settings.

Profiles under the same system account share one saved sign-in, and signing out
removes it for all of them. If another profile saves a different account, this
profile can show its previous lists until the first refresh.

A small file in the settings folder keeps this copy signed out until you save a
new sign-in here. If a library file was in use at sign-out, featherplay tries to
remove it again at the next sign-in. If the file is still in use, that sign-in
lasts only until featherplay closes.

If featherplay can't write the small file, it warns you that you may be signed
in again on restart. In that case, restarting can also leave any library files
still in use at sign-out for the next account. If the password store can't remove
the sign-in, you can **Try again** until a new sign-in may have replaced it.

If you sign in again without signing out, featherplay refreshes the lists it can
get from the service. It keeps local details such as your hidden shortcuts, recent
picks, podcast positions, recent episode titles and show speeds. If your session
expires and someone signs in with another account without signing out first,
they can see this copy's local lists.
Positions saved while signed out stay separate.

On Windows, featherplay also removes the sign-in window's browser data. If Windows keeps
the folder open, featherplay tries again in the background on a later signed-out start.

On Linux featherplay sets these folders at each start so that only your own user can open them.
It leaves a folder alone that is a link to another place: who can open that one is up to you. On a
file system that knows no such rights, such as exFAT, nothing keeps other users out.

Signing in with your own browser uses a temporary profile in the cache folder (on Linux, for a
Snap or Flatpak browser, a `featherplay-signin-*` folder in `~/snap/<name>/common` or
`~/.var/app/<app id>/cache`, which its sandbox lets it use), deleted as soon as the sign-in
ends, as it does when you quit featherplay (or at the next start, if featherplay was killed
meanwhile); featherplay keeps only its
YouTube Music cookies. YouTube gives featherplay an anonymous visitor ID when it looks a song up
without your account. That ID is kept in the cache folder too (`resolver/state.json`), renewed
when it's more than 12 hours old, and never sent with your account. To start songs
sooner after a restart, featherplay saves anonymous stream links there until they
expire (a few hours). Each contains your public IP address. Links obtained with
your account stay in memory and can't be reused after you switch accounts or channels.

Under **Settings > General**, **Start when you sign in to Windows** or **Start when you log
in** adds an entry your system runs at sign-in. Windows uses a `featherplay` value under
`HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`. Linux uses
`~/.config/autostart/dev.candygoogy.featherplay.desktop` by default, macOS
`~/Library/LaunchAgents/dev.candygoogy.featherplay.plist`. Turning it off removes the entry.

**Show in the app menu** (the Linux AppImage) writes
`~/.local/share/applications/dev.candygoogy.featherplay.desktop` and the icons
`~/.local/share/icons/hicolor/*/apps/dev.candygoogy.featherplay.*`, and asks `xdg-mime` to make
it the handler for `featherplay://` links (a line in `~/.config/mimeapps.list`). Turning it off
removes all three.

## Removing featherplay

**Installed, on Windows.** Uninstalling from Settings > Apps removes everything featherplay
keeps: settings, cache, helpers, the sign-in window's data, its entries in Credential Manager,
and its entry for starting when you sign in. The installed copy and an ordinary portable
`featherplay.exe` share settings, cache and the saved sign-in, so uninstalling removes them
for the portable copy too, while leaving its exe behind. If you moved featherplay's data
elsewhere through a folder link, uninstalling does not follow the link and leaves the target
folder and its files alone.

**The portable exe, if featherplay is also installed.** Quit it and delete only the exe. The
installed copy uses the same folders and saved sign-in, so leave those alone.

**The portable exe on its own.** Turn off **Start when you sign in to Windows** (Settings > General) if
it's on and quit featherplay. Then run `featherplay --unregister` in the exe's folder, which
removes what each start sets up: the Start menu entry, the registry key
`HKEY_CURRENT_USER\Software\Classes\AppUserModelId\featherplay.featherplay` and the icon in the
cache folder. After that, delete the exe and its two folders, and remove the Windows Credentials
whose names end in `.featherplay` in Credential Manager.

**Linux.** [featherplay on Linux](linux.md) has the steps for the AppImage, the packages
and the `.tar.gz`.
