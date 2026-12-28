# featherplay on Linux (experimental)

The Linux build is new. Automatic tests start the AppImage, play a song and let it update
itself on Ubuntu 22.04 and 24.04, Debian stable, the latest Fedora and Arch (x86_64), and the
aarch64 build on Ubuntu 22.04 and 24.04, Debian and Fedora; they also install, start and
remove the `.deb` on Ubuntu and Debian and the `.rpm` on Fedora. Few people have used it on a real
desktop yet, so reports help, good or bad
([open an issue](https://github.com/candygoogy/featherplay/issues)).

Sign in through your browser and close it when you're done. Your session goes in your
keyring. Media keys work through MPRIS. Windows taskbar buttons and Mica are unavailable.
The Rune window can use the graphics card or the processor. **Settings > General > Draw with**
shows which one is active. Wayland also limits global hotkeys, quick search and desktop
lyrics (see [Known limits](#known-limits)).

**The AppImage.** Download `featherplay-x86_64.AppImage` (or `featherplay-aarch64.AppImage`)
from the [latest release](https://github.com/candygoogy/featherplay/releases/latest), then:

```sh
chmod +x featherplay-x86_64.AppImage
./featherplay-x86_64.AppImage
```

It needs FUSE's `fusermount`, which most desktops have; without it, start it with
`--appimage-extract-and-run`. It carries the keyboard and X11 libraries a minimal system may
lack, so it starts there too. In a folder you can write to, it updates itself as the Windows
installer does. From 0.4.1 it also carries update information, and each release a `.zsync`
file, so AppImageUpdate and the tools built on it can update it too, downloading only the
parts that changed.

To give it a place in your desktop's app list, with its icon, turn on **Show in the app menu**
(Settings > General). That's also what makes `featherplay://` links (an invite to a room) open
it. The entry points at the AppImage where it is, and follows it the next time you start it
from somewhere else; turning the switch off takes the entry and the icons away. If
AppImageLauncher or Gear Lever already added featherplay, the switch says so and leaves their
entry alone.

To remove it, turn off **Show in the app menu** and **Start when you log in** (Settings >
General) if they're on, delete the file and the three folders listed under [Privacy](privacy.md#where-it-keeps-things), then remove the
items whose names end in `@featherplay` from your keyring (in Seahorse, for example).

**The .deb and the .rpm.** For Ubuntu, Debian and their kin, and for Fedora. Download the
one for your system from the [latest release](https://github.com/candygoogy/featherplay/releases/latest)
(`amd64` and `x86_64` for most PCs, `arm64` and `aarch64` for 64-bit ARM), then install it
with your package manager, which brings the libraries it needs:

```sh
sudo apt install ./featherplay_*_amd64.deb      # Ubuntu, Debian
sudo dnf install ./featherplay-*.x86_64.rpm     # Fedora
```

It puts `featherplay` in `/usr/bin` and its desktop entry, icons and `featherplay://` links
in the system's folders, and recommends the Noto fonts for other scripts and emoji. A package
can't replace itself, and featherplay never asks for your password. When a new version is
out, it downloads the newer package of the same kind into its cache (checked against the
release's signed checksums, like the AppImage), then offers **Install update**: your
desktop's installer (GNOME Software, Discover and the like) opens it, asks for your password
and puts it in place, while featherplay keeps playing. The next start is the new version, and
the downloaded package is deleted. If nothing on your desktop installs packages, a sheet shows
the command to type instead (`sudo apt install /…/featherplay_X_amd64.deb`, or `sudo dnf
install` for the .rpm), with Copy. With **Download updates automatically** off (Settings >
About), **Get it** downloads the newer package in your browser. To remove it, turn off **Start
when you log in** (Settings > General) if it's on, then `sudo apt remove featherplay` or
`sudo dnf remove featherplay`; your settings, cache and keyring items stay until you delete
them (see the AppImage's steps). These are plain files on the release, not a package
repository: your system's updates don't include featherplay.

**The .tar.gz.** Unpack it and run `./featherplay` in the `featherplay` folder, or install it
for your user, so it shows in your desktop's app list:

```sh
tar -xzf featherplay-x86_64.tar.gz && cd featherplay
install -Dm755 featherplay ~/.local/bin/featherplay && cp -r share/. ~/.local/share/
```

The desktop entry starts `featherplay` from your `PATH` (`~/.local/bin` is on it in most
distributions). This copy tells you of new versions but doesn't install them. To remove it,
turn off **Start when you log in** in Settings > General, then delete `~/.local/bin/featherplay`
and the `dev.candygoogy.featherplay.*` files under
`~/.local/share`, then the folders and keyring items as for the AppImage.

## What it needs

A desktop install has everything already, and the `.deb` and `.rpm` ask for these packages
themselves (the fonts as recommended ones). A minimal one needs glibc 2.35 or newer, a Wayland
or X11 session, PipeWire or PulseAudio behind ALSA, and these packages, plus the Noto fonts
for song titles in other scripts and for emoji. The AppImage brings its own libxkbcommon,
libxkbcommon-x11, libXcursor and libXi (and the few libraries they use), so it doesn't need
those four; the `.tar.gz` needs all of them:

| | Packages | Fonts for other scripts and emoji |
|---|---|---|
| Ubuntu 24.04, Debian 13 | `libfontconfig1 libfreetype6 libasound2t64 libx11-6 libx11-xcb1 libxcursor1 libxi6 libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 fonts-dejavu-core` | `fonts-noto-core fonts-noto-cjk fonts-noto-color-emoji` |
| Ubuntu 22.04, Debian 12 | the same, with `libasound2` | the same |
| Fedora | `fontconfig freetype alsa-lib libX11 libX11-xcb libXcursor libXi libxcb libxkbcommon libxkbcommon-x11 libwayland-client dejavu-sans-fonts` | `google-noto-sans-cjk-fonts google-noto-color-emoji-fonts google-noto-sans-math-fonts google-noto-sans-symbols-fonts google-noto-sans-arabic-fonts google-noto-sans-hebrew-fonts google-noto-sans-thai-fonts google-noto-sans-devanagari-fonts google-noto-sans-armenian-fonts` |
| Arch | `fontconfig freetype2 alsa-lib libx11 libxcursor libxi libxcb libxkbcommon libxkbcommon-x11 wayland ttf-dejavu` | `noto-fonts noto-fonts-cjk noto-fonts-emoji` |

It needs no OpenSSL: its TLS is built in. With `ca-certificates` installed, it trusts the
certificates your system trusts, a company's own included; without it, it still starts and
uses the Mozilla roots it carries.

At the start of a song, featherplay buffers enough audio for the first 100 ms of
playback so ALSA can fill both output periods at once.

## Known limits

- **No tray on stock GNOME**, which shows no tray icons without an extension. Closing the
  window quits. With **Start minimised** enabled, featherplay starts minimised at login.
  Press `Ctrl+M` to toggle the mini player.
- **No global hotkeys on Wayland.** Media keys still work through MPRIS. To open quick search,
  add `featherplay --quick-search` as a shortcut in your desktop's keyboard settings. You can
  copy it in **Settings > Keyboard**, under **Quick search from anywhere**.
- **No desktop lyrics on Wayland.** The desktop controls window placement and which windows
  stay on top. Desktop lyrics are available in an X11 session.
- **The mini player on Wayland** opens next to the tray icon, if the desktop has layer-shell
  (Hyprland, Sway, KDE, COSMIC) and says where the icon was clicked. featherplay can't see
  where the panels are there, so before the first such click it opens at the bottom right.
  With the panel on top, choose a corner in **Settings > General**, under **Mini player opens
  at**. It can't be dragged there. GNOME has no layer-shell, so it puts the window where it likes: a
  rule for it can go by its title, `featherplay mini player`.
- **Boxes instead of text** when the system has no font for a script or for emoji: install
  the fonts above.
- **Proxies** come from **Settings > Network > Proxy** (`http://`, `https://`, `socks4://`,
  `socks4a://`, `socks5://`, `socks5h://`), else `HTTPS_PROXY` or `ALL_PROXY`, not the
  desktop's proxy settings.
- **In WSL with X11**, if the window looks too small, set `WINIT_X11_SCALE_FACTOR` to
  Windows' display scale (`2` for 200 %).

**Light or dark.** On first launch, **Settings > Look** starts at **System** and
follows your desktop's colour scheme. Choose **Dark** or **Light** to set it yourself.

**Reports from real desktops are welcome.** On GNOME and KDE, tell us how the tray
(with the AppIndicator extension on GNOME), window decorations, scaling and app launcher
work. We'd also like to hear about notifications, media keys and widgets (MPRIS), login
startup, browser sign-in and AppImage updates. On X11, try global hotkeys, quick search
and desktop lyrics.

## How light, on Linux

Measured in WSL on the same PC (not a real desktop), featherplay 0.3.0's AppImage
used 85 MB of memory both playing and paused, 0.26 % CPU while playing and 0.001 % while paused,
as a share of the 12 processors WSL had (three runs, the median; the queue played on rather than
repeating one song). It runs as 2 processes: the app and the AppImage's own file server.
