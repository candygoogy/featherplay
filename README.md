<!--
  The hero and tiles in .github/readme/ come from the Rune probe's offscreen snapshots
  (see CONTRIBUTING.md). Use the demo fixtures only, with featherplay's own covers,
  the made-up Listener account and the CC BY songs and lyrics credited below.
  The hero shows still-lyrics at 1600 x 1037, 136 seconds into California Lullabye.
  Older pictures stay in that folder for the site, release notes and social preview.
-->

<p align="center">
  <img src=".github/readme/icon.png" width="88" height="88" alt="">
</p>

<h1 align="center">featherplay</h1>

<p align="center">
  <b>A free, native player for YouTube Music on Windows and Linux.</b><br>
  Listen with synced lyrics. No browser tab, account or Premium subscription needed.
</p>

<p align="center">
  <a href="#download"><picture><source media="(prefers-color-scheme: light)" srcset=".github/readme/button-windows-light.svg"><img src=".github/readme/button-windows-dark.svg" height="48" alt="Download for Windows"></picture></a>&nbsp;
  <a href="#linux-experimental"><picture><source media="(prefers-color-scheme: light)" srcset=".github/readme/button-linux-light.svg"><img src=".github/readme/button-linux-dark.svg" height="48" alt="Linux, experimental"></picture></a>
</p>

<p align="center">
  <a href="https://featherplay.candygoogy.dev">Live demo</a> &nbsp;·&nbsp;
  <a href="docs/features.md">Feature guide</a> &nbsp;·&nbsp;
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">
  <a href="https://github.com/candygoogy/featherplay/releases/latest"><img src="https://img.shields.io/github/v/release/candygoogy/featherplay?label=release&amp;labelColor=2c3035&amp;color=ad2040" alt="Latest release and checksums"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/candygoogy/featherplay?label=licence&amp;labelColor=2c3035&amp;color=485467" alt="MIT licence"></a>
  <a href="https://rustyard.store/apps/featherplay/"><img src="https://rustyard.store/badge.svg" alt="Listed on Rustyard"></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset=".github/readme/hero-lyrics-light.png">
    <img src=".github/readme/hero-lyrics-dark.png" width="100%" alt="Now playing highlights the current line of California Lullabye between the sunset cover and the Up next queue. Playback controls run along the bottom.">
  </picture>
</p>

> **Unofficial player.** Google and YouTube don't make, endorse or support featherplay.
> It uses YouTube Music's private web interface, which can change without notice.
> **If playback breaks, update first.**

## Download

Windows is the main platform. For **Windows 10 or 11 on x64**, use the installer
or winget, or run the portable version from any folder.

- **[Installer](https://github.com/candygoogy/featherplay/releases/download/v0.14.2/featherplay-setup-0.14.2.exe)** (recommended) · `featherplay-setup-0.14.2.exe` · 17.18 MB<br>
  Installs for you without an admin prompt. Adds featherplay to the Start menu and
  Settings > Apps. Updates download in the background. Choose **Restart to update**
  when you're ready.
- **winget** · `winget install candygoogy.featherplay`<br>
  Installs the same app from a terminal, on x64 or ARM64.
- **[Portable exe](https://github.com/candygoogy/featherplay/releases/latest/download/featherplay.exe)** · `featherplay.exe` · 46.57 MB<br>
  Needs no installation and tells you when there's an update.

On **Windows ARM64**, including Snapdragon laptops, choose a file with `arm64`
in its name from the [latest release](https://github.com/candygoogy/featherplay/releases/latest).

<!-- TODO(release): once the manifest in packaging/scoop is accepted, show
     `scoop bucket add extras` + `scoop install featherplay` here. -->

[All files and checksums](https://github.com/candygoogy/featherplay/releases/latest) ·
[Linux (experimental)](#linux-experimental) ·
[macOS (experimental, source only)](docs/macos.md)

### "Windows protected your PC"

Windows may show a SmartScreen warning because the installer isn't code-signed.
In PowerShell, run `Get-FileHash featherplay-setup-0.14.2.exe` in the download folder.
Compare the result with the file's SHA256 on the release page. If it matches and you
trust the file, choose **More info**, then **Run anyway**. You can also
[build from source](#build-from-source).

For automatic updates, featherplay [verifies the signature](SECURITY.md#whats-in-scope)
on `SHA256SUMS.txt` with its built-in keys, then checks the file against its checksum.

Uninstalling from Settings > Apps removes
[everything the Windows installation keeps](docs/privacy.md#removing-featherplay).

### Linux (experimental)

Linux needs **glibc 2.35 or newer** on both x86_64 and aarch64. Get the AppImage
for your processor from the [latest release](https://github.com/candygoogy/featherplay/releases/latest).
On x86_64, run these commands in the download folder.

```sh
chmod +x featherplay-x86_64.AppImage
./featherplay-x86_64.AppImage
```

Without FUSE's `fusermount`, add `--appimage-extract-and-run`. The AppImage can
update itself in a writable folder.

The release also has a `.deb` for Ubuntu and Debian, an `.rpm` for Fedora and openSUSE,
a `.pisi` for Pisi Linux (x86_64 only) and a `.tar.gz` archive. For packages,
**Install update** opens your desktop's installer or shows the command to copy.

See the [Linux guide](docs/linux.md) for ARM files, package commands, desktop integration
and [requirements](docs/linux.md#what-it-needs). Media keys work through MPRIS.
On Wayland, [global hotkeys, including Quick search, and desktop lyrics are unavailable](docs/linux.md#known-limits).
Stock GNOME has no tray. [Reports from real desktops help](https://github.com/candygoogy/featherplay/issues).

## The first run

Press `Ctrl+K`, type a song title and press `Ctrl+Enter` to play the top result.
Press `F` for **Now playing**. When synced lyrics are available, click any line
to jump to it. Next time you open featherplay, it restores your queue and pauses
where you left off. Press `Space` to resume.

<details>
<summary>What downloads in the background?</summary>

While you listen, featherplay takes a few seconds to prepare YouTube's current
player. It finds most audio streams itself by running yt-dlp's scripts in
[QuickJS-NG](https://github.com/quickjs-ng/quickjs), a built-in JavaScript engine.
For the rest, it downloads yt-dlp and Deno in the background on first run.
[How featherplay checks these helpers](docs/privacy.md#the-helpers)

</details>

### Signing in

Without an account you can search music, videos and podcasts, browse Home, artists,
albums and public playlists, start a radio, read lyrics and read comments. Choose
**Sign in** in the sidebar for Library, Liked songs, History, your playlists and
saved podcasts.

On Windows, **Sign in with Google** opens Google's page in Edge WebView2.
You can also use Edge, Chrome, Brave or Vivaldi. Linux adds Chromium and Firefox.
If you use a browser, close its window once you're signed in.

featherplay never reads your password. It saves your session in Windows Credential
Manager, the Linux keyring or the macOS login keychain. Treat it like a password.
**Sign out** removes it. Read [Signing in](docs/signing-in.md) before using your
main account or pasting a session from another browser.

## Features

<p align="center">
  <img src=".github/readme/tile-library.png" width="410" alt="Five playlists in the demo library, with the same playlists in the sidebar.">
  <img src=".github/readme/tile-windows.png" width="410" alt="The mini player shows five lines of Invisible Light above the cover, progress bar and playback controls.">
</p>

- **Bring your playlists.** [Drop a playlist file](docs/features.md#import-a-playlist)
  on the window. Preview the matches before you decide which songs to keep.
  You can finish later in [Library](docs/features.md#library).
- **Replay a song without losing your queue.** Press `U` for [Up next](docs/features.md#up-next)
  and expand the count above the current song to replay any of your last 50 plays
  this session. Drag songs into order or save the queue as a [playlist](docs/features.md#playlists).
- **Keep the words in sight.** Follow [lyrics](docs/features.md#listen) line by line
  or word by word. Try karaoke in full screen, or keep the lyrics above other apps
  where supported. If the timing drifts, choose **More > Timing > Sync by tapping**.
- **Play from the Windows tray.** Choose **Keep playing in the tray** when you close the window.
  Click the tray icon for the mini player or use the
  [media keys and taskbar controls](docs/features.md#desktop-controls-and-shortcuts).
- **Listen together.** Send friends a room link or code to play the same song in sync.
  You can also [show a song on Discord or scrobble](docs/features.md#keep-track-and-share)
  to Last.fm, ListenBrainz or both.

[Shape the sound](docs/features.md#shape-the-sound) with headphone tuning, a five-band equalizer,
crossfade and playback speed controls. **Play on** sends the music to a DLNA speaker,
TV or AV receiver with the equalizer still on.

With YouTube Music Premium, choose **Premium** in **Settings > Sound > Streaming quality**
for about 256 kbps. Some songs aren't available in that quality and play in High instead.
Hover over the title in Now playing to see what you're hearing.

[Change the look](docs/features.md#make-it-yours)
with cover colours, a built-in theme or [one of your own](docs/themes.md).

Press `Ctrl+/` for shortcuts. See the [feature guide](docs/features.md) for the new
interface or the [0.11.1 guide](https://github.com/candygoogy/featherplay/blob/v0.11.1/docs/features.md)
for the previous one.

## Why

I listen to YouTube Music every day. I wanted the features I used most in
[Pear Desktop](https://github.com/pear-devs/pear-desktop) without keeping the whole
site open in Electron. In featherplay, one Rust program draws the window and plays
the audio without loading the website. Signing in can open a browser briefly.

I maintain featherplay with help from contributors. It's a young project, with
[releases](https://github.com/candygoogy/featherplay/releases) every few days since
3 November 2026.

### Coming from Pear?

featherplay plays audio only, in Opus or AAC. **Prefer song versions** plays the
song in place of a music video when available. SponsorBlock skips marked intros
and outros. To watch videos, use YouTube Music itself or Pear's picture-in-picture mode.

Most Pear plugins have a [built-in equivalent](docs/coming-from-pear.md).
**Listen together** corresponds to Music Together. Window transparency is limited
to Mica and Mica Alt on Windows 11. There's no picture-in-picture or Clock plugin.

## How light?

With the window minimised on the same PC, each app played a song on repeat for
5 minutes, then paused for 3 minutes.

| | featherplay 0.12.0 | Pear Desktop 3.12.0 | YouTube Music in Edge 156 |
|---|--:|--:|--:|
| Memory while playing | 28 MB | 798 MB | 988 MB |
| Memory while paused | 20 MB | 782 MB | 973 MB |
| CPU while playing | 0.034 % | 0.17 % | 0.14 % |
| CPU while paused | 0.0001 % | 0.05 % | 0.018 % |
| Processes | 1 | 6 to 7 | 9 to 11 |
| Start to music playing | 0.19 s | not measured | not measured |
| Download | [Installer](#download) | 274 MB | comes with Windows |

[See the method and every run](https://featherplay.candygoogy.dev/method) or
[check the Linux figures](docs/linux.md#how-light-on-linux).

<details>
<summary>Windows test conditions</summary>

Memory is the total private memory of each app's processes. CPU is a share of
the whole PC (16 logical processors, a 3840 × 2160 display at 150 %).

The featherplay results are from 28 December 2026. CPU and memory are medians of
three runs with the graphics card drawing the window. In one run with the processor
drawing it, featherplay used 93 MB while playing: only the graphics card's mode gives
memory back while minimised. Startup time is the median of 12 warm starts. The Pear Desktop and Edge results are from 1 November 2026.

</details>

## Privacy

featherplay sends no telemetry and has no analytics or tracking.
Your listening stats stay on your PC.
It connects to YouTube Music, YouTube and Google for music and sign-in, and to
GitHub for helpers and updates. [Listen together](docs/privacy.md#listen-together)
uses a relay to keep everyone in sync.

Other connections depend on the features you use. LRCLIB supplies lyrics.
SponsorBlock gets a hash prefix so it doesn't learn which video you're playing.
Last.fm, ListenBrainz, Discord, word-timed lyrics, Google Translate and DNS over HTTPS
are optional. [Privacy](docs/privacy.md) explains what each service receives, where
featherplay keeps its files and how to remove everything.

## Troubleshooting

**If playback stops working, update first.** If the latest version fails too,
[open an issue](https://github.com/candygoogy/featherplay/issues) and include the text
from **Copy diagnostics** in Settings > About (Settings > Account > About featherplay
in 0.11.1).

The report includes versions, enabled services, proxy type, DNS check, the country
YouTube sees you in, recent errors and how the player found the last few streams.
It leaves out song and account names.

### Many songs "can't play", but they play in a browser or in Pear

Some smart DNS services, including NextDNS's YouTube option, route YouTube through
another country. [Check your DNS](docs/troubleshooting.md#many-songs-cant-play-but-they-play-in-a-browser-or-in-pear),
then turn off that option or enable **Look up YouTube directly** in Settings > Network.

[Troubleshooting](docs/troubleshooting.md) covers sign-in, VPNs and proxies, boxes
instead of text on Linux and what to put in a bug report. For security problems,
see [SECURITY.md](SECURITY.md).

## Local API

For stream overlays, Stream Deck plugins and scripts, turn on **API server**
in Settings > Network. It listens on this PC only, by default at
`http://127.0.0.1:26538`. Copy the token from Settings and use it with every request.

[The local API](docs/local-api.md) has a working example, Pear Desktop's
`/api/v1/` routes, WebSocket events and the differences from Pear.
[Amuse](docs/local-api.md#amuse) has a separate switch. Both are off by default.

## Build from source

Install Rust with [rustup](https://rustup.rs). [`rust-toolchain.toml`](rust-toolchain.toml)
pins the version. On Linux, install the [build dependencies](CONTRIBUTING.md#linux)
first. For a Mac, see [Building on macOS](docs/macos.md#building).
Run this command from the repository root.

```sh
cargo build --release --locked -p featherplay
```

The program in `target/release/` supports both GPU and CPU rendering.
[Contributing](CONTRIBUTING.md) covers setup and tests, including
[optional build keys and packaging your own helpers](CONTRIBUTING.md#running-a-development-copy).
[Architecture](ARCHITECTURE.md) maps the code.

## Credits

The screenshots show featherplay's demo library, its own covers and a fictional account.
The music and lyrics are free to share under the following licences.

- [Josh Woodward](https://www.joshwoodward.com/) wrote "California Lullabye",
  "Invisible Light" and "She Dreams in Blue", including the lyrics.
  [Scott Buckley](https://www.scottbuckley.com.au/) wrote "Origami" and "In This Moment".
  All five are [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
- "Watching Seabirds Soar (Harmony)" by
  [DoKashiteru feat. Snowflake](https://ccmixter.org/files/DoKashiteru/24925)
  is [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/).

<details>
<summary>Software, services and contributors</summary>

- [Rune](https://github.com/anomalyco/rune) draws the interface.
- [ytmapi-rs](https://github.com/nick42d/youtui), a Rust port of
  [ytmusicapi](https://github.com/sigma67/ytmusicapi), talks to YouTube Music.
- [yt-dlp](https://github.com/yt-dlp/yt-dlp) and its challenge solver scripts
  ([yt-dlp-ejs](https://github.com/yt-dlp/ejs)) help find audio streams. featherplay runs
  the scripts in [QuickJS-NG](https://github.com/quickjs-ng/quickjs) through
  [rquickjs](https://github.com/DelSkayn/rquickjs). yt-dlp runs them in [Deno](https://deno.com).
- [Symphonia](https://github.com/pdeljanov/Symphonia) and
  [opus-decoder](https://github.com/TadeuszWolfGang/Rusopus) decode the audio, and
  [rodio](https://github.com/RustAudio/rodio) and [cpal](https://github.com/RustAudio/cpal)
  play it.
- [OPRA](https://github.com/opra-project/OPRA) (including oratory1990, AutoEQ and
  Rtings/AutoEQ) for offline headphone correction data under
  [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
- [LRCLIB](https://lrclib.net) and [Unison](https://unison.betterlyrics.org) (from
  [Better Lyrics](https://github.com/better-lyrics/better-lyrics)) for lyrics,
  [SponsorBlock](https://sponsor.ajay.app) for the segments it skips, and
  [Last.fm](https://www.last.fm) and [ListenBrainz](https://listenbrainz.org) for scrobbling.
- [Manrope](https://github.com/googlefonts/manrope) for headings, Segoe UI on Windows
  and [Inter](https://github.com/rsms/inter) for body text on Linux and macOS.
- Everyone who sent a pull request, a translation or a bug report.
- [Pear Desktop](https://github.com/pear-devs/pear-desktop), whose plugins set the list of what
  featherplay had to do.

Every crate and its licence is in [THIRD_PARTY.md](THIRD_PARTY.md).

</details>

## Licence

featherplay is free under the [MIT licence](LICENSE). There's no paid tier and no
featherplay account.

featherplay is an unofficial player for YouTube Music. It is not made by, endorsed by
or affiliated with Google or YouTube. YouTube Music is a trademark of Google LLC.
