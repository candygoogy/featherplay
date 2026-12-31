# Troubleshooting

If playback breaks, update first: YouTube changes things, and a new version is usually the
fix. ["Windows protected your PC"](../README.md#windows-protected-your-pc) is in the README,
because most people meet it there; the README also has a short version of
[many songs "can't play"](#many-songs-cant-play-but-they-play-in-a-browser-or-in-pear).
The questions people ask before installing are answered on
[the website](https://featherplay.candygoogy.dev/#questions).

For 0.11.1, see [Troubleshooting for that version](https://github.com/candygoogy/featherplay/blob/v0.11.1/docs/troubleshooting.md).

## Going back to 0.11.1

- If you saved a proxy login in a newer build, enter the username and password again in 0.11.1.
- If you remove an account's last pin in 0.11.1, it may return on restart. Remove it in the newer build instead.

## Playback stopped working

If the connection drops, featherplay retries the download. Skipping a song
and going back to it starts the retries over. If playback stops, you keep
your place and queue, even if you were seeking. When Windows or
NetworkManager on Linux reports the connection is back within two minutes,
featherplay tries once to resume. Pausing, signing out or losing your login
cancels this attempt. If the song hasn't started within those two minutes,
check your connection and press **Play** to try again from the same spot.
The connection message closes when the song starts again.

If a stream fails while paused, you keep your place. Press **Play** to try
the same song again or **Next** to skip it.

If YouTube is limiting requests, wait a while before pressing **Play**.
If this happens while finding or buffering the next song, the current
song keeps playing. For five seconds, featherplay remembers which song
was refused, even if you edit the queue. If you reach that song in the
meantime, playback stops there until you press **Play**.

If the proxy needs a login, check **Settings > Network > Proxy** and press **Play**.

If YouTube can't send the song or sends the wrong part after a seek,
featherplay asks for a fresh stream address once.
If that also fails, press **Play** to retry from the same spot or **Next** to skip it.

If the disk is full, free some space. If featherplay can't write to the audio cache,
check that you can create files in the [cache folder](privacy.md#where-it-keeps-things).
Press **Play** to try the same song again. A missing audio cache is recreated.

If three songs in a row break off in the first few seconds, playback stops
even with **Repeat the list** on. Try another song with **Next** or
**Previous**. A manual skip clears earlier failures.

If playback still fails, update featherplay. If the latest version fails too,
[open an issue](https://github.com/candygoogy/featherplay/issues) with the text from
**Settings > About > Copy diagnostics**.

## Many songs "can't play", but they play in a browser or in Pear

The usual cause is a DNS service or filter that routes YouTube through its own servers in another
country, as NextDNS's YouTube option and some smart-DNS services do. YouTube then applies
that country's licensing and answers "This video is not available". A browser or Pear can
still play them, because they talk to `music.youtube.com`, which such rules tend to leave
alone.

To check, choose **Settings > About > Copy diagnostics**. The `DNS:` line says `normal`, or
names the addresses outside Google's own ranges that YouTube's servers resolve to, and
`YouTube's region:` is the country YouTube sees you in (often `unknown`). To fix it, either:

- turn that option off in your DNS service, then flush the DNS cache (`ipconfig /flushdns`
  on Windows, `resolvectl flush-caches` with systemd-resolved; a router can keep old answers
  for a while), or
- turn on **Look up YouTube directly** in Settings > Network. featherplay then asks
  Google's or Cloudflare's DNS over HTTPS for YouTube's servers only, falls back to
  your system's answer if that fails, and does
  nothing behind a proxy. Songs that need the yt-dlp helper still go by the system's DNS.

## Signing in doesn't work

- **A browser is unavailable on Windows.** A policy on your PC can turn off the connection
  featherplay uses (`RemoteDebuggingAllowed`). Choose **Another browser** beside the
  browser name if available, or select **Paste from any browser**.
- **"This browser blocked sign-in" on Linux.** Chrome or another Chromium-based browser
  may have kept the cookies locked with your desktop's keyring, which featherplay never asks for,
  though it starts the browser with `--password-store=basic` to keep them out of it. A
  wrapper or a policy may override that. Try Firefox, or **Paste from any browser**.
- **Nothing happens once you've signed in in a browser:** close the browser window
  featherplay opened. featherplay reads the session only once that browser has closed.
- **Google asks for consent.** Choose **Open in browser** and review the choices on
  YouTube Music. A refused request alone doesn't mean your session expired.
- **"featherplay couldn't save your sign-in" on Linux.** The session lasts until
  featherplay quits. Check that GNOME Keyring, KWallet or another Secret Service is
  running, then sign in again. On KDE Plasma (especially on Arch-based distributions),
  KWallet ships without an `org.freedesktop.secrets` D-Bus service file, so nothing
  starts it on demand: check that KDE Wallet and its Secret Service API are enabled in
  System Settings, and install `kwallet-pam` (with a Blowfish wallet matching your login
  password) so it starts and unlocks at login. Without `kwallet-pam`, you can let D-Bus
  start it on demand. Create the folder if it isn't there:

  ```sh
  mkdir -p ~/.local/share/dbus-1/services
  ```

  In it, save a file named `org.freedesktop.secrets.service` with all three of these lines:

  ```ini
  [D-BUS Service]
  Name=org.freedesktop.secrets
  Exec=/usr/bin/ksecretd
  ```

  If `/usr/bin/ksecretd` doesn't exist, as on older Plasma 6, use `/usr/bin/kwalletd6`.
  Then log out of the desktop and back in, and sign in to featherplay again.

## A show saved on YouTube is missing

Check **Library > Playlists**. If the creator hasn’t marked the show as a
podcast on YouTube, it stays with your other saved playlists.

## A cover is missing

If a saved cover is damaged, featherplay fetches it again. If the new picture
appears but can't be saved, check that you can write to the
[cache folder](privacy.md#where-it-keeps-things). The next time featherplay
needs the picture, it can try again.

## The window won't draw properly

In **Settings > General > Draw with**, choose **Processor** to try drawing the window
without the graphics card. On Windows, if the card becomes unavailable, featherplay
switches to the processor and tries the card again. If **Processor** was your choice,
it stays that way. Effects such as **Frosted glass** need the graphics card.

## Boxes instead of text, or a tiny window (Linux)

Boxes mean the system has no font for a script or for emoji. [What it needs](linux.md#what-it-needs)
lists the Noto fonts to install. For a small window in WSL with X11, see
[Known limits](linux.md#known-limits). To enlarge text and controls, use
**Settings > Look > Zoom**.
Under WSLg the first song can also stay silent for several seconds, which is WSLg's sound.

## How do I report a bug?

[Open an issue](https://github.com/candygoogy/featherplay/issues) with what you did, what you
expected and what happened, and the version from **Settings > About**.
**Copy diagnostics** on that page copies this as plain text: the versions, whether you're signed
in, which services are on, whether you chose a sound device, the kind of proxy and where it was
set, the DNS check, the country YouTube sees you in, the last errors, and when and how the last
five songs got their stream. It names no song, no device and no proxy address.

**Open log folder** in Settings > About shows the [logs](privacy.md#where-it-keeps-things)
for the last five runs. Look for the date and time you started featherplay in the file
name. A crash report, if there is one, is beside the log. Logs can include song IDs,
settings changes, times and errors, and no titles or artists. Cookies, tokens and keys are
masked in both, and neither names your account. Look through a file before you post it.

## Behind a proxy

Set **Proxy** in Settings > Network to route featherplay through an `http://`, `https://`,
`socks4://`, `socks4a://`, `socks5://` or `socks5h://` proxy (or `host:port`, with optional
`user:pass@`). It takes precedence over environment and system proxies, applies to all HTTP
requests and yt-dlp (credentials go to yt-dlp through environment variables rather than
command-line arguments), and disables **Look up YouTube directly** while set. Unauthenticated
custom proxies also apply to the sign-in window and browser sign-in.

When **Proxy** is blank, featherplay and its helpers go through `HTTPS_PROXY`, else on Windows
the proxy Windows is set to use (Settings > Network > Proxy): the one "Automatically detect
settings" finds, else the setup script's, else the proxy set by hand. On Linux, featherplay
follows `HTTPS_PROXY` or `ALL_PROXY`.

## Settings are missing after a restart

If featherplay can't read its settings when it starts, it waits 5 seconds, runs without them and
says so: a proxy set in featherplay isn't in use until the next start. Mostly another program has
the file open for a moment. If it says so at every start, check that your user may read
`settings.toml` in the
[settings folder](privacy.md#where-it-keeps-things). featherplay never replaces a file it can't
read, so nothing you change is kept until it can.

A settings file that can be read but is damaged or empty is kept beside the new one as
`settings.toml.broken-<date>-<time>`, and featherplay says where. The new settings have no proxy,
and scrobbling, Discord, adding to your history, SponsorBlock and update checks are off until you
turn them on again. If you set the same proxy again before you close featherplay, it finds the
login saved for it. To go back, quit featherplay, repair the old file and rename it to
`settings.toml`.

## "YouTube wants a sign-in" or "YouTube blocked this network"

When YouTube flags a VPN or proxy IP with its bot check ("Sign in to confirm you're not a
bot"), featherplay automatically falls back to a signed-in stream lookup if you are signed in.
If you are signed out, playback stops with "YouTube wants a sign-in. Sign in or change
VPN/proxy." If YouTube still blocks a signed-in lookup on that IP, playback stops with
"YouTube blocked this network. Try another VPN or proxy." Sign in, switch VPN server, or set
another **Proxy** in Settings > Network.
