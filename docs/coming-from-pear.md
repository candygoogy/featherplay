# Coming from Pear Desktop

This compares [Pear Desktop](https://github.com/pear-devs/pear-desktop)'s plugins with
featherplay's [Rune interface](features.md). If you installed 0.11.1,
see the [comparison for that version](https://github.com/candygoogy/featherplay/blob/v0.11.1/docs/coming-from-pear.md).

| Pear plugin | featherplay |
|---|---|
| Scrobbler | **Built in.** Last.fm and ListenBrainz, "Scrobble other media", alternative titles and artists, and your own Last.fm API key if you want one. |
| Taskbar Media Control | **Built in** on Windows: Previous, Play/Pause and Next on the taskbar thumbnail. |
| Shortcuts | **Built in.** Media keys and the system's media controls always; your own global hotkeys in Settings > Keyboard (off by default; not on Wayland), and a shortcut for quick search from any app. |
| SponsorBlock | **Built in**, on by default: skips non-music segments in music videos. |
| Discord Rich Presence | **Built in**, off by default, with Pear's options: status text, time display, links, the Play song button, clear after a pause (after a minute by default, or right away), reconnect automatically, and an optional custom app ID. |
| Synced Lyrics | **Built in.** Timed lyrics from LRCLIB or YouTube Music, with plain lyrics as a fallback. Click a line to jump to it. Settings > Lyrics has three sizes, a glow on the current line, optional word timing, translation, romanization, mini player lyrics and desktop lyrics where supported. For karaoke, choose **More > Words alone** on the song's page and press `F11`. **More** also has **Timing** and **Choose other lyrics…**. |
| Notifications | **Built in.** **Song notifications** in Settings > General, off by default. |
| Custom Output Device | **Built in.** Choose the device in Settings > Sound. If it disappears, playback pauses and moves to the default device, or continues with Keep playing when the output device changes. For network speakers (DLNA), use Play on in the player bar. |
| Exponential Volume | **Built in.** The volume slider follows a perceptual curve. |
| Precise Volume | **Built in.** Volume step (Settings > Playback) sets the size of each step to 1, 2, 5 or 10% when you use the mouse wheel over the player bar or press Up or Down. |
| Disable Autoplay | **Built in.** featherplay restores your last session paused and never starts playing by itself. |
| Video Toggle | **Built in.** Audio only, always, plus "Prefer song versions" (plays the song instead of its music video) and "Skip non-music in radio". |
| Album Color Theme | **Built in.** The default accent comes from the current cover. Pick a fixed or custom colour in Settings > Look > Accent. See [Themes](themes.md) for other palettes. |
| Ambient Mode | The cover colours the background of **Now playing** and the player bar. It can also set the accent colour. |
| Transparent Player | **Partly.** On Windows 11 22H2 or later, opt into Mica or Mica Alt in Settings > Look > Background. They need the Default theme and a supported graphics card. [How to enable Mica](features.md#make-it-yours). |
| Blur Navigation Bar | **Built in.** The player bar is frosted glass, and so are menus, dialogs and Up next. Turn it off with Frosted glass in Settings > Look. [What it needs](features.md#desktop-controls-and-shortcuts). |
| Album Actions | **Built in.** Open **Album menu** (⋯) for **Like all songs**, **Remove likes**, **Mark all as “Not for me”** or **Remove all “Not for me”**. Each changes the songs' ratings in your account. |
| Skip Disliked Songs | **Built in**, on by default, as "Skip songs marked “Not for me”" (Settings > Playback). A song you pick yourself still plays. |
| Equalizer | **Built in**, off by default (Settings > Sound): five bands with Bass, Treble and Vocal presets, or your own. |
| Audio Compressor | **Built in**, off by default, as "Even out loudness" (Settings > Sound): Light, or Strong with Pear's settings. |
| Skip Silences | **Built in**, off by default, as "Skip silence" (Settings > Playback): the start and end of a song, or everywhere (silences of 2 s or more inside a song shortened). |
| Crossfade | **Built in**, off by default. In Settings > Playback, choose 2, 5, 8 or 12 seconds. Songs on the same album play without an automatic fade. Turn on **Fade on skip** to fade when you change songs yourself. |
| Playback Speed | **Built in.** Choose 0.5× to 2× in Settings > Playback. Songs keep their pitch unless you turn on **Pitch follows speed**. |
| API Server | **Built in**, off by default, as the [local API](local-api.md): Pear's port, routes and WebSocket, with a token from Settings. |
| Amuse | **Built in**, off by default: [the same endpoint](local-api.md#amuse) on port 9863, for the Amuse widget. |
| Tuna OBS, Lumia Stream | Not as such: overlays, bots and scripts can read the [local API](local-api.md) instead. |
| In-App Menu, Navigation, Unobtrusive Player, Performance Improvement | featherplay has its own menus and a Back button. Closing the window can keep it playing in the tray. |
| Do Not Track, Auth Proxy | Not needed: featherplay has no telemetry. |
| Video Quality Changer, Captions Selector | Not needed: there is no video. |
| Visualizer | **Built in.** Choose Bars (spectrum) or Line (waveform) in Settings > Look > Player bar visualizer. It's off by default. In Now playing, press `F11` to move it below the cover in full screen. |
| Picture-in-picture, Clock | Unavailable. The mini player has **Keep on top**. |
| Music Together | **Built in.** Open **Listen together** in the header and share the room link or code. Everyone streams the music separately. The host chooses who controls playback. Guests can always pause for themselves, then **Catch up**. [What the relay shares](privacy.md#listen-together). |
