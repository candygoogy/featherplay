featherplay for Linux (experimental)
====================================

featherplay is a light native player for YouTube Music: https://featherplay.candygoogy.dev/
This archive holds the same program as featherplay-<arch>.AppImage, as plain files.

  featherplay       the program; run it from here, or install it as below
  share/            its desktop entry, icons and AppStream metadata
  LICENSE           featherplay's licence (MIT)
  THIRD_PARTY.md    the licences of the code it includes

Run it where it is:

  ./featherplay

Or install it for your user, so it shows in your desktop's app list:

  install -Dm755 featherplay ~/.local/bin/featherplay
  cp -r share/. ~/.local/share/

The desktop entry starts `featherplay` from your PATH; ~/.local/bin is on it in most
distributions. It also opens featherplay://join links (listen together) once your desktop
has read it; if a link doesn't open featherplay, run
`update-desktop-database ~/.local/share/applications`. To remove it, turn off "Start when
you log in" (Settings > General) if it's on, then delete ~/.local/bin/featherplay and the
files named dev.candygoogy.featherplay.* under ~/.local/share.

Updates: this copy tells you when a new version is out, but doesn't install it. The AppImage
updates itself in a writable folder. For all users, install the package for your system
with its libraries. The examples below are for x86_64. Pisi Linux packages are x86_64 only.

  Ubuntu and Debian   sudo apt install ./featherplay_*_amd64.deb
  Fedora              sudo dnf install ./featherplay-*.x86_64.rpm
  openSUSE            sudo zypper install ./featherplay-*.x86_64.rpm
  Pisi Linux          sudo pisi install ./featherplay-*.x86_64.pisi

A package install offers updates through the desktop installer or a command to copy.

What it needs: glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36, openSUSE Leap 16.0 or newer),
fontconfig, FreeType and ALSA (with PipeWire or PulseAudio behind it, as desktops have),
a Wayland or X11 session and its libraries (libxkbcommon, with libwayland-client, or with
libX11, libX11-xcb, libxcb, libxkbcommon-x11, libXcursor and libXi).
A desktop distribution usually has all of these. Rune can draw with the CPU when Vulkan is unavailable.
(The AppImage carries its own libxkbcommon, libxkbcommon-x11,
libXcursor and libXi; this archive carries no libraries.) Its TLS is built in (no OpenSSL needed); it trusts the
certificates your system trusts, and with none installed, the Mozilla roots it carries.
By default settings go in ~/.config/featherplay, the cache in ~/.cache/featherplay and
logs in ~/.local/state/featherplay/logs.
