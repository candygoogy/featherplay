<!--
  Pictures in .github/readme/: the demo fixtures' free-licence songs (CC BY, credited under
  Features) with featherplay's own covers and a made-up account, as on the website, and the
  songs' whole lengths, albums and lyrics, as the website plays them. The hero and the tiles
  are offscreen `--snapshot` renders, made by scripts kept outside the repo.
  MadeWithSlint-logo-*.svg: Slint's badge, unmodified (CC BY-ND 4.0), as its licence asks. The
  older pictures in that folder stay for the site, the release notes and the social preview,
  but aren't shown here. Pictures with songs or covers we don't own don't go in this README.

  The three figures under the pitch and the How light? table are the same measurement: change
  them together, with site/src/data/numbers.ts.
-->

<p align="center">
  <img src=".github/readme/icon.png" width="88" height="88" alt="">
</p>

<h1 align="center">featherplay</h1>

<p align="center">
  <b>Light enough to forget it's running.</b><br>
  A free, native player for YouTube Music on Windows and Linux.
</p>

<p align="center">
  <a href="https://github.com/candygoogy/featherplay/releases/latest"><picture><source media="(prefers-color-scheme: light)" srcset=".github/readme/button-windows-light.svg"><img src=".github/readme/button-windows-dark.svg" height="48" alt="Download for Windows"></picture></a>&nbsp;
  <a href="#linux-experimental"><picture><source media="(prefers-color-scheme: light)" srcset=".github/readme/button-linux-light.svg"><img src=".github/readme/button-linux-dark.svg" height="48" alt="Linux, experimental"></picture></a>
</p>

<p align="center">
  <sub>
    Windows 10 and 11, x64 and ARM64 &nbsp;·&nbsp;
    <a href="https://github.com/candygoogy/featherplay/releases/latest">Every file and checksum</a> &nbsp;·&nbsp;
    <a href="https://featherplay.candygoogy.dev">Website, with a live demo</a> &nbsp;·&nbsp;
    <a href="CHANGELOG.md">Changelog</a>
  </sub>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset=".github/readme/hero-lyrics-light.png">
    <img src=".github/readme/hero-lyrics-dark.png" width="100%" alt="featherplay's Now playing: the song's cover large on the left, Up next beside it with the songs to come, the frosted player bar along the bottom.">
  </picture>
</p>

<p align="center">
  <sub>While a song plays: <b>51 MB</b> of memory &nbsp;·&nbsp; <b>1</b> process &nbsp;·&nbsp; <b>0.050 %</b> CPU</sub>
</p>

featherplay plays your YouTube Music library, playlists, search and radio in one small native
program. It plays the music itself instead of loading the website, which is what keeps it
light. Scrobbling, media keys, SponsorBlock, Discord status and synced lyrics are built in.
No Premium needed, and no account just to listen.

**Status:** young, actively developed by one person with help from contributors, with a
release every few days since 3 November 2026. Windows is the main platform; the
[Linux build](#linux-experimental) is experimental, and macOS can be
[built from source](docs/macos.md) but has no download yet. In English and Português (Brasil).
Free and open source under the [MIT licence](LICENSE).

> [!NOTE]
> **Unofficial.** featherplay isn't made, endorsed or supported by Google or YouTube. It uses
> YouTube Music's private web interface, which can change without notice: **if playback
> breaks, update first.**

## Why

I listen to YouTube Music every day, and until featherplay that meant
[Pear Desktop](https://github.com/pear-devs/pear-desktop): a plugin for everything, but the
whole website running in Electron underneath. featherplay keeps the handful of things I used
every day and leaves the rest out.

<table>
  <tr>
    <td width="50%" valign="top"><b>No web page</b><br><sub>No browser engine in the window. Signing in opens one once, then closes it.</sub></td>
    <td width="50%" valign="top"><b>No Electron</b><br><sub>One program, written in Rust and drawn with <a href="https://slint.dev">Slint</a>.</sub></td>
  </tr>
  <tr>
    <td width="50%" valign="top"><b>No video</b><br><sub>A music video with a song version plays as the song.</sub></td>
    <td width="50%" valign="top"><b>No telemetry</b><br><sub>No analytics or tracking. Listening stats stay on your PC.</sub></td>
  </tr>
</table>

Pear does much more. If you rely on picture-in-picture or a full-window visualizer, Pear is
the better choice, and if you watch the videos, use YouTube Music itself.

## How light?

Each app played a song on repeat for 5 minutes, then paused for 3, window minimised, on the
same Windows PC. Lower is better.

<!-- Figures: featherplay 0.11.0's of 18 December 2026 (release build of its code with the build
     keys, three runs, the median, drawing with the graphics card; start to music playing the
     median of 12 warm starts); Pear's and Edge's of 1 November, not repeated. On the next
     measurement, replace the version, the figures, the three under the pitch and the small
     print together. The Download row is the latest release's installer. -->

| | featherplay 0.11.0 | Pear Desktop 3.12.0 | YouTube Music in Edge 156 |
|---|--:|--:|--:|
| Memory while playing | **51 MB** | 798 MB | 988 MB |
| Memory while paused | **39 MB** | 782 MB | 973 MB |
| CPU while playing | **0.050 %** | 0.17 % | 0.14 % |
| CPU while paused | **0.002 %** | 0.05 % | 0.018 % |
| Processes | **1** | 6 to 7 | 9 to 11 |
| Start to music playing | **0.18 s** | not measured | not measured |
| Download | **13.87 MB** | 274 MB | comes with Windows |

<sub>The median of three runs, drawing with the graphics card; with the processor drawing instead (Settings > Window > Performance) featherplay played in 21 MB (one run). Pear Desktop's and Edge's figures are from 1 November 2026. Memory is the private memory of all the app's processes, CPU a share of the whole machine (16 logical processors, a 3840 × 2160 display at 150 %). [How these were measured](https://featherplay.candygoogy.dev/method) has every run; [featherplay on Linux](docs/linux.md#how-light-on-linux) has the Linux figures.</sub>

## Download

<table>
  <tr>
    <th width="50%" align="left">The installer <sub>(recommended)</sub></th>
    <th width="50%" align="left">The portable exe</th>
  </tr>
  <tr>
    <td valign="top"><a href="https://github.com/candygoogy/featherplay/releases/download/v0.11.1/featherplay-setup-0.11.1.exe"><code>featherplay-setup-0.11.1.exe</code></a>, 13.87 MB</td>
    <td valign="top"><a href="https://github.com/candygoogy/featherplay/releases/latest/download/featherplay.exe"><code>featherplay.exe</code></a>, 40.55 MB</td>
  </tr>
  <tr>
    <td valign="top">For your Windows user only, no admin prompt. Adds featherplay to the Start menu and Settings > Apps, and brings its own Visual C++ runtime.</td>
    <td valign="top">Runs from any folder. Needs the <a href="https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist">Visual C++ Redistributable</a>, which most PCs already have.</td>
  </tr>
  <tr>
    <td valign="top">Updates itself in the background; you click <b>Restart to update</b>.</td>
    <td valign="top">Tells you when a new version is out.</td>
  </tr>
</table>

These are for x64. An ARM64 PC, such as a Snapdragon laptop, takes the files with `arm64` in
their names from the [latest release](https://github.com/candygoogy/featherplay/releases/latest),
which also lists every file's SHA256. Uninstalling removes everything featherplay keeps
([Removing featherplay](docs/privacy.md#removing-featherplay) has the list).

<!-- TODO(release): once the manifests in packaging/ are accepted, show
     `winget install candygoogy.featherplay` and `scoop bucket add extras` +
     `scoop install featherplay` here. -->

**Linux (experimental):** an AppImage, a `.deb` (Ubuntu, Debian), an `.rpm` (Fedora) and a
`.tar.gz` for x86_64 and aarch64, glibc 2.35 or newer. See [Linux (experimental)](#linux-experimental).

**macOS (experimental):** no download yet; [build it from source](docs/macos.md).

### "Windows protected your PC"

featherplay isn't code-signed yet, so SmartScreen may warn you the first time. Choose
**More info**, then **Run anyway**. To check the file first, compare
`Get-FileHash featherplay-setup-0.11.1.exe` in PowerShell with the hash on the release page, or
[build it yourself](#build-from-source).

## Features

<table>
  <tr>
    <td width="50%" valign="top">
      <img src=".github/readme/tile-lyrics.png" width="100%" alt="Now playing with synced lyrics beside the cover: the line being sung glows, the lines around it fade.">
      <h3>Lyrics, up close</h3>
      Synced lyrics from LRCLIB or YouTube Music, in the cover's colour. Click a line to jump
      there. Word-by-word timing, a translation, Latin letters for other scripts, big-screen
      karaoke, and a strip over other apps when you want them.
    </td>
    <td width="50%" valign="top">
      <img src=".github/readme/tile-library.png" width="100%" alt="Library's Albums as a grid of covers, with the sidebar and its playlists beside it.">
      <h3>Your whole library</h3>
      Library, likes, History and playlists when signed in; search, artists, albums, Home and
      radio without an account. Make and reorder playlists, save albums, subscribe to artists,
      paste any link into search (<code>Ctrl+K</code>).
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src=".github/readme/tile-windows.png" width="100%" alt="The tray's mini player: synced lyrics above the song and its controls.">
      <h3>Fits into Windows</h3>
      Media keys, the Windows media overlay and taskbar buttons. A click on the tray icon opens
      a mini player with lyrics, and closing the window can keep it playing there. Narrows to
      480 px to sit beside your work.
    </td>
    <td width="50%" valign="top">
      <img src=".github/readme/tile-sharing.png" width="100%" alt="Settings > Discord: the preview of the status your friends see while a song plays.">
      <h3>Everything you'd miss, kept</h3>
      Scrobbling to Last.fm, ListenBrainz or both, Discord status with a preview, SponsorBlock
      for the talking in music videos, and a <a href="#local-api">local API</a> for Stream Deck
      and overlays. Built in, no add-ons to find.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src=".github/readme/tile-sound.png" width="100%" alt="The equalizer, open over Settings: five bands from 60 Hz to 12 kHz, each set to its own level, with the song playing in the bar below.">
      <h3>Shape the sound</h3>
      An equalizer with presets or five bands of your own, Even out loudness, Match song
      volumes, Skip silence, Crossfade (never inside an album), and speed from 0.5× to 2× at
      the same pitch.
    </td>
    <td width="50%" valign="top">
      <img src=".github/readme/tile-themes.png" width="100%" alt="The same playlist in three themes side by side: Dark, Light and Catppuccin Mocha.">
      <h3>Make it yours</h3>
      Dark, light or System, an accent from the cover or one you pick, themes such as
      Catppuccin, Dracula, Nord and Gruvbox, or <a href="docs/themes.md">your own</a>. Frosted
      glass and Mica on Windows 11.
    </td>
  </tr>
</table>

<details>
<summary><b>Everything else</b>: the full list, group by group</summary>

### Find your music

- Library filters as you type, sorts A to Z, and shows playlists, albums and artists as a grid
  or a list. Pin anything to the top of the sidebar, or fold it to its icons (`Ctrl+B`).
- Make, rename and delete playlists, and drag their songs into a new order. Save albums and
  playlists to your library, subscribe to artists, go from a song to its artist or album, and copy any song's or page's link.
- In a playlist, find a song (`Ctrl+F`), sort by title, artist or date added, and pick several
  songs to play next, add to a playlist or remove together, with Undo. Up next saves as a playlist.
- Search filters by songs, videos, albums, artists and playlists. Quick search, once you turn
  it on, opens a small search box over whatever app you're in.

### Listen

- A click usually plays at once: the song under the pointer, the next in the queue and the one
  you left off on are fetched ahead.
- Radio from any song, and similar songs when a list ends. Songs you add to Up next play before
  Autoplay's.
- Only the audio, from YouTube Music's Opus stream. It opens paused, with your queue, song and
  position, and never starts on its own.
- A sleep timer, and "Not for me" to skip a song and dislike it.
- Block an artist, or skip explicit songs (Settings > Playback): radio, autoplay and playlists
  pass over them, and a song you pick still plays.
- **Play on** sends the music to a speaker on your network (TVs, AV receivers and network
  speakers that speak DLNA), with the equalizer still on it, or to another output of this PC.
- **Sync by tapping**, in the lyrics menu, fixes lyrics that drift, such as a sped-up version's:
  click the lines as you hear them start.

### Shape the sound

All off until you turn them on, except Match song volumes. Crossfade runs over 2, 5, 8 or 12
seconds; songs of one album play with no gap.

### Fits into Windows

- `Space` plays and pauses, `Ctrl+L` shows lyrics, and `Ctrl+/` lists every key.
- Can start with Windows, paused (off by default).
- On Linux, media keys go through MPRIS, and the tray works where the desktop has one.

### Keep track and share

- Plays that couldn't be scrobbled go later.
- **Stats**, in the sidebar: what you've played on this PC, by week, month, year or all time. It
  stays on this PC.
- Discord status and the local API are off until you turn them on; the local API is
  compatible with Pear's, with [Amuse](docs/local-api.md#amuse) support.
- Switch between your Google accounts and their brand channels.
- **Listen together**: start a room, send its link or code, and friends hear the same song at
  the same moment, each in their own featherplay.

### Make it yours

- **Themes** are in Settings > Window: Catppuccin Mocha and Latte, Dracula, Nord, Gruvbox Dark
  and Light, or your own as a small TOML file.
- **Frosted glass** and **Lyrics glow and depth** are on by default on Windows with the
  graphics card; **Mica** on Windows 11.
- A **player bar visualizer**, Bars or Line in a lane beside the controls, off by default.
- featherplay's own title bar or Windows', and Compact, Standard or Large cards.
- **Accessibility**, in Settings > Window: zoom from 80% to 150%, Reduce motion, a High
  contrast theme, and Mono and Balance.
- English or Português (Brasil), following your system's language unless you pick one.

</details>

[What featherplay does](docs/features.md) has every feature, with its keys and where its
setting is.

<sub>The songs in the pictures are free to share: "California Lullabye", "Invisible Light" and "She Dreams in Blue" by [Josh Woodward](https://www.joshwoodward.com/) (lyrics too), "Origami" and "In This Moment" by [Scott Buckley](https://www.scottbuckley.com.au/), all [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/); "Watching Seabirds Soar (Harmony)" by [DoKashiteru feat. Snowflake](https://ccmixter.org/files/DoKashiteru/24925), [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/). Their cover art is featherplay's own, and the account is a made-up one.</sub>

## The first run

featherplay finds most songs' audio itself, answering YouTube's player challenges with
yt-dlp's solver scripts in a JavaScript engine built into the app
([QuickJS-NG](https://github.com/quickjs-ng/quickjs)). On the first run it prepares YouTube's
current player in the background, which takes a few seconds; songs play meanwhile. For a song
it can't get that way, it falls back to yt-dlp and Deno, which it downloads in the background
on the first run. [The helpers](docs/privacy.md#the-helpers) says where they come from and how
each file is checked.

### Signing in

You don't need an account to listen; your library, likes, history and playlists need one.
Three ways in:

- **Sign in with Google**, the default on Windows: Google's own sign-in page in a small
  Microsoft Edge WebView2 window.
- **Use a browser**: Microsoft Edge, Google Chrome, Brave or Vivaldi (on Linux, Chromium and
  Firefox too), with your passkeys, in a temporary profile, never your own. featherplay keeps
  the session and deletes the profile.
- **Paste from any browser**: a request copied as cURL from its developer tools, a `Cookie`
  header or a cookies.txt file.

featherplay never reads your password. The session goes in Windows Credential Manager, or your
keyring on Linux, and gives the same access as a signed-in browser, so treat it like a
password; **Sign out** removes it. [Signing in](docs/signing-in.md) has each way in full, and
what to weigh before you use your main account.

## Coming from Pear?

Most of Pear's plugins are settings in featherplay: the scrobbler, taskbar controls,
SponsorBlock, Discord Rich Presence, synced lyrics, the equalizer, crossfade, skip silences,
playback speed, album colours, the API server and Amuse, among others. Not there, or only in
part: a full-window visualizer (featherplay has one in the player bar), Transparent Player
beyond Mica, picture-in-picture and Clock. Listen together is featherplay's version of
Music Together.
[Coming from Pear](docs/coming-from-pear.md) goes through every plugin, row by row.

## Linux (experimental)

The same app as on Windows, except: you sign in in your browser; media keys work through MPRIS,
with no taskbar buttons; the processor draws the window, so no Mica, frosted glass or lyrics
glow; under Wayland there are no global hotkeys, quick search shortcut or desktop lyrics; and
stock GNOME shows no tray. Automatic tests start the AppImage, play a song and let it update
itself on Ubuntu 22.04 and 24.04, Debian stable, the latest Fedora and Arch (x86_64), and
aarch64 on Ubuntu, Debian and Fedora. Few people have used it on a real desktop yet, so
[reports help](https://github.com/candygoogy/featherplay/issues), good or bad.

Download `featherplay-x86_64.AppImage` (or `featherplay-aarch64.AppImage`) from the
[latest release](https://github.com/candygoogy/featherplay/releases/latest), then:

```sh
chmod +x featherplay-x86_64.AppImage
./featherplay-x86_64.AppImage
```

It needs FUSE's `fusermount`; without it, add `--appimage-extract-and-run`. In a folder you can
write to, it updates itself. **Show in the app menu** (Settings > Window) puts it in your
desktop's app list and makes `featherplay://` links open it.

Or install the package for your system, which brings what it needs; it tells you of new
versions and links to the newer package:

```sh
sudo apt install ./featherplay_*_amd64.deb      # Ubuntu, Debian
sudo dnf install ./featherplay-*.x86_64.rpm     # Fedora
```

[featherplay on Linux](docs/linux.md) has the ARM files, the `.tar.gz` steps, the packages a
minimal system needs and every [known limit](docs/linux.md#known-limits).

## Troubleshooting

**If playback stops working, update first.** If the latest version fails too,
[open an issue](https://github.com/candygoogy/featherplay/issues) with the text from
**Copy diagnostics** (Settings > Account > About featherplay).

### Many songs "can't play", but they play in a browser or in Pear

Usually a DNS service that routes YouTube through another country, as NextDNS's YouTube option
and some smart-DNS services do. Turn that option off, or turn on **Look up YouTube directly** in
Settings > Playback.
[Songs can't play](docs/troubleshooting.md#many-songs-cant-play-but-they-play-in-a-browser-or-in-pear)
has how to check it.

[Troubleshooting](docs/troubleshooting.md) covers the rest: signing in, VPNs and proxies, boxes
instead of text on Linux, and what to put in a bug report. Security problems:
[SECURITY.md](SECURITY.md).

## Privacy

featherplay sends no telemetry. It connects to YouTube Music and Google for your music and
sign-in, and to GitHub for its helpers and updates. [Listen together](docs/privacy.md#listen-together)
uses a relay to keep room members in sync. Other services
hear from it only when a feature you use needs them: LRCLIB for lyrics, SponsorBlock (asked by
a hash prefix, so it doesn't learn the video), and, once you turn them on, Last.fm,
ListenBrainz, Discord, word-timed lyrics, Google Translate and DNS over HTTPS.
[Privacy](docs/privacy.md) says what each is sent, which folders featherplay uses, and how to
remove everything.

## Local API

For stream overlays, Stream Deck plugins and scripts on your PC. Turn on **API server** in
Settings > Local API; featherplay then answers apps on this PC at `http://127.0.0.1:26538`,
with Pear Desktop's routes under `/api/v1/` and its WebSocket events. Every request needs the
token shown in Settings:

```sh
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:26538/api/v1/song
```

[The local API](docs/local-api.md) lists the routes and events, how they differ from Pear's,
and the Amuse endpoint.

## Build from source

You need Rust from [rustup](https://rustup.rs); `rust-toolchain.toml` names the version.

```
cargo build --release -p featherplay --features gpu
```

`--features gpu` (Windows only) adds the GPU renderer the published exe uses; leave it off on
Linux. The program lands in `target/release/`.

<details>
<summary>Linux packages, build keys and packaging</summary>

On Debian or Ubuntu, the build also needs:

```sh
sudo apt-get install pkg-config clang libfontconfig1-dev libfreetype-dev libxkbcommon-dev \
  libxkbcommon-x11-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
  libasound2-dev libdbus-1-dev
```

Official builds compile in a Last.fm API key and secret and a Discord application ID, from
`LASTFM_API_KEY`, `LASTFM_API_SECRET` and `DISCORD_CLIENT_ID`; without them, Last.fm works with
your own API key and Discord status with your own Custom app ID. Packagers who supply their own
yt-dlp and Deno: `FEATHERPLAY_SIDECARS_DIR` names the folder featherplay takes them from.
macOS: [featherplay on macOS](docs/macos.md#building).

</details>

[CONTRIBUTING.md](CONTRIBUTING.md) covers the tests and a developer's setup, and
[ARCHITECTURE.md](ARCHITECTURE.md) maps the code.

## Credits

- [Slint](https://slint.dev) draws the interface, with [Skia](https://skia.org) through
  [rust-skia](https://github.com/rust-skia/rust-skia); [ytmapi-rs](https://github.com/nick42d/youtui),
  a Rust port of [ytmusicapi](https://github.com/sigma67/ytmusicapi), talks to YouTube Music.
- [yt-dlp](https://github.com/yt-dlp/yt-dlp) and its challenge solver scripts
  ([yt-dlp-ejs](https://github.com/yt-dlp/ejs)) find the audio streams, run in
  [QuickJS-NG](https://github.com/quickjs-ng/quickjs) through
  [rquickjs](https://github.com/DelSkayn/rquickjs), or by yt-dlp in [Deno](https://deno.com).
- [Symphonia](https://github.com/pdeljanov/Symphonia) and
  [opus-decoder](https://github.com/TadeuszWolfGang/Rusopus) decode the audio, and
  [rodio](https://github.com/RustAudio/rodio) and [cpal](https://github.com/RustAudio/cpal)
  play it.
- [LRCLIB](https://lrclib.net), [Unison](https://unison.betterlyrics.org) (from
  [Better Lyrics](https://github.com/better-lyrics/better-lyrics)) and
  [Lyrictified](https://api.lyrictified.xyz) for lyrics, [SponsorBlock](https://sponsor.ajay.app)
  for the segments it skips, and [Last.fm](https://www.last.fm) and
  [ListenBrainz](https://listenbrainz.org) for scrobbling.
- [Manrope](https://github.com/googlefonts/manrope) is the typeface, with
  [Inter](https://github.com/rsms/inter) for the body text on Linux.
- Everyone who sent a pull request or a translation; the [changelog](CHANGELOG.md) names them
  with their changes.
- [Pear Desktop](https://github.com/pear-devs/pear-desktop), whose plugins set the list of what
  featherplay had to do.

Every crate and its licence is in [THIRD_PARTY.md](THIRD_PARTY.md).

## Licence

featherplay is free and MIT-licensed; see [LICENSE](LICENSE). There's no paid tier and no
featherplay account. The interface is made with Slint, used under its
[Royalty-free License 2.0](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md).

<a href="https://slint.dev"><picture><source media="(prefers-color-scheme: light)" srcset=".github/readme/MadeWithSlint-logo-light.svg"><img src=".github/readme/MadeWithSlint-logo-dark.svg" alt="Made with Slint" width="140"></picture></a>

<sub>featherplay is an unofficial player for YouTube Music. It is not made by, endorsed by or affiliated with Google or YouTube. YouTube Music is a trademark of Google LLC.</sub>
