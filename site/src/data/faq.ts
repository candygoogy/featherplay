// The questions people ask before installing an unofficial player, in three groups. Facts
// from the repo's README; the sign-in answer follows the Windows browser sign-in as it is on
// main since November 2026 (the browser opens plainly, you close it, featherplay reads the
// session afterwards), as Linux has done since 0.4.1.
import { links, repo } from "./links";
import { linuxTesting } from "./release";

/** An answer's paragraphs. Two marks, nothing else: `**…**` the run-in that names a paragraph's
 *  case (set bold), `*…*` the name of a thing the visitor will look for (set in the medium
 *  weight). The words are the README's; the marks only set them. */
/** A pair is a paragraph with other words on a phone: what a desktop does, told to someone who isn't
 *  at one. */
export type Faq = { id?: string; q: string; a: (string | [desk: string, phone: string])[]; link?: { href: string; text: string } };
export type FaqGroup = { id: string; title: string; items: Faq[] };

export const faqGroups: FaqGroup[] = [
  {
    id: "q-about",
    title: "About featherplay",
    items: [
      {
        id: "official",
        q: "Is featherplay official?",
        a: [
          "No. featherplay is an independent, unofficial player for YouTube Music. It isn’t made by Google or YouTube and isn’t affiliated with them.",
          "Because it’s unofficial, a change on YouTube’s side can break playback until featherplay is updated. If something stops working, update first.",
        ],
      },
      {
        q: "Is it free?",
        a: ["Yes. It’s free and open source under the MIT licence, with no paid tier or featherplay account."],
      },
      {
        id: "systems",
        q: "Does it run on Linux or macOS?",
        a: [
          "**Windows is the main platform.** featherplay uses the Windows media overlay, taskbar buttons, notification area and Credential Manager.",
          `**There’s also an experimental Linux build:** an AppImage, a .deb (Ubuntu, Debian), an .rpm (Fedora, openSUSE) and a .tar.gz, for x86_64 and aarch64, plus a .pisi (Pisi Linux) for x86_64, on glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 or later). It comes with featherplay’s own title bar (or your desktop’s frame in *Settings > General > Title bar*) and follows your desktop’s light or dark style. ${linuxTesting} Few people have used it on a real desktop yet, so reports help. macOS can be built from source, with no download yet.`,
        ],
        link: { href: links.linux, text: "Linux: the steps and the known limits" },
      },
      {
        q: "What does it sound like?",
        a: [
          "High is the default. It uses Opus when available, at up to 160 kbps. In *Settings > Sound > Streaming quality*, you can choose *Standard* for AAC at about 128 kbps. A change takes effect on the next song.",
          "With YouTube Music Premium, choose *Premium* for about 256 kbps. featherplay requests songs with your account and falls back to High if needed. *Sound path* shows the quality you’re hearing.",
        ],
      },
    ],
  },
  {
    id: "q-account",
    title: "Your account",
    items: [
      {
        q: "Do I need an account?",
        a: [
          "No. Without signing in, featherplay searches music, videos and podcasts, opens artists, albums and public playlists, shows Home and Explore, plays songs with their radio and lyrics, and lets you read comments.",
          "Sign in for your library, liked songs, history, likes, playlists and saved podcasts.",
          "When you’re signed in, songs you play for more than a few seconds go into your YouTube Music history by default. *Add what I play to my history* in Settings > Account turns that off.",
        ],
      },
      {
        id: "sign-in",
        q: "How does signing in work?",
        a: [
          "**On Windows,** featherplay opens a small sign-in window, *Microsoft Edge WebView2*, with Google’s own sign-in page. You sign in there as you would in a browser. featherplay doesn’t read your password; the code is open. Once you’re in, it keeps the YouTube Music session from that window and closes it. The main window never contains a browser. Windows 11 includes WebView2, and most Windows 10 PCs have it with Edge.",
          "**To use your own browser on Windows,** choose *Use Microsoft Edge*, *Use Google Chrome*, *Use Brave* or *Use Vivaldi*, or another channel of Chrome, Edge or Brave, or Yandex Browser. The browser opens as you’d start it yourself, in a temporary profile, with its own address bar, your passkeys and Windows Hello. Sign in, then close the browser. Once it has closed, featherplay opens that profile again without a window, keeps only the YouTube Music session and deletes the profile. If you close the browser before you’ve signed in, nothing is kept; if you leave it open, featherplay closes it after 15 minutes and still keeps a sign-in you finished. Your own profile is never touched.",
          "**Linux** has no sign-in window. You can use Chrome, Chromium, Firefox, Edge, Brave, Vivaldi, Opera, Opera GX or Brave Origin, including Snap and Flatpak versions. featherplay reads the session from the closed browser’s temporary profile itself.",
          [
            "**With any other browser,** choose *Paste from any browser*: sign in at music.youtube.com in a private window, press F12, open the Network tab, type browse in its filter and reload, then right-click the browse request, pick Copy and then Copy as cURL, and paste it into featherplay.",
            "**With another browser on your computer,** choose *Paste from any browser*. Sign in at music.youtube.com in a private window and open the browser’s developer tools. In Network, filter for *browse* and reload. From the browse request’s menu, choose Copy, then Copy as cURL. Paste it into featherplay.",
          ],
          "**The session is kept** in *Windows Credential Manager*, or on Linux in your desktop’s keyring (the Secret Service, such as GNOME Keyring or KWallet). yt-dlp never receives your session cookies. The session gives the same access to your account as a signed-in browser, so treat it like a password. *Sign out* from your account menu in the sidebar or in *Settings > Account* removes it.",
          "At *Premium* quality, featherplay uses your account to request songs. At *High* and *Standard*, it usually asks without signing in. It can retry with your session for an age restriction, a bot check or a song that YouTube says is unavailable to visitors. After a bot check it can keep using your session on that route for 30 minutes.",
        ],
      },
      {
        q: "Is my account safe with it?",
        a: [
          "Your YouTube Music session, your Last.fm session and API key, your ListenBrainz token, the local API’s token and your proxy’s user name and password are stored in Windows Credential Manager or on Linux in your desktop’s keyring. Without a keyring, featherplay keeps your Linux sign-in only until you quit. Your browser uses a temporary profile for sign-in. yt-dlp never receives your session. If you save settings to a file in *Settings > General*, accounts, cookies, passwords, tokens and proxy details stay on your PC. The code is public for anyone to read.",
          "It is still an unofficial client, using YouTube Music in a way Google doesn’t support. If that worries you, sign in with a second account, or listen without signing in.",
        ],
      },
      {
        id: "connects",
        q: "What does it connect to?",
        a: [
          "featherplay sends no telemetry. The app contacts the *Listen together* relay when you start a room, check an invite or join. It checks the room before you confirm. It connects to YouTube Music, YouTube and Google for your music, covers, streams and sign-in, and to GitHub to fetch yt-dlp and Deno in the background on the first run, to update yt-dlp and, by default, to check for featherplay updates. If GitHub is unreachable, Windows can fetch yt-dlp from this site. Deno also has its own download server.",
          "On www.youtube.com, opening *Comments* reads the current video’s discussion and sends your posts or votes when signed in. Search contacts www.youtube.com only when you open *Videos* or retry the YouTube results, sending your words without sign-in or account cookies so this request stays out of your account’s search history. Signed in, featherplay also reads www.youtube.com to check which playlists already contain a song, find liked videos missing from YouTube Music, and read that channel’s playlists for saved podcasts missing from YouTube Music.",
          "LRCLIB gets the song’s title, artist, album and length only while lyrics are on screen, on the desktop or shared on Discord. It also gets your searches in *Choose other lyrics*.",
          "With *Lyrics timed by the word* on, Unison gets the video ID. If it can’t match a music video, it also gets the title, artist, album and length. It’s off by default and used only while lyrics are on screen, on the desktop or shared on Discord.",
          "Google Translate gets lyrics when you turn on *Translate* or *Romanize* (including *Romanize lyrics* under Discord). Translation sends the first eight lines, then the rest unless Google detects your chosen language. Romanize uses matching readings in the lyrics first, and sends other lines for Latin letters.",
          "SponsorBlock is on by default for music videos and uploads. It gets the first four characters of a hash of the video’s ID, without the full ID.",
          "Last.fm and ListenBrainz hear from it only if you connect them. Discord hears from it only if you turn on *Discord status*, through the Discord app on your own PC. With *Discord status* on, featherplay checks the cover link Discord returns on media.discordapp.net (with no account or Discord token) so it can fall back to the video’s picture if Discord can’t load the cover. *Live lyrics* is off by default; with it, *Discord status* and *Show lyrics* on, lyrics can load in the background and your current line and lyric format go to Discord. Google’s or Cloudflare’s DNS over HTTPS is asked only with *Look up YouTube directly* on, and only for YouTube’s server names. A custom SOCKS4 or SOCKS5 proxy disables these lookups.",
          "The *Listen together* relay shares playback and room details. It deletes the room when it ends. Cloudflare sees your IP address. The relay uses a daily hash of it to limit abuse. For *Play on*, featherplay searches for DLNA speakers on your local network only while the Play on menu is open (turn this off in *Settings > Sound > Find speakers on the network*), and streams only on your local network while a speaker plays.",
        ],
      },
    ],
  },
  {
    id: "q-use",
    title: "Using it",
    items: [
      {
        id: "from-pear",
        q: "I use Pear Desktop. What carries over?",
        a: [
          "Most of Pear’s plugins are settings in featherplay: the scrobbler (Last.fm and ListenBrainz), taskbar media controls, shortcuts and media keys, SponsorBlock, Discord status, synced lyrics, a playback speed slider (0.5× to 2× in 1% steps, with *Pitch follows speed*), a player bar visualizer, Listen together and notifications are built in. Its local API supports Pear’s routes and WebSocket. Tools that rely on Pear’s sign-in prompt won’t connect. They need to accept a token from Settings. featherplay never shows the video, so if you watch the music videos, use YouTube Music itself.",
        ],
        link: { href: links.pearPlugins, text: "Compare the plugins" },
      },
      {
        q: "Does it work with stream overlays and Stream Deck?",
        a: [
          "Yes, if the tool accepts a token. Turn on *API server* in *Settings > Network* and copy the token into the tool. Overlays, Stream Deck plugins and scripts on your PC can then see what’s playing and control it.",
          "Amuse support, a switch in the same place, answers the Amuse now-playing widget on port 9863. It only reads, and it has no token, so while it’s on, any app on your PC can see what’s playing. Of websites, only the Amuse widget’s page can.",
        ],
      },
      {
        id: "listen-together",
        q: "How does Listen together work?",
        a: [
          "Open *Listen together* in the header (or in *Settings > Playback*) to start a room and send its link or code. Friends open the link or type the code under *Listen together > Join a room*, confirm the prompt, and follow the host’s playback in their own copy of featherplay.",
          "The app checks the invite with the relay before you confirm. The relay shares the song, position, play or pause, the host’s next few songs, room settings and the names you enter. It also handles playback controls and reports when a guest can’t play a song. It gets no audio, chat or account details.",
        ],
      },
      {
        id: "speakers",
        q: "Can it play on TVs or network speakers?",
        a: [
          "Yes. Support for DLNA speakers, TVs and AV receivers is experimental. Open *Play on* in the player bar to pick one, or switch between this PC’s own outputs. featherplay sends its own audio stream over your local network, so the equalizer, *Even out loudness*, *Skip silence* and SponsorBlock still apply (a few seconds behind).",
          "Speakers are searched for only while the Play on menu is open, and *Settings > Sound > Find speakers on the network* turns the search off.",
        ],
      },
      {
        q: "Does it download anything else?",
        a: [
          "Yes. On first run, featherplay fetches two helpers in the background. When it can’t find a stream itself, it uses yt-dlp and Deno. A song that needs them may have to wait.",
          "Both come from GitHub. If GitHub is unreachable, Deno can come from its own server and the Windows version of yt-dlp from this site. featherplay checks each file against a built-in SHA256 checksum and deletes any file that doesn’t match.",
          "After that, featherplay updates yt-dlp at most once a day, plus one extra check the first time a song fails after startup.",
        ],
      },
      {
        id: "cant-play",
        q: "Some songs won’t play. Why?",
        a: [
          "If YouTube says a song is unavailable to visitors and you’re signed in, featherplay tries once with your account before skipping it. Some songs aren’t licensed in the country YouTube thinks you’re in. featherplay dims those songs and skips them in the queue.",
          "If YouTube refuses the audio file partway through a song, featherplay tries to keep playing from the same spot using another stream. If playback stops, press *Play* to try again from there.",
          "If many songs fail but play in a browser, the usual cause is a DNS service or filter that sends YouTube to its own servers in another country, as NextDNS’s YouTube option and some smart-DNS services do. featherplay may then say “Songs can’t play: DNS reroutes YouTube.” Turn that option off in your DNS service, or turn on *Look up YouTube directly* in *Settings > Network*: featherplay then asks Google’s or Cloudflare’s DNS over HTTPS for YouTube’s servers only.",
          "On a VPN or proxy, YouTube sometimes asks to confirm you aren’t a bot. If you’re signed in, featherplay falls back to a signed-in lookup automatically; if you’re signed out or YouTube still blocks that network, playback stops with a notice so you can sign in, switch servers, or set a custom *Proxy* (HTTP, HTTPS, SOCKS4 or SOCKS5) in *Settings > Network*.",
        ],
        link: { href: links.cantPlay, text: "How to check, in the README" },
      },
      {
        id: "uninstall",
        q: "How do I uninstall it?",
        a: [
          "**Installed:** uninstall it from *Settings > Apps*. That removes everything featherplay keeps: settings, cache, the helpers, the sign-in window’s data, its entries in Credential Manager and its entry for starting when you sign in.",
          "**Portable, with featherplay also installed:** quit it and delete only the exe. The installed copy uses the same folders and saved sign-in.",
          "**Portable on its own:** turn off *Start when you sign in to Windows* in *Settings > General* if it’s on, quit featherplay and run featherplay --unregister in its folder. Then delete the exe and its two folders, %APPDATA%\\featherplay and %LOCALAPPDATA%\\featherplay, and remove the Windows Credentials whose names end in .featherplay in Credential Manager.",
          "**Linux:** turn off *Show in the app menu* and *Start when you log in* if they’re on, then remove the package (sudo apt remove featherplay, sudo dnf remove featherplay, sudo zypper remove featherplay or sudo pisi rm featherplay), delete the AppImage, or remove the unpacked .tar.gz and what you installed from it in ~/.local. If no other copy of featherplay stays, delete ~/.config/featherplay, ~/.cache/featherplay and ~/.local/state/featherplay, then remove the items whose names end in @featherplay from your keyring.",
        ],
      },
      {
        q: "How do I report a bug?",
        a: ["Open an issue on GitHub. Say what you did, what you expected and what happened, and add the version or *Copy diagnostics* from *Settings > About*."],
        link: { href: `${repo}/issues`, text: "Open an issue on GitHub" },
      },
    ],
  },
];
