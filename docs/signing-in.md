# Signing in

You don't need an account to listen. You can search, browse Home, artists, albums and public
playlists, start a radio and read lyrics. Sign in for your library, liked songs, history
and playlists.

Choose **Sign in** in the sidebar.
If you're already signed in, choose your name there, then **Switch Google account**, to see
the same options. For the older layout, see
[Signing in with 0.11.1](https://github.com/candygoogy/featherplay/blob/v0.11.1/docs/signing-in.md).

- **Sign in with Google**, on Windows, opens Google's page beside the player. It uses
  Microsoft Edge WebView2, which Windows 11 includes and most Windows 10 PCs have. The
  address above the page comes from WebView2, not from the page, and Google's sign-in
  pages are marked **Google's page**. The window closes by
  itself once you're signed in, and the music plays on meanwhile.
- **Use Microsoft Edge**, **Use Google Chrome** or another browser. The button names the
  browser featherplay will open. If more than one is available, choose **Another browser**
  (the arrow beside it) for the rest. On Linux this can include Firefox and browsers
  installed as Snaps or Flatpaks. If a policy blocks a browser, featherplay names it
  and offers only the browsers you can use.
  If there's no usable browser, choose **Paste from any browser**. On Linux and macOS its
  steps are then already open.

  The browser opens in a temporary profile with its own address bar. You can use passkeys
  and, on Windows, Windows Hello. **Close the browser window once you're signed in.**
  On Windows, featherplay then reopens that profile without a window, on a blank page,
  and asks the browser for the cookies over a private pipe. On Linux it reads the
  profile's cookie file directly. It keeps the YouTube Music session and deletes the
  temporary profile. If you leave the browser open, featherplay closes it after 15 minutes
  and still checks for a session. [Signing in on macOS](macos.md) works a little differently.
- **Paste from any browser** uses your browser's developer tools.
  1. Open music.youtube.com in a private window and sign in.
  2. Press F12, open the Network tab, type browse in its filter and reload the page.
  3. Right-click the browse request and choose Copy as cURL.
  4. In featherplay, choose **Paste and sign in**, then clear your clipboard.

  Close the private window after copying: a pasted session can still stop working when the
  browser it came from signs out or renews it.

  It takes **Copy as cURL** (bash or cmd) or **Copy as PowerShell** from Chrome, Edge, Brave
  or Firefox, a bare `Cookie` header, or the contents of a `cookies.txt` file, as
  cookie-export extensions and yt-dlp's `--cookies` write it; featherplay keeps only the
  YouTube cookies that haven't expired.

featherplay never reads your password. It keeps the session in Windows Credential Manager,
the desktop keyring on Linux or the login keychain on macOS. The session gives the same
access to your account as a signed-in browser, so treat it like a password.
When YouTube Music renews the session cookies as featherplay loads its page, featherplay
updates the saved copy. If featherplay can't confirm that it saved your sign-in,
you can still listen for this run. You'll need to sign in again next time.

If YouTube Music refuses a request, featherplay checks whether you're still signed in.
An unclear answer leaves your sign-in in place. If Google asks for consent, choose
**Open in browser** to review your choices on YouTube Music.
If the session ends while **Choose an account** is loading, choose **Sign in**
to see the sign-in methods or **Try again** to refresh the account list.
Until the lookup succeeds, pressing `Esc` won't select the default account.
Opening the methods keeps your library and saved session in place.

While you stay signed in, comment drafts appear only on the channel where you wrote them.
Switch back to resume typing. Signing out or completing a new sign-in clears all drafts.
If you have a draft or a comment is still sending, repeat the same sign-in or sign-out
choice while the warning is visible to continue. If you start or change a draft during
sign-in, featherplay asks you to sign in again before checking the new session.
Comments are read-only during that check, while you switch channels and during sign-out.
If you cancel or the change fails, you can keep typing where you left off.

To remove your saved sign-in, choose your name in the sidebar, then **Sign out**.
Choose **Sign out** again to confirm. This also clears the library cache and the podcast positions,
played marks, show speeds and episode details saved while signed in. Profiles under the
same system account share one saved sign-in. Signing out removes it for all of them.

If featherplay warns that podcast data may still be on this PC, close any program
using those files and restart featherplay. At startup it tries again to clear
the data and remove [damaged copies](privacy.md#where-it-keeps-things) left by older versions.

If someone else will sign in here, turn on **Also stop playback and clear the
queue, pins, playlist folders, listening stats, unfinished imports and old logs for every
account used here** before you confirm. This deletes them for good. The playlists in the
folders stay in your YouTube Music library. Your other settings stay. Last.fm and ListenBrainz
stay connected either way. Disconnect them separately in Settings > Scrobbling.

yt-dlp never receives your session cookies. For audio streams, featherplay uses your
session only for age-restricted songs or when YouTube asks for a sign-in on your network.
[Privacy](privacy.md#what-featherplay-connects-to) explains when that choice carries over
to later songs. If you set a custom **Proxy** in Settings > Network,
WebView2 and browser sign-in go through it too. A proxy with a username and password is the
exception: featherplay won't hand those to a browser, nor sign in around the proxy, so those
two ways say so and you paste from any browser instead.

## Is my account safe with it?

featherplay saves the session in your system's credential store and uses it with YouTube
and YouTube Music.
It's still an unofficial player using YouTube Music in a way Google doesn't support; if that
worries you, sign in with a second account. To keep your password out of featherplay's
windows entirely, choose **Use Microsoft Edge** (or another browser) and sign in there.

## When it doesn't work

[Troubleshooting](troubleshooting.md#signing-in-doesnt-work) covers blocked browsers,
sign-ins that aren't picked up and sessions that last only until you quit.
