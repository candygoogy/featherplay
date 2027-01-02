# Changelog

Notable changes to featherplay, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the version numbers follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed

- A screen reader that has just started hears the right time from the seek bar, not the time of an earlier moment.

## [0.14.2] - 2027-01-02

### Added

- Start something else with songs you added still waiting in **Up next** and choose **Play next** to put them after the new song in order.
- Search offers **Did you mean…?** when YouTube Music suggests another spelling. Choose it to search with the same filter.
- **Edit playlist…** lets you change the name and description of your own playlists. It keeps your draft if the playlist changes on another device.
- **Settings > Sound > Streaming quality** now offers about 256 kbps with YouTube Music Premium. Songs use your account for Premium and fall back to High if needed. **Sound path** shows the quality you hear. High remains the default, and featherplay remembers your Premium choice if your subscription lapses.

### Changed

- In **More > Playback speed**, use the slider to adjust speed in 1% steps from 0.5× to 2×, or choose **1×** to return to normal.
- Automatic crossfades now skip buffered silence at the start of the next song, keeping a short lead-in before the first note.
- If a page gets no answer while you're offline, featherplay tries to load it again up to three times, sooner when the connection returns. You can still choose **Try again**.
- On Windows, the player opens with Windows' own animation, and rises from the taskbar when it returns from the tray. Reduce motion leaves both out.
- Tips fade in and out and pick up a little of the cover colour over the player bar and Up next.
- Tips in the player bar stand right above their button instead of above the bar.
- Choose **Pronunciation** and **Translation** from one menu beside **More**. The pronunciation lights up with the voice. Long lines can turn a phrase at a time while the translation stays in place.
- Connections to music and artwork services now use HTTP/1.1 throughout.
- Right-click a song in a playlist you can edit or a waiting song in **Up next** to remove just that copy. Both menus offer the same **Undo** as the selection bar.
- The bars on the playing song keep moving while you use the window and settle when you switch away.
- With **Premium** selected, the song featherplay opens with is ready at Premium when you press Play. Songs that top out at High can start sooner too. The sound device wakes as the window opens, and again as you point at Play or rest on a song, so the press is heard without a wait. If your account offers High quality Opus, featherplay plays it straight away.
- The website demo shows the same cover controls and playing bars. On Home and Explore, keyboard focus moves to the other arrow at the end of a shelf.

### Fixed

- At **Standard** and **High**, a song that only Premium members can play starts about three seconds sooner if your account has Premium. It also plays again when you come back to it hours later.
- The seek bar and synced lyrics no longer slip back up to a quarter of a second as a song starts or featherplay fetches the next one.
- On the song page, lyrics and **Up next** fit beside the cover in more window sizes instead of taking turns.
- The button that takes you back to what's next in **Up next** rises from the player bar and fades as the list glides back.
- In **Up next**, a radio's choices fade out before the arrow instead of showing through behind it.
- Menus, including the ones on **Lyrics**, keep their words and cover in view as they open and close.
- On Search and artist pages the arrows dim at the ends of a shelf. Keyboard focus stays on the available arrow.
- Short windows put the cover above the list so Play stays visible when you zoom in.
- Search filters take less room and keep Podcasts and Episodes together when the last filter would wrap alone.
- The headings on Home, sidebar labels and buttons beside Play line up with their neighbours.
- The headphone search field and highlighted row stay inside the list as it opens and closes. The list stays still once open.
- Double-clicking a dropdown closes it without changing the setting, even with a slower double click.
- When you lose the connection and get it back, featherplay stays on the page you were on, with your search, its filter and the way back. **Up next** stays open too. It used to go to Home.
- **Streaming quality** keeps showing Premium when featherplay opens without a connection.
- On the Liked songs shortcut, the heart fades out as the Shuffle button appears over it.
- On Windows, a maximised window no longer shrinks and grows again when you leave full screen.
- Round buttons on cover art have a thin light edge. The picture dims as the controls appear, including when you reach them by keyboard.
- The **...** button on a cover opens its menu at the button. The menu used to open beside whatever had the keyboard focus, often the big cover in Search.
- A song blocked in your country, or one YouTube is still processing, is passed over in about a second. featherplay used to spend 3 to 7 seconds on it each time.
- **Next**, **Previous** and automatic playback skip songs YouTube just said were unavailable without waiting for another check. Pick the song yourself to try again.
- Opening or closing **Now playing** on a podcast episode no longer leaves its notes lying over the page below. Home keeps its **Up next** list while the page opens.
- The lyrics timing controls line up with Play. The words stop above the controls, even when they take two rows.
- Songs made for kids can start sooner. When the first player says a song is
  unavailable, featherplay tries an AAC stream at both Standard and High quality.
- At High or Standard, if YouTube refuses anonymous playback of the current
  or next song, featherplay can send its ID with your account. If that is refused
  too, it doesn't repeat this last try for the song in that session.
  This also works with play history off and doesn't add a play to your history.
- Changing accounts or channels drops streams prepared with the previous account.
  Only anonymous streams are saved for the next start.
- When YouTube refuses a song's audio file, featherplay can keep playing from the same
  place using the song's HLS playlist. If playback still fails partway through, press
  **Play** to try again from where it stopped.

## [0.14.1] - 2026-12-31

### Added

- In **Settings > Sound**, choose a headphone model for each output and compare **Original** and **Tuned** at about the same loudness. **Sound path** shows what reaches the device.
- Play live YouTube stations from search or a link. After a pause, playback resumes live.
- Organize playlists in folders in the sidebar and Library. Deleting a folder keeps every playlist.
  You can include folder names and playlist IDs when you save your settings to a file.
- Remove a playlist, album or artist from **Recent** in the sidebar with ✕, `Delete` or its menu.
  An older row may take its place. Choose **Clear** to remove all of Recent. Both actions offer **Undo** and leave your library alone.

### Changed

- **Playlist menu** and **Album menu** on a page open at the button, with the same commands and order as in the sidebar. For selected songs, the playlist's menu shows only their commands.
- The sidebar puts **Pinned** and **Recent** under their own headings. What your library doesn't have says **Not saved** or **Not subscribed**, and its menu can add it.
- Dropdowns in Settings, Charts, Library, playlists, podcasts and sign-in open from the current choice. The selected row has a check at the end, and long names wrap. In a narrow window, the section name in **Settings** is one of them.
- The account menu, **Play on**, **Playback speed** and **Sleep timer** mark what is chosen in the same way as a dropdown.
- When you close the window while music plays, the question gives the song and its artist a line each. The **Remember my choice** switch sits below both answers.
- Your name and the gear for **Settings** share the last row of the sidebar, which leaves more room for playlists. Your name opens the account menu.
- Hover over an empty search field to see its keyboard shortcut, including in **Settings**.
- Covers look sharp sooner when you open **Now playing**. On a slow connection, the extra detail fades in.
- In **Now playing**, titles under the cover wrap more evenly across two lines.
- Close an update to keep it for later. **Update** now has its own row in the sidebar, above your name, and **What's new** is a link in **About**.
- In the side panel, lyrics move together, and lines sung close together stay in view when they fit.
- The lyrics buttons show a speech bubble with quotation marks, including **Back to the line** in the side panel.
- Keep your place when opening lyrics from the side panel or when a correction arrives. **Translate** and **Romanize** sit beside **Lyrics** while the words are open.
- Music pages start beside the sidebar. Covers fill the available width and fade at the edge where a shelf continues.
- Loading shapes follow the page colour and leave room for covers, text and controls, including the artist’s name and top songs.
- **Library**, search, episodes and **Moods & genres** show loading shapes too. Songs and covers fill the window, and the page moves less when they arrive.
- On a first start with an account, **Home** shows the place of its first pick and a row of covers while it loads, so the shortcuts stay where they are.
- The **Comments** tab keeps sorting and the count together. Replies and long comments open in place, and **More** appears on hover or focus.
- Choose ⓘ beside a setting, a low-contrast theme warning or **Sitting this one out** to read more without moving the page; a soft edge shows where to scroll. Clicking the setting's switch changes it and closes the card in one go.
- **Like** and **Lyrics** are spaced evenly with the playback buttons in the player bar.
- Linked names underline on hover and keyboard focus. **Newest** and **Most in here** highlight the whole row.
- Press Enter on an artist in **Now playing** or the player bar to open their page with **Play** focused.

### Fixed

- A double click on an answer in a dropdown only chooses it, and leaves what is beneath the list alone.
- Lists and Home scroll more smoothly when the mouse moves a little as you turn its wheel.
- Opening a podcast, playlist, album or artist keeps the cover in place while the page loads.
- Keyboard focus stays on a playlist's **Playlist menu** button when its songs arrive.
- If the tray goes away and comes back while the window asks before closing, Enter no longer lands on **Close featherplay**.
- When a live station ends on its own, the **End of song** sleep timer finishes with it instead of stopping the next song.
- In **Listen together**, your **End of song** timer keeps you paused even if the host pauses before switching songs.
- On Windows, running a portable copy or using its `--unregister` option leaves the installed player's Start menu shortcut, startup setting and `featherplay://` links alone.
- On Windows, an interrupted update keeps a playable copy. If files are in use during removal, you can close them and try again from Settings.
- Long comments scroll inside the editor. Opening a reply brings its buttons into view. A saved reply names its recipient and takes you back to the right comment, even in a long discussion.
- Screen readers explain why **Post**, **Reply** or **Save** is disabled and report it as busy only while sending.
- Songs without comments say **No comments yet** and live stations say that comments are unavailable, instead of **Couldn't load comments**.
- Deleting a comment keeps keyboard focus in the discussion. Voting leaves the date visible.
- **Remove from library** appears in a saved playlist’s menu while the owner is being checked and becomes available when the check finishes.
- On Windows, the window no longer freezes for up to a few seconds just after it opens while the PC is busy.
- Scrolling through a long **Home** feed stutters less when many covers load at once.
- Library keeps your place as playlists and albums load, even if you scroll or resize the window at the same time.
- On Windows, scrolling with a high-resolution mouse wheel no longer slows down and then surges halfway through a steady spin.
- Library, long playlists, comments and full-page lyrics scroll more evenly on a fast screen.
- Partway down a page, opening or closing **Up next** keeps the song you were reading in place in Search, on artist pages and in playlists.
- Hovering over the tray icon shows the current song position even while the window is hidden.
- Small buttons give their labels and arrows more room on hover and keyboard focus. Comment thumbs stay aligned as counts change.
- Switching songs in the website demo takes less time.
- The mini player centres the song title and artist beside the cover, even when the title wraps.
- When you skip twice quickly, cached lyrics in the mini player now fade in at the same time as on the song page.
- The ⋯ menu on the song page stays where you opened it while you try **Cover and words**, **Words alone** and **Cover**. With the keyboard, the focus ring stays on your choice.
- On the website, Firefox keeps your place when you reload a scrolled page and the font arrives late.
- A playlist drag now lands on the intended row even when a cover loads and a key is pressed as you let go.
- On Linux, the player bar shows the full playback error beside **Try again** in an 800-point window.
- The arrows on artist pages move a whole page of albums even just after a resize.
- A song dropped into **Up next** stays in the gap you chose if playback advances as you let go.
- A delayed key press on **Undo** or **Close** can no longer act on a new message. A message that briefly disappeared stays ready to use.
- After a short message without buttons, such as **Link copied**, the **Undo** of your last change to Up next, folders, Shortcuts, Recent or your library returns.
- In a narrow window, messages also show while the sidebar is open.
- In **Room details**, pressing Escape in a guest's menu returns to that guest's button.
- **Word by word** follows Arabic and Hebrew from right to left, including on lines that mix languages.
- **Word by word** keeps the line timing when the words consistently come several seconds early or late and there are enough of them to compare.
- Short songs can keep their original Japanese or Korean lyrics when some lines in the closest LRCLIB match are romanized.
- Turning off **Skip silence** takes effect on the current song. In **Listen together**, it also rests for the host while someone listens along, and its seek-bar marks return when you're alone again.
- During long instrumental breaks, **Live lyrics** on Discord now return to the usual song card even without a blank line in the lyrics.
- **Live lyrics** on Discord clear the old line sooner after a seek when **Time** is set to **No time** or a song has no length, move to the next song without waiting after an unanswered first line, and retry a refused cover as soon as the limit allows.
- If a song ends while Last.fm or ListenBrainz is still connecting, featherplay keeps the listen. If it can’t tell whose account is connected, it asks again without waiting for another song.
- If switching to another Last.fm or ListenBrainz account fails, you can try again without losing the previous login.
- If Last.fm or ListenBrainz can’t be disconnected because your PC keeps the saved login, Settings now says so and lets you try again.
- Reconnecting while another program holds the scrobble queue’s file no longer sends the same listens twice.
- Clearing **Listening stats** during a ListenBrainz import keeps songs you play afterwards. Imported listens stay cleared even if you close the app right away.
- Without a saved account choice, the account switcher marks the Google account the session actually uses instead of a brand channel.
- Searches started from Quick search, Settings or Library now appear in the search box's recent searches right away.
- Disabled **Save** and **Clear** buttons in **Up next** are no longer announced as busy by screen readers.
- In **Settings**, the Discord **Minutes** stepper now announces its translated name to screen readers.
- In **Settings > Playback**, unblocking the last blocked artist now closes the empty list, keeps keyboard focus on the page, and stops **Blocked artists** from staying in unrelated Settings searches.
- In **Quick search** while following a **Listen together** room, pressing Enter or clicking an artist, album, playlist or show now opens its page, and songs no longer show **Open**.
- In **Settings > General**, failing to change startup at sign-in now says so instead of mentioning an app menu entry.
- On Linux, the window now provides its own icon to Wayland desktops that support it (such as KDE Plasma 6.3 and newer) and to X11, so the AppImage and .tar.gz show featherplay's logo in the taskbar without a desktop entry.
- Episode notes now show headings, bold and italic text, and inline links.
- Colour emoji, missing across the Linux app since 0.14.0, are back in titles, comments, lyrics and episode notes.
- On Linux, featherplay now picks up a desktop keyring that starts after it, restoring saved sign-ins automatically when the keyring appears within a minute and saving new sign-ins once it is running.

## [0.14.0] - 2026-12-30

### Highlights

- Lower a song's pitch as you slow it down, or raise it as you speed it up.
- Take your settings to another computer without copying your accounts.
- Search YouTube Music and YouTube together in **Videos**.
- Follow podcast chapters and read episode notes in **Now playing** or the queue.
- Install the Linux `.rpm` on openSUSE Leap and Tumbleweed as well as Fedora.

### Added

- In **Settings > General**, save your preferences to a file and review what will turn on before you apply it. **Undo** keeps any media shortcuts you changed afterwards.
- Turn on **Pitch follows speed** in **Playback speed**. Songs keep their pitch by default. Podcasts always do.

### Changed

- Pronunciation and translation are a little larger on the song page. Up next, the mini player and desktop lyrics keep their line breaks.
- **Romanize** and **Translate** show when they're waiting and let you retry a failed request from the song page.
- If Google limits requests, both buttons explain the wait. Reopening the same song no longer repeats the notice.
- On a show page, **Hide played** sits beside the sort order. Each episode has **Notes** and a button to mark it played or unplayed. Jump back 15 seconds or forward 30 in the player bar.
- Long episodes show the time left in hours and minutes.
- In the queue, **Earlier** counts both songs and episodes.
- After you reopen the app, **Play** can start the last song sooner.
- With **SponsorBlock** on, the player wakes less often between marked sections.
- **Videos** replaces the **All videos** switch. YouTube Music results come first, followed by **More from YouTube**. Each video appears once.
- Search has one list of recent searches. The field shows what you can search for and its tooltip shows `Ctrl+K`.
- Settings puts short explanations in each row. **More** and **What's sent** open longer notes. **Needs** takes you to the required setting.
- **Live lyrics** on Discord show just the line being sung, without a symbol or the album. A **Lyric format** of your own stays as it is.
- **Live lyrics** on Discord change up to every 5 seconds instead of every 7, so fewer lines are skipped.
- Discord no longer repeats the title of a single as its album.
- **Comments** comes after **Lyrics** and before **Related** in Up next.
- Open **More** to edit or delete your comment. Confirm a deletion or discard a draft without losing your place in the discussion.
- Like counts sit inside **Like**. The first like leaves **Dislike** and **Reply** in place.

### Fixed

- A podcast removed from your library offers **Save to library** again when you open it from History.
- Shows you save appear in **Library > Podcasts** even if you reopen the app offline.
- **Playlists** and **Podcasts** keep the results from YouTube when YouTube Music fails to load.
- **Translate** keeps translations when a song opens in several languages. It skips lines that differ from the original only in spacing, capitalisation or punctuation.
- Lyrics and the seek bar follow a speed change even during the first half of a crossfade.
- Changing playback speed no longer makes the seek bar jump backwards.
- Album covers are less likely to flash blank when you restore a minimised window.
- If your session expires while you write a comment, the message says that the unsent comment was cleared.
- When you search Settings and choose a result, the top bar no longer hides it.
- After you click a Search filter, the arrow keys move between filters. Press `Tab` to move into the results.
- The Discord preview shows the app name and any album you share. It shows only your own status.
- The **Now playing** background stays visible when you resize the window with **Up next** open.
- After you move a song with the keyboard in a playlist, `Enter` and the song menu still act on that song.
- After a restart, opening a list restores missing hearts on songs you liked.
- You can pause and resume a playlist from its page even when **Find in playlist** has no matches.
- Screen readers announce **Back 15 seconds** and **Forward 30 seconds** as buttons without an on or off state.
- If a listening room disconnects or ends, the message says your music continues only if it's still playing.
- The connection warning clears when the interrupted song starts playing again.
- If you open the top search result from its cover, going back puts the keyboard focus there again.
- In the player and mini player, `Space` presses the button you focused with the keyboard. After a mouse click or a quick return to the mini player, it plays or pauses.
- You can type in Quick search as soon as you reopen it, even while the old window is fading out.
- In **Library > Songs > In your library**, pause and resume the current song from the top of the list.
- Searching a show finds played episodes even when **Hide played** is on.
- **Library** includes saved YouTube playlists and podcasts that YouTube Music leaves out.
- A playlist you just saved stays in your Library after a restart while YouTube catches up.
- Podcast playback continues if the next page loads just as an episode ends. If it takes too long, retrying adds the next page to the queue.
- With **Repeat the list** on, a podcast no longer keeps asking for more pages on every round.
- **Romanize** fills gaps in the pronunciations that come with lyrics and keeps matching lines even if the answer is incomplete.
- Partly romanized lyrics no longer replace the original script. With **Word by word** off, the player prefers results in the original script from LRCLIB.
- **Live lyrics** on Discord change as a line starts instead of up to a few seconds later, and wait while the song buffers instead of running ahead.
- If Discord can't load the cover, featherplay sends the video's picture when available.
- In **Liked songs > Videos**, podcast episodes keep their controls, notes and saved position. The player no longer checks them for SponsorBlock segments.
- Pasted links to **New Episodes** and **Episodes for later** open those lists.
- When there's no desktop installer for an RPM update, featherplay shows the `zypper` command on systems with `zypper` but no `dnf`.
- On Windows, the mini player and Quick search no longer flash white when opening or closing.
- On Linux, updating the D-Bus library stops another program's invalid message from cutting featherplay off from the desktop ([RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740.html)).

## [0.13.0] - 2026-12-29

### Highlights

- Open **Comments** in **Up next** to read what people say about the song. With a
  verified channel you can post, reply and vote.
- Podcasts have their own pages with notes, chapters and saved progress. Pick up
  unfinished episodes from **Home**.
- Turn on **All videos** in Search to find videos across YouTube and play their audio.
- Tune a radio in **Up next** without interrupting the song.
- Share **Live lyrics** on Discord. It's off until you turn it on.
- If the connection drops, **Play** resumes the same song where you left off.

### Added

- Install featherplay on Pisi Linux (x86_64) and get package updates in the app.
- Share **Live lyrics** on Discord, off by default ([#55](https://github.com/candygoogy/featherplay/pull/55), by lawlightxx).
- Turn on **All videos** in Search to find videos across YouTube and play their audio.
  In a narrow window, open Search to see the switch.
- Tune a radio in **Up next** without interrupting the song or losing your picks.
- Open **Comments** in Up next to read the current recording’s discussion, expand replies and jump to a time in the song.
- With a verified channel, post, reply, vote and manage your comments.
- Set playback speed for a podcast without changing it for music.
  Skipping between the two switches speed without overlapping the audio.
- Pause at the end of a chapter after opening an episode with chapter times.
- Resume recent unfinished episodes from Continue listening on Home.
- See the show cover in small episode tiles when available.
- Stop after the last queued episode unless Repeat is on. The sleep timer can pause at the end of an episode.
- Load lyrics and related songs for episodes only on request.
- Jump back 15 seconds or forward 30 in an episode, including in the mini player.
- See time left on episodes, mark them played or unplayed and hide finished episodes on a show.
- Search for podcasts and episodes. Choose the episode order on a show and find titles and dates as you load more.
- Open episode notes and links, and jump to a chapter or timestamp.

### Changed

- Word timings for lyrics now come from Unison and LRCLIB.
- Sleep timer and Playback speed show the selected option on the right. The timer stays in place as it closes.
- **+15 min** no longer shortens a sleep timer set for the end of a long episode or list.
- The mini player starts smaller. Use the diagonal arrows to switch sizes. It remembers your choice.
- Settings opens faster.
- Covers that are not saved on your PC yet appear sooner when a page opens.
- Lyrics in **Up next** move more smoothly as the next line starts.
- The **More** menu in the player bar and its timer and speed panels open faster with a click.
- Pressing **Next** several times cancels requests for songs you skipped.
- Moving songs in a long queue uses less memory.
- **Now playing** opens faster and changes songs more smoothly.
- The background in **Now playing** keeps up better as you resize the window.
- Home updates the artist picture in place.
- Quotation marks now stand for **Lyrics** in the player and Settings.
- On Windows, drawing with the processor uses less memory after 30 seconds
  minimised or in the tray.
- Messages with actions have a Close button. Confirmations such as **Saved to** stay for six seconds.
- Home shows its first shelves sooner. The rest follow while you look.
- Search suggestions keep coming on a slow connection.

### Fixed

- If YouTube limits requests while you seek, **Play** resumes at the spot you chose, even
  when the next song was ready to play.
- A damaged cover can load again if featherplay couldn't save its replacement.
- Episodes started from their details now name the show and link to it under **Playing from**.
- Leaving a show while the next episodes load no longer cuts the queue short.
- Show playback continues when the only matches on a page are unavailable or marked to skip.
- Lyrics that race by in a few seconds no longer hide readable lyrics, even with a credit after the song ends.
- Comment drafts reappear when you switch back, even on the channel selected automatically at sign-in.
- If you have a draft or a comment is still sending, repeat your sign-in or sign-out choice while the warning is visible.
- Comments are read-only during sign-in checks, channel changes and sign-out.
- After a failed channel switch, you can rate songs and albums again.
- **Refresh** in Comments now drops deleted replies and offers new ones in open threads.
- **Load more** keeps the comment editor available in long discussions.
- If you leave Comments during the check before sending, the draft and cancellation message are visible when you return.
- When YouTube asks you to wait, **Post** becomes available again even while playback is paused.
- **Find podcasts** now shows and removes recent searches from Music even after using **All videos**.
- LRCLIB matches with a known, close length come before those with no length.
- featherplay checks the title and artist on LRCLIB matches and keeps line timing when the word file disagrees.
- The Unison credit now separates the source and the contributor with a dot.
- The **Use LRCLIB** switch fits in the lyrics menu in Brazilian Portuguese.
- Unison lyrics wait for a recording check so a late reply no longer switches the words mid-song.
- For short or romanized lyrics, the player keeps the original lines when the timing is ambiguous.
- If a lyrics service fails, playing the song again checks for missing lyrics.
- If the stream loses its connection or YouTube limits requests, **Play** now resumes the same song where you left off.
- On Windows, and on Linux with NetworkManager, featherplay tries once to resume the song when a lost connection returns within two minutes.
- If you sign out or the two minutes run out, **Play** starts a fresh request.
- The connection message closes when the same song starts playing again.
- Going back to a song after a network error gives it all its retries again.
- If a stream fails while paused, the player keeps your song and position.
- If a server sends the whole song again after a break, playback continues from the missing part.
- If a stream server fails, featherplay tries one fresh address at your current position.
- If YouTube limits requests just before a song change or crossfade, the player waits for **Play** before asking for the next song again.
- After YouTube limits requests, queue edits and **Undo** keep the five-second wait for that song.
- Playback stops retrying if each download cuts off after just a few bytes.
- A download that delivers only a few bytes a minute no longer leaves the player loading forever.
- A full disk or a blocked audio cache no longer makes the player skip songs.
- **Try again** after a failed radio change can reconnect an offline account.
- If a proxy asks you to sign in, the player points you to Settings.
- If a change of sound output pauses the music, a message tells you how to resume.
- If headphones disconnect between two gapless songs, **Play** resumes the new song.
- If playback fails on a guest's PC, the guest can press **Play** or **Catch up** when ready.
- Joining a room stops a network retry from restarting your previous song.
- A room's automatic skip respects the host's pause and keeps track of songs that failed.
- **Repeat the list** no longer cycles through songs that break off as soon as they start.
- **Repeat this song** stops if YouTube refuses the song.
- Skipping a song yourself clears earlier playback errors, even if you only heard a few seconds.
- On Linux, a song could start with a split second of sound followed by a brief gap.
- On Linux, an unfamiliar D-Bus message could stop media controls, notifications,
  the tray or the keyring from responding.
- After the last song ends, **Play** starts where you moved the seek bar. Seeking
  from a media control also updates the bar before the first play.
- While Autoplay is loading, **Play next** and **Previous** take effect immediately.
  Turning Autoplay off with no playable songs left also pauses the output.
- If all remaining songs are skipped, Autoplay and radio ask for more once.
  When those songs are skipped too, the player tells you why it stopped.
- Undoing **Not for me** lets radio continue after the song you brought back.
- Radio remembers where to continue if your filters skipped a whole batch.
- Damaged Autoplay or position details in a saved queue no longer make the queue disappear after a restart.
- When the Settings section list is hidden, **Back to music** now sits to the left of the search field.
- On Windows, leaving full screen with Mica or Mica Alt no longer leaves a second title bar behind.
- Songs added with **Add to queue** stay after a long playlist even if you
  remove a song while it loads and turn shuffle off.
- On some AMD graphics cards, Task Manager could count a window's graphics
  memory again after each resize or return from the tray.
- Pausing from the local API or losing your audio output during an import preview
  no longer restarts the main queue.
- An import preview no longer restarts the queue after YouTube limits requests or a proxy asks for a login.
- Muting with the keyboard stops the last movement of the volume wheel.
- Cancelling a mini-player volume drag keeps the last wheel setting after restart.
- Copying or importing a playlist now fixes both length and angle brackets in the suggested name.
- Zooming in on **Import playlists** keeps the file instructions readable in a narrow window.
- At high zoom, playlist forms show the privacy choices at full contrast and keep **Cancel** in view.
- At high zoom, **Add to playlist** keeps playlist names and both recovery button labels readable.
- Search and Quick search show and announce labels such as **Song** and **Artist** in your language.
- Quick search keeps your choice after an unrelated playlist edit. If the only match is deleted,
  `Enter` still searches for what you typed.
- Search keeps your highlighted suggestion when a playlist edit finishes elsewhere.
- In Library > Songs, **Shuffle** and **Play** stay in view when you zoom in.
- At high zoom, **Choose other lyrics** shows a full match and keeps both bottom buttons in the dialog.
- **Choose lyrics** opens over a narrow queue so you can see and select matches.
- Lyrics timing buttons and the instructions for tapping along fit at 150% zoom.
- The **2×** speed button and its focus ring fit in the player bar menu at 150% zoom.
- Resizing or zooming keeps the focused album or queue tab in view.
- A held seek, mini player rating or rating from the tray menu no longer carries over to the next copy of the same song.
- You can see the full keyboard outline around the first and last results in **Choose other lyrics**.
- Keyboard outlines fit inside the tabs in **Up next**.
- The first and last covers on a scrolling shelf keep their whole keyboard outline.
- A damaged play date can no longer make **All time** in Stats too large to open.
- In **Liked songs**, switching back from **Videos** now includes a song you liked while looking at the videos.
- Starting a room no longer shows a late error from an invitation you cancelled.
- If the system tray disappears while **Hide in tray** has focus, pressing Enter no longer quits featherplay.
- Resume an episode in its last minute even when the show lists only whole minutes.
- One damaged podcast bookmark or missing show detail no longer hides other saved positions or the queue.
- featherplay no longer keeps damaged copies of podcast data. It removes old copies at startup and sign-out and warns if any remain.
- On Windows, switching away from **Mica** or **Mica Alt** no longer leaves the window briefly see-through while other content loads.
- If the system tray disappears while you’re choosing what closing the window does, Enter no longer changes how the app starts.
- Pressing Enter again after **Unblock** no longer unblocks the next artist.
- When people leave **Listen together**, the keyboard stays on a visible **Copy invite link** button.
- Pressing **Zoom in** or **Zoom out** repeatedly now keeps the same button in view and focused.
- Opening a setting from search leaves room above the highlighted row.
- In Settings, a rejected value and the explanation now stay visible above the player after **Save** or Enter.
- Hints for invalid settings now follow the app language if you change it while editing.
- In small windows, the question about closing featherplay now fits on two lines when needed.
- In **Stats**, the first and last dates keep keyboard focus so pressing Enter again leaves the player alone.
- In **Stats**, long date ranges and messages for empty periods now fit at high zoom.
- In **Listen together**, showing an invitation code keeps it and its buttons above the player at higher zoom.
- If **Listen together** refuses an invitation code, the explanation now stays in view while you edit it.

## [0.12.0] - 2026-12-28

### Highlights

- We rebuilt the interface with Rune. On wide screens, **Now playing** has room
  for **Up next** beside the lyrics.
- It's lighter and faster than 0.11.1 on the same Windows PC. Playing with the window
  minimised takes 28 MB of memory, down from 50 MB, and with **Home** open 173 MB, down
  from 277 MB. Press play as soon as it opens, and your last song sounds 0.19 seconds
  after launch, half the time it took.
- [Import a playlist](docs/features.md#import-a-playlist) by dropping a CSV, TXT, JSON
  or M3U file on the window. Listen to the matches before you decide which to keep.
- Open **Up next** (`U`) and click the count of earlier songs to replay any of your
  last 50 plays this session. Your queue stays in place. A song on repeat appears once
  ([#47](https://github.com/candygoogy/featherplay/issues/47)).
- LRCLIB can now supply word timings, even for lyrics you chose in an older version.
  **Sync by tapping** works for slower recordings too.
- **Repeat the list** loops your selection and any songs you added, even for a radio
  or a single song. Radio and Autoplay add nothing until you turn repeat off.

### Playlists and Up next

- When importing, accept first matches together and leave uncertain versions for
  review. You can undo the group without losing later edits. Unfinished imports stay
  in Library across restarts. If a reply is lost while adding songs, **Add the rest**
  checks the playlist before sending more.
- **Copy to a new playlist…** makes your own copy of a playlist or Liked songs.
  Choose the order and who can see it. **New playlist** keeps repeated songs and
  shows the count once featherplay can check it.
- Hover over **Add to playlist** for recent playlists. Rows stay in place as the
  list refreshes. A tick marks playlists that already have the song.
  When adding several songs, featherplay skips the ones
  it recognises as duplicates
  ([#53](https://github.com/candygoogy/featherplay/issues/53)).
- Drag songs, albums or artists onto a sidebar playlist or **New playlist**. Drop a
  song on **Liked songs** to like it. You can undo additions and renames.
- When a copy or import creates a playlist, the success message offers **Open**
  and **Delete…**. After **Add the rest**, it offers **Open** only.
  If the count is late, the import keeps its playlist and the record of songs sent.
- When you confirm **Rename** or **Delete**, featherplay checks the playlist
  with YouTube Music. If the name changed, featherplay asks again with the new
  name. If the check fails or the playlist is no longer yours, nothing changes.
  After a failed rename or deletion, **Try again** asks for confirmation.
  If adding songs fails, **Try again** lets you choose a playlist for the missing songs.
- Playlists include the audio of videos that aren't music. The last line tells you
  how many items were unavailable.
- Mixes, Recaps and personalised playlists show their covers. If a cover fails to
  load, featherplay tries again. Lists without artwork use the first four songs' covers.
- Drop songs, albums or playlists between songs in **Up next** or on its button to
  add them at the end. Drag covers from Search, Library or shelves on Home, Explore
  and artist pages. If nothing is playing, the first song starts. Otherwise you can
  undo the addition.
- Quick search keeps songs you queue with `Shift+Enter` in order. A slow radio or
  album request no longer replaces a newer choice.
- featherplay saves the song, position and queue sooner. After a restart,
  **Playing from** remembers the playlist and switching off Shuffle restores its order.

### Home and Library

- Shelves fit whole covers across a small window, even with **Up next** open.
  The arrows line up with the last cover.
- In smaller windows, Search and Settings show their full hints and keyboard
  shortcuts whenever they fit.
- Search opens in one panel with your own words first. Press `Enter` to search
  or use the arrow keys to choose a result. **Play** appears on its cover.
- Home offers music before you sign in and shows your saved albums, artists and
  playlists offline. If only part of a list loads, you can see the count and
  retry on the same page. Home no longer offers **Try again** after the last shelf.
- On Home, long song titles and the remaining time stay clear of **Pause**.
  Queuing another song no longer moves the title and credits. The song controls
  stay in view when you zoom in.
- Page through **Shortcuts** with the arrows, a touchpad or `Shift` and the wheel.
  Drag cards to pin or rearrange them. **Show only pins and recent** shortens the sidebar.
- Type the start of a name to jump to it in Library. Select cards or songs with
  `Ctrl`+click, `Shift`+click or `Ctrl+A`, then play, queue or add them to a playlist.
  **Remove** takes selected albums, artists and saved playlists out of Library.
  **Undo** puts them back.
- **Liked songs** opens on your music. Other liked videos appear under **Videos**.
  **Find in playlist** and the sort button no longer cover songs as you scroll.
- **Podcasts** lists saved shows and, when available, **New episodes** and
  **Episodes for later**. Unfinished episodes resume on this PC.
- Artist pages show live performances and playlists when available. **Play** continues
  past the top songs and **Shuffle** can draw from the artist's full list.

### Playback and lyrics

- Point at the song in the player bar to see where to click. The highlight
  follows the cover and names, even with **Now playing** open. Long names stop
  well before the buttons in a wide window. Point at them to read all of it.
- Hiding **Lyrics** now hides the line under the song title too. If no lyrics
  turn up, open **More** on the song's page to choose a match or try again.
- **Exit full screen** at the top left brings the song back into the window.
  Click the arrow there to close the page.
- Album pages show how often each song was played on YouTube Music. The numbers of the
  most played songs stand out ([#50](https://github.com/candygoogy/featherplay/issues/50)).
- Click the title on **Now playing** or choose **Copy name and artist** in the
  song menu to copy `Artist - Title` ([#54](https://github.com/candygoogy/featherplay/issues/54)).
  If either is missing, featherplay copies the other on its own.
- In **Word by word**, the words already sung stand out more clearly from the
  rest of the line on both light and dark covers.
- **Pause** and **Play** on the page you started from now control the current song.
  Its row shows whether it's loading, playing, paused or unable to play.
- **Repeat this song** stays on the current song. If it keeps cutting out at the
  start, featherplay gives up after three attempts. The sleep timer pauses at
  **End of list** even when the last songs can't play.
- **Not for me** replaces **Dislike** and still sends a dislike to YouTube Music.
  Undoing it keeps any later like. Album ratings now reach every song even if a
  previous rating was out of date. **Block artist** applies to the first artist credited.
- Changing the volume just after muting no longer makes it jump back. Damaged audio
  or an impossible song length no longer closes the player.
- On Linux, pressing Play could leave the song paused while PulseAudio was starting
  the stream. The player now waits briefly for the first audio buffer.
- If a slowed or sped-up song has only the original timing, read the words without
  highlighting or tap along to set your own. Late results no longer replace your
  lyrics or apply your taps to other lines. Songs with similar titles are less
  likely to get the wrong lyrics.
- For some Japanese and Korean lyrics, **Romanize** can use the pronunciations
  included with the song. Show them under each line or read just the original.
  **Translate** adds a translation in smaller type underneath.
- Turn on **Player bar visualizer** in **Settings > Look** and press `F11` in
  **Now playing**. In full screen it moves below the cover. With **Words alone**,
  it spreads out from the middle in both directions.

### Listen together, Stats and integrations

- Choose who can pause and skip before starting a room. Share it with **Copy invite link**.
  See who's in the room and which songs the host will play next, with covers.
- While guests listen, songs play at normal speed without crossfade. Guests can switch
  between connected outputs and stay in sync. If a sleep timer or disconnected headphones
  pause the music, guests stay in the room. Choose **Play** or **Catch up** to rejoin.
- **Stats** counts listening time at any speed and excludes loading time. The local
  API and Amuse show the right position at different speeds. The API reports `speed`.
- Discord status recovers after a stalled connection or quick skips. If Discord
  rejects a cover, featherplay tries the video thumbnail.

### The window and desktop

- The sidebar and top row frame a centred column. Home, Search, Library, artist,
  album and playlist pages all start at the same height. When nothing is playing,
  **Find music** in the floating bar opens Search.
- The bar and **Now playing** fade together between cover colours. In medium and
  wide windows, **Like** and **Lyrics** now sit equally far from **Play**, just
  outside **Shuffle** and **Repeat**.
- **Frosted glass** in **Settings > Look** lets the page show through the bar,
  Up next, menus and dialogs. **Reduce motion** turns off transitions.
- Themes have a darker frame, clearer controls and more legible song text. Files with
  just `extends` and an optional `name` follow the new colours. Setting any colour
  or `dark` keeps the original palette as the base.
- Search all eleven Settings sections, including **General** and **Keyboard**, with
  `Ctrl+F` or `Ctrl+K`. Wide windows show help and previews for lyrics and Discord.
  In narrow windows, open the section list from the title.
- Messages above the bar offer **Undo**, **Try again** and, for updates, **What's new**.
  The sleep timer, Stats and retry times for imports and updates follow your system's
  12-hour or 24-hour clock.
- Middle-click and move the pointer to scroll a list or move sideways along a shelf.
  Click again or press `Esc` to stop. Long menus open at the current choice.
  Press `Enter` to accept it. If the highlighted command disappears, pressing
  `Enter` no longer runs another command in its place.
- On Windows and Linux, `Alt` shortcuts such as `Alt+Z` no longer type letters in
  text fields ([#52](https://github.com/candygoogy/featherplay/issues/52)).
  Settings flags global hotkeys already in use. The others keep working.
  `Alt+F4` closes the mini player or Quick search.
- The mini player and tray menu have **Shuffle** and **Repeat**. On Windows, drag the
  pinned mini player to set its position across restarts. On Linux, choose a corner
  in **Settings > General > Mini player opens at** on desktops that support it.
- The mini player and Quick search keep their tint all the way to the corners
  on glass and Mica. Lyrics fade at the edge as the mini player grows or shrinks.
- Linux uses Inter for body text. On Wayland, touchpads scroll as far as in other apps.

### Windows

- The installer picks a supported language automatically. You no longer need a
  separate Visual C++ Redistributable.
- If the graphics card is unavailable at startup or drops out, the processor draws
  the window. After 30 seconds featherplay tries once to switch back, up to
  three such attempts per run.
- Moving between screens with different scaling no longer changes the window's height,
  even if you minimise it on the way. Windows 10 uses Segoe UI's own bold.
- Each song's notification replaces the last one in the Windows notification centre.

### Signing in and settings

- On Windows, Google's sign-in page opens beside the player. Library opens when
  you sign in. An unclear reply from YouTube Music no longer signs you out. If
  Google asks for consent, **Open in browser** takes you to review your choices.
- Your name in the sidebar opens the account menu. When signing out you can also
  clear the queue, pins, listening stats, unfinished imports and old logs. Last.fm
  and ListenBrainz stay connected.
- If the system can't delete your saved sign-in, choose **Try again**. featherplay
  warns you if you might be signed in again on restart.
- If another program has your settings or queue open at startup, featherplay waits
  and warns you if it still can't read the file. With unreadable settings it leaves
  scrobbling, Discord, History, SponsorBlock and update checks off and won't use a
  proxy set in the app.

### Privacy and security

- featherplay removes the old 0.11.1 logs on startup and keeps logs for the last
  five runs. They omit song and playlist names, artists, stream links, sound device
  names and proxy addresses. **Copy diagnostics** omits song IDs too.
- Waiting scrobbles stay with the account that heard them. Connecting a different
  account discards them. See [what happens to older scrobbles](docs/privacy.md#what-featherplay-connects-to)
  saved without an account name. Late replies no longer reconnect Last.fm or
  ListenBrainz after you disconnect.
- In **Listen together**, guests' Stats, scrobbles and Discord status use song details
  checked with YouTube Music. Locking a room keeps former guests out. Web pages
  can't join rooms on your behalf.
- Only Discord running under your user account receives your status. Regenerating a local
  API token prevents an older token from taking its place.
- On Linux, featherplay restricts settings, caches and logs to your user. On Windows,
  featherplay loads system libraries from the Windows system folder even if a file
  beside the player has the same name.
- Another device can't take over a speaker's active stream. A SOCKS proxy set through
  the environment takes precedence over direct lookups.
- featherplay limits how much data it accepts from music and lyrics services.
- Updating the built-in JavaScript engine fixes memory problems found by the daily
  dependency check ([RUSTSEC-2026-0709](https://rustsec.org/advisories/RUSTSEC-2026-0709.html),
  [#51](https://github.com/candygoogy/featherplay/issues/51)).

Thanks to [Fermata](https://github.com/hien070807rise-glitch/fermata) for two ideas we used
in this release. We toned down bright cover colours and added a second check when
a sign-in seems to have expired.

## [0.11.1] - 2026-12-18

### Fixed

- **The log starts anew each time featherplay starts**: `featherplay.log` holds this run and
  `featherplay.1.log` the one before. It used to keep adding to one file across days and
  versions until it reached its size limit, so a log shared for a problem began with old runs.
- **Listen together: a guest who presses Play while the host is paused stays in the room.**
  Before, the press played the room's song for that guest alone and quietly stopped following
  the host, so none of the host's next songs reached them (the bar still showed the room's
  controls). Now, in a room only the host controls, the guest is told that only the host can
  play and stays with the room. Where everyone controls, the press plays the room for everyone.
- **Listen together: a guest is told when the host pauses** ("Ana paused the room."), also on
  joining a room the host has paused, where nothing plays until the host does.
- **Listen together: a guest who isn't following gets covers** for the room's songs they play
  on (their own pause or music).
- **Listen together: a song whose title holds many emoji reaches the guests**: the host's state
  is cut to fit the relay's limit, which refused it before.
- **Listen together's log lines tell a room's story** without codes, names or addresses: the
  connection, who came and went (by count), each state the host sends, and what a guest did
  with each state or why it ignored it. A connection that fails no longer writes the room's
  address (with its code and token) to the log.
- **Linux's output list** (Play on's This PC, Settings > Sound > Output device) shows the
  outputs the desktop's sound settings show, by the same names ("Built-in Audio Analog
  Stereo", "HDMI / DisplayPort 2 Output"), instead of every ALSA plugin and each HDMI output
  three times. A chosen output plays alongside other apps and stays chosen across restarts.
  Without a sound server the list shows each sound card's outputs once. An output picked in
  0.11.0 plays on System default until it's picked again.

## [0.11.0] - 2026-12-18

### Added

- **`Ctrl+Q` quits on Linux**, as background apps there do: at once, as the tray's Quit,
  without the close question. Windows keeps Alt+F4.

- **Sync by tapping** in the lyrics menu, for lyrics that drift (a VIP or sped-up version
  timed for the original): click lines in the full view as you hear them start. One click
  moves the lines; two clicks 30 s or more apart also fit their speed (0.8 to 1.25), kept for
  the song, and followed everywhere the lines show. A version's words shown untimed because
  their timing was the original's can be synced too.

- **featherplay's own title bar on Linux**, as on Windows: the window has no frame from the
  desktop, and the row at its top is the title bar. Drag it to move the window, double-click
  to maximise or restore, right-click for the desktop's window menu (Wayland, and GNOME on
  X11); the edges and corners resize it, and round Minimise, Maximise and Close buttons sit at
  the right. Settings > Window > Title bar > System brings the desktop's frame back, live. An
  X11 window manager that frames the window anyway keeps its frame, without a second set of
  buttons.

- **Accessibility** in Settings > Window: whole-window **Zoom** from 80% to 150%
  (`Ctrl+Shift+=`, `Ctrl+Shift+-`, `Ctrl+Shift+0`; the mini player, desktop lyrics and quick
  search follow, and the window keeps its size on screen), a **Reduce motion** switch (System,
  On, Off) over Windows' animation effects, a **High contrast** theme (dark or light as Appearance
  says, every text level 7:1, also in the Theme gallery), and **Mono** and left/right **Balance** on the
  master bus, so on Play on's speakers too. Screen readers announce song changes and toasts.
  Menus and popups work from the keyboard: the song menu, the ⋯ menus, the account menu, the
  sort and Settings' menus, Play on, the room's details and the selection bar move with the
  arrow keys and Tab,
  pick with Enter or Space, and Escape gives the keys back to what opened them, with the focus
  ring on the row that has them.

- **Listening filters**: Block artist in the song menu and the artist page's ⋯ menu, with an
  Undo toast, and Skip explicit songs (off by default) in Settings > Playback > What plays.
  Moving on (a song's end, Next, radio and autoplay, Up next, playlists) passes over the
  songs whose main artist is blocked, or explicit ones with the switch on, as it passes over
  disliked songs; lists show them dimmed, saying why on hover, and a song you pick still
  plays. A radio whose next batch is all filtered stops rather than fetching more. Blocked
  artists lists them to unblock; they're kept in `filters.json`, on this PC only. A guest in
  a Listen together room hears the host's songs anyway, as the host's pick. Songs now carry
  YouTube Music's explicit badge from lists, search, albums and the radio panel.

- **Playlist tools** on every playlist: Find (Ctrl+F; title, artist and album, the match lit,
  "2 of 24") and a sort pill (Custom order, Title, Artist, Date added, which then shows in the
  album's column) under the header; dragging works in your own, in Custom order with Find
  empty. Picking songs (click, Ctrl, Shift) brings a bar in the toast's place: Play next, Add
  to playlist, Remove, and × (someone else's playlist: Play next, Add to queue, Add to
  playlist; icons with tips in a narrow window); a toast waits behind it with its time
  stopped. Remove takes the songs out at once, the rows below gliding up, with an Undo toast
  that works for as long as it shows (hovering holds it). Up next's header gets Save beside Clear: a dialog named from "Playing from", Private,
  Unlisted or Public, then a toast with View. The engine below: remove one or several songs at
  once from an owned playlist (`ACTION_REMOVE_VIDEO`), held in the controller while the Undo
  toast shows, 30 s at most (flushed immediately when the toast goes, on leaving the page,
  switching accounts, or closing the app; a playlist
  opened again meanwhile shows without them, and a refused removal goes back in place even
  after a later one), local find (as Library's filter: styled titles match as shown) and
  view-only sort (Custom order, Title, Artist, Date added when carried by the response), picking
  rows as drag-reorder does for Play next, Add to queue, Add to playlist and Remove, and saving
  the current play queue as a playlist (named from "Playing from" by default, Private /
  Unlisted / Public; off while nothing is queued).
- **Listen together**: rooms where friends hear the same song at the same moment, each from
  their own featherplay. The host's app sends its song, position, play or pause and next few
  songs through a small relay (`relay/`, a Cloudflare Worker, not deployed yet); guests
  follow, pause for themselves, and look for another copy of a song they can't play in their
  country. Nothing connects until a room is started or joined. Start a room (in Play on's
  menu or the song menu) opens a sheet with the link to send, the code to read out, who can
  pause and skip, and your name in the room; Join a room takes the link or the code, and
  every join asks "Join Alex's room?" first. In a room, a pill left of the window buttons
  shows who's listening, on every page, and opens the room's details: the people, Copy
  invite link, who can pause and skip, Remove someone, Lock the room, Skip songs someone
  can't hear, End or Leave; the tray menu has End or Leave the room too, as the room goes on
  with the window in the tray. A guest's Shuffle, Previous, Next and Repeat hide while only the
  host controls (and Up next's Clear while following the host), Now playing says when a
  sat-out song ends and, under Why?, why it's sat out, and a lost connection keeps the music
  playing with a Rejoin, the guest's own controls back meanwhile, and is tried again until
  the room is back or the relay says it's over. A guest playing on alone
  (the room lost or ended) gets the covers of the room's songs, which the room doesn't
  send, from YouTube Music as each comes up. Settings › Playback has a Listen together card
  for the defaults.
- **Join links open featherplay**: the Windows installer registers `featherplay://` for your
  user, and the Linux desktop entry declares it, so a `featherplay://join/<code>` link a friend
  sends starts featherplay, or hands the room to the one already running, which looks the room
  up and asks before joining. Anything that isn't a join link is ignored. Uninstalling removes
  the registration. The portable copies (the exe, Scoop) don't register; paste the link into
  the Join box instead.

- **Play on speakers**: a Play on button in the bar, between like and the volume, opens a menu
  with this PC's output devices, the speakers on your network and Listen together's Start a
  room and Join a room. featherplay
  finds DLNA speakers on the network (TVs, AV receivers, network speakers) and plays on one.
  The speaker gets featherplay's own sound as an uncompressed stream, so the equalizer, Even
  out loudness, Skip silence and SponsorBlock's skips all reach it, a few seconds late. The PC
  goes quiet meanwhile, the speaker keeps its own volume, a pause pauses the speaker too, and
  if it goes away playback pauses and comes back to this PC. A speaker that can't reach
  featherplay (Windows Firewall, most likely) hands back to this PC with that reason. Speakers are searched for only while the menu is open, and a menu taller than the window scrolls.
  While a speaker plays, the button becomes a chip with its name, the volume slider sets the
  speaker's volume, and a toast says once that it's a few seconds behind; a speaker that
  goes away leaves a toast with Resume (or plays on here with Keep playing when the output
  device changes, with Pause on the toast), and one the firewall kept off says so in the menu,
  with a link to the firewall's settings. In a narrow window the bar shows a lit icon and
  the speaker's name under the song. The full bar now needs 1000 px instead of 960 before
  it starts giving up groups. Settings › Sound has two new switches, both on by default:
  Find speakers on the network (off, Play on lists this PC's devices only and never
  searches) and Keep the PC awake while playing on a speaker (Windows; elsewhere the
  desktop's own idle rules still apply). The song menu has Play on… too, and Output
  device's menu in Settings › Sound lists the speakers found.

- **Go to artist and Go to album in the song menu** (by [Sfielks](https://github.com/Sfielks),
  [#41](https://github.com/candygoogy/featherplay/pull/41)): a song's menu, wherever it opens,
  goes to the song's first artist or its album without touching what plays. Each shows only
  when the song has that page, and not on that page itself. In a window too short for every
  row, the menu's rows get a little shorter so it still fits above the player bar.
- **Keep playing when the output device changes** (by [ios7jbpro](https://github.com/ios7jbpro),
  [#42](https://github.com/candygoogy/featherplay/pull/42)): a switch in Settings > Sound, off
  by default. On, music plays on through the system default when the device goes away
  (headphones unplugged, a Bluetooth device disconnecting) or, on Windows, when the system
  default changes, instead of pausing. With no device left to play on, it still pauses. With
  the switch off, a song no longer pauses when only the output's stream fails and the same
  device comes straight back (an ALSA output on ARM did as a song started).
- **Karaoke mode, and a menu of immersive modes** (by [ios7jbpro](https://github.com/ios7jbpro),
  [#39](https://github.com/candygoogy/featherplay/pull/39)): the full-screen button in the lyrics header
  now opens a menu with **Regular full screen** (as before: the cover and every line) and
  **Karaoke** (the synced line being sung, large and centred on the stage without the cover,
  with the next line waiting dimmed below it and gliding up into place; its translation or
  romanization under it, word timing, glow and instrumental breaks kept, short gaps with the
  same quiet cue as the regular view). Its text is sized to the screen (81 px on a 4K screen at
  150 %), the stage fades into and out of it instead of cutting, and a line gives way to the
  next a little sooner. With the player bar visualizer on, karaoke draws it as the stage's
  floor under the line: mirrored from the centre, bass in the middle, taller on big screens, in
  the cover's colour, fading out well before the corners.
  Switching modes stays in full screen, Up/Down/Home/End/Enter work in the menu, Escape closes
  it before leaving immersive mode, and the ⋯ menu's row follows the same mode for the rest of
  the session. Karaoke is offered only for synced lyrics; a song that loses them falls back to
  Regular full screen without leaving full screen.

- **Linux packages**: a `.deb` for Ubuntu and Debian and an `.rpm` for Fedora, for x86_64 and
  aarch64, beside the AppImage and the `.tar.gz` (`sudo apt install ./featherplay_*_amd64.deb`,
  `sudo dnf install ./featherplay-*.x86_64.rpm`). They install featherplay in `/usr/bin` with
  its desktop entry, icons and `featherplay://` links, ask for the libraries it needs and
  recommend the Noto fonts. A package can't replace itself, so its copy downloads the newer
  package of the same kind in the background, checked like the AppImage (signed checksums,
  sha256), then offers **Install update**, which hands it to your desktop's installer (GNOME
  Software, Discover, …); featherplay keeps playing, and the next start is the new version.
  With no installer for packages, a sheet gives the `apt` or `dnf` command to copy. With
  **Install updates automatically** off, **Get it** downloads the package. Signed with the other
  files in `SHA256SUMS.txt`, and installed, started and removed on Ubuntu, Debian and Fedora by
  the Linux rigs. `featherplay --version` prints the version.

- **Show in the app menu** for the Linux AppImage (Settings > Window): adds featherplay and its
  icon to your desktop's apps and makes it open `featherplay://` links, follows the AppImage
  when you move it, and removes everything again when turned off. An entry AppImageLauncher
  or Gear Lever made is detected and left alone, and media controls and notifications name it.

### Changed

- **Animations on a 144 or 240 Hz screen draw at most 120 frames a second**: a menu unfolding,
  a lyric line changing or a page sliding did as many frames as the screen refreshes, four times
  a 60 Hz screen's work at 240 Hz, and at 4K some came out unevenly. They take as long as before
  and a click answers as fast; screens at 120 Hz and below are unchanged.

- **Less memory while the lyrics view is open on the GPU renderer**: at 4K it held about 130 MB
  more for its first 10 seconds (around 415 MB in Task Manager's details), and sometimes kept it
  after you left. That memory now goes a second and a half after Now playing, its lyrics view or
  immersive mode opens or closes (about 290 MB).

- **A window hidden behind other windows draws nothing**: while it's wholly covered (not
  minimised), the visualizer, the playing mark and the seek line stop, as they do when it's
  minimised, and it draws at once when any of it shows again. Less work and battery while you're
  in another app. On Windows, and on Linux where X11 reports it.

- **On Linux, a first start follows your desktop's light or dark style** (Appearance: System)
  instead of opening dark; an existing setting stays as it is.
- **The player bar visualizer no longer runs behind the controls**: with it on, the transport
  moves beside the title and the bars or line get a lane of their own (a thin strip along the
  bar's foot in narrow windows), lit at the top, without the dashed peak caps, and coloured
  from the theme's accent instead of grey with black-and-white art. Bars are chunkier and rest
  as a low floor when paused; Line is smoother, with a quiet midline at rest.
- **A paused track leaves your Discord status after 1 minute instead of 10**, and Clear after a
  pause can now be set to Right away. A timeout you picked yourself stays as it was.
- **Menus open faster and motion is calmer**: menus unfold in 160 ms with their items standing
  still, the song menu shows its own cover and play count right away, buttons spring back with
  less bounce, Now playing closes a little quicker, and liking a song in a list pops its heart.
- **The once-a-minute log line while playing now records UI thread CPU time and frames drawn**
  (with the mini player's share when it was open), to help diagnose performance reports without
  turning on extra logging.

### Fixed

- **On Linux, the window now carries featherplay's app ID** (`dev.candygoogy.featherplay`), so
  docks and app switchers show its icon and match it to its menu entry; before, Wayland got no
  app ID and X11 the binary's name.
- **On Linux, a sign-in is saved even when the keyring lists an item it no longer has**: some
  GNOME Keyrings answer with an item that's gone ("Object does not exist at path ..."), and
  every save failed with it, so the next start asked you to sign in again. featherplay now
  makes the item anew in the login keyring, and reading or removing a gone item counts as
  nothing saved.
- **Fewer unexpected sign-outs**: featherplay saves the session cookies YouTube Music renews
  when it loads the site, and checks the account before asking you to sign in again after a
  refused request, Home, search and album pages and the history included.
- **Explicit songs play as explicit**: when YouTube Music has both editions, the explicit one
  comes first, and music videos (often radio edits) switch to their song version more reliably.
- **Lyrics of a VIP, remix or sped-up version no longer drift out of sync**: when LRCLIB's
  record for the version carries the original recording's timing, featherplay shows one timed
  for the version instead, or the words untimed.
- **About half the frames while a song plays with the player bar visualizer on**: the
  visualizer and the playing mark's little wave stepped on two clocks of their own, out of
  step, so the window drew about 60 frames a second instead of 30, and at 4K once a second
  one frame around both (from the top of the window to its foot). They now step together.
- **Half the work while a line timed by the word is sung**, with the lyrics' effects on: its
  glow was drawn again and blurred at every step of the words' clock, 60 times a second, over
  the whole line (in karaoke at 4K about 2900 by 350 pixels). It now moves in steps of 32 ms,
  which its blur hides; the words' own fill keeps the smooth clock.
- **The mini player's lyrics use about 40 % less CPU when moving to the next line** (with visual
  effects on at 240 Hz, and about 30 % less at 60 Hz): easing blurs now step in fine increments
  that reuse their cached image between steps, blurred lines fade their brightness through the
  cached blur instead of re-blurring every frame, and lines near the stage's top and bottom edges
  fade without extra offscreen layers, keeping the same look and frame rate.
- **A player that keeps failing to download or prepare no longer repeats its full wait on every
  song**: after three transient failures in a row, featherplay backs off installing that player
  for 5 minutes (leaving the visionOS client, which needs no player, and yt-dlp unaffected),
  and resets once it succeeds or the route changes.
- **The player bar's title uses the room beside the controls on a narrow window**: it ran
  only to where the time row starts below, so "Nothing playing" cut off early at 150 % zoom.
- **No extra `yt-dlp -U` within the hour after a failed daily update**: a daily helper update
  that couldn't reach GitHub now starts the same one-hour cooldown as a failure-triggered
  update, so the first failing song doesn't run a second `-U` straight after, nor says it's
  updating the helpers when it won't. The session's one immediate update waits for the hour to
  end instead of being used up.
- **Scrobbles survive a Last.fm outage**: a maintenance page, a server error or a rate limit
  without Last.fm's own error code kept nothing before, and a recovering Last.fm could empty a
  day's offline queue in seconds. Such answers now keep the scrobbles queued, in order, for the
  next try five minutes later.
- **A proxy's or firewall's block page no longer turns Last.fm off for good**: a bare HTTP
  401 to 403 without Last.fm's own error code counted as Last.fm refusing the API key, and
  with featherplay's built-in key nothing cleared it. Only Last.fm's own refusals count now,
  and Connect asks Last.fm again with a key it refused before.
- **A Last.fm session or ListenBrainz token that stops working now shows in Settings**: when
  Last.fm ends featherplay's session, or ListenBrainz refuses the token, its row says so and
  offers Connect or Add token, and the scrobbles wait for it instead of being retried in vain
  until they aged out. ListenBrainz's queue keeps listens of any age (up to 20,000), since
  ListenBrainz takes them.
- **No double scrobbles after changing a Last.fm key or ListenBrainz token mid-send**: queued
  scrobbles on their way stay in the queue file until the service answers, and the new
  connection neither sends them again nor queues them twice.
- **A settings file that can't be read is kept, not overwritten**: when `settings.toml`,
  `lyrics.json` or `filters.json` doesn't parse (a hand edit with a duplicate key, say),
  featherplay starts on the defaults as before, but first renames the file to
  `<name>.broken-<date>-<time>` next to it and says so in the log, so your settings, lyrics
  choices and blocked artists can be put back.
- **A proxy's user name and password in `settings.toml` are no longer lost when the
  credential store refuses them** (Linux without a working keyring): they stay in the file,
  and the proxy keeps using them, instead of being dropped at start and then saved away.
- **A settings change whose save was refused is saved again** with the next change or at quit,
  instead of lost when another program (an antivirus or a sync tool) held the file just then.
- **Blocking an artist just before quitting sticks**: quit now waits (up to 3 s) for the saves
  still queued, so the block, a play just counted or a song's silences aren't lost with it.
- **A long Liked songs or Library list shows what loaded** when one of its later pages fails
  on a network blip, instead of nothing; the log says where the list was cut.
- **Playback no longer freezes on "Playing" when the sound output stops working** (the Windows
  Audio service restarting, or another app taking the device for itself): featherplay opens the
  output again, or the default one, and plays on; if a new output fails as soon as it opens,
  three times in a row, it pauses so Play can try again.
- **A sound output that won't open no longer skips songs**: when the device is held by
  another app or a picked device fails, featherplay pauses on the same song and says so,
  instead of counting it as a song that can't play and moving on through the queue.
- **A network blip no longer marks songs "unavailable" and skips through the queue**: while
  YouTube's bot check sent lookups through your account, a lookup that got no answer (after
  sleep, or Wi-Fi dropping) counted the song as gone. featherplay now asks again for the same
  song after a few seconds, a few times, and then stops on it with "Check your connection"
  instead of moving on.
- **When YouTube rate-limits yt-dlp ("try again later"), songs are no longer marked
  unavailable and skipped** one after another, each skip asking again and making the lockout
  longer: featherplay asks again for the same song after a pause, and stops on it if the limit
  holds, without updating yt-dlp for it.
- **Seeking a music video while featherplay looks up its song version no longer leaves it
  loading forever**: when the song version can't take over (you've already moved in the
  video), the video itself plays.
- **A mono AAC stream plays at its own speed**: one channel was read as two, so such a song
  would have played twice as fast and an octave up.
- **Turning a proxy app (Clash, v2rayN) on or off while featherplay runs is followed** on
  Windows: Windows' manual proxy is read again within 30 s of a change, instead of only at
  start, so songs, covers and lyrics don't keep going to a proxy that has quit.
- **The DNS check behind "Look up YouTube directly" no longer keeps a failed verdict all
  session**: started before Wi-Fi was up, or since moved to another network or off a proxy,
  featherplay checks again when songs are refused, so the toast that offers the setting can
  show, and Copy diagnostics says what the DNS does now.
- **Look up YouTube directly no longer sends lookups around a `socks5://` or `socks4://`
  custom proxy**: through those, the names are looked up on this PC, and the DNS over HTTPS
  requests went straight to Google or Cloudflare. With such a proxy the system looks the names
  up, as without the setting; `socks5h://` and `socks4a://` proxies look them up themselves.
- **A damaged yt-dlp is replaced instead of failing every song until it's fixed by hand**:
  a helper left empty or cut short (a crash or power cut right after an install, or a stopped
  update) is now taken away and downloaded again, and new helpers are written to the disk
  before they're checked and put in place.
- **The sleep timer's "End of song" no longer fades to silence at once** on a song whose
  length isn't known yet: it waits for the length to fade, and pauses at the song's end
  either way.
- **A slow "Start radio" no longer replaces what you played after asking for it**: its
  answer is dropped when another song, list or radio was started meanwhile.
- **A cover saved broken is fetched again**: a cover file cut short or zero-filled by a crash or
  power loss while it was written showed no cover on every start until the covers folder was
  deleted by hand. featherplay now deletes a saved cover that won't decode and downloads it
  again, once a run.
- **Hiding the window no longer waits for the cover cache to trim itself**: when the covers
  folder passed its 200 MB and featherplay deleted the oldest covers, sending the window to the
  tray at that moment held the tray menu and media keys until the deleting ended.
- **On Linux, a start in the tray no longer keeps waking the PC, and the media keys work from
  the start**: on Wayland, featherplay started at sign-in in the tray looked for its window 100
  times a second until it was first opened, and the media keys and the desktop's media widget
  didn't see it until then. It now waits for the first show, and the media controls are there
  at once.
- **Signing in no longer goes around a proxy that needs a password**: with a custom proxy that
  has a user name and password, Sign in with Google and the browser sign-in skipped the proxy
  and went direct, without a word. They now say they can't use that proxy, and point to pasting
  from any browser.
- **Quitting during a browser sign-in closes that browser and deletes its temporary profile**:
  quitting from the tray while the sign-in browser was open left it running, and on Linux a
  Snap browser kept the session in its profile until the next start deleted the folder.
- **On Linux, the browser sign-in's temporary profile is yours alone**: featherplay made its
  folder readable by other users of the PC (0755) before the browser started; it's now 0700, as
  browsers make their own.
- **A library save stays with the account it was made on**: an album, playlist, song or
  Subscribe saved just before switching accounts could show as saved in the new account's
  library for the rest of the session.
- **Listen together doesn't end a room as idle during one long song**: a host playing a mix or
  sleep video over 3 hours long sends nothing until the song changes, and the relay ended the
  room as "nothing played for hours". It now counts the room as active until the song ends.
- **On Linux, turning off "Show in the app menu" can't damage your default apps**: featherplay
  rewrote `mimeapps.list` in place to take its link handler out, so a kill or power cut at that
  moment could lose every default app you'd set. It now writes a new file and swaps it in,
  keeping its permissions and any link to it.
- **On Linux, opening a link no longer waits for the browser to close**: on desktops `xdg-open`
  doesn't know (i3, sway, Hyprland), or with `$BROWSER` set, Last.fm's Connect stayed on
  "Opening..." until you quit the browser you had just approved it in.
- **On Linux, one unreadable cookie no longer fails the browser sign-in**: a site you went on
  to in the sign-in browser could set a cookie featherplay couldn't read, and the whole sign-in
  ended as "couldn't read the sign-in". That cookie is now left out (the log names its site).
- **A position past the song's end from Windows' media controls no longer skips the song**: an
  app or a Stream Deck plugin asking for a negative position made featherplay jump to the end
  and start the next song. Such a request is now ignored.
- **An update that doesn't finish no longer leaves you without featherplay**: on Windows, a
  setup that stopped partway (a file it couldn't replace, a full disk) left nothing running;
  it now starts the copy still installed, which says the update didn't install and offers Try
  again. On Linux, the new AppImage waits for the old copy to quit for up to 5 minutes, not
  30 seconds, so a slow last save doesn't leave neither running.

## [0.10.2] - 2026-12-14

### Added

- **A Videos filter in Search**, right after Songs: YouTube Music's own Videos results, which
  include uploads that aren't catalogue songs (many game soundtracks exist only as those).
  They show in the same song list, and play, like and open their menu as songs do.

### Fixed

- **Songs resolve with YouTube's new players**: YouTube now serves only its `tcl` players,
  whose challenges need yt-dlp's EJS solver 0.9.0 (bundled now, was 0.8.0) and whose
  timestamp has 8 digits. featherplay fetches the player variant the page names, reads both
  timestamp forms, and keeps each variant's prepared copy apart. The first start after the
  update prepares the new player once, in the background (about 6 seconds on a fast PC),
  and songs play meanwhile through the client that needs no player.
- **Songs no longer stop again and again about 15 s in when YouTube stops serving one kind of
  stream partway**: once featherplay stops using that kind, it also drops the ones it got
  ahead of time (for the next songs, and saved from the last session) and gets the next songs
  again, the next one first. A song cut off partway is fetched again while its sound plays on,
  and goes on from where the sound stopped (no longer from the start when the new stream was
  refused too, nor from before a seek). A next song cut off while it was being prepared is
  noticed at once and fetched again before it plays.
- **A song whose stream stops partway goes on in about a second, not 13**: featherplay now
  asks as a TV itself when the visionOS client fails (the TV's streams play to the end; a
  short ad wait before the song, which songs got ahead of time have already sat out), and
  no longer tries the embedded player first, which YouTube stopped giving streams to. A
  stream cut off partway gets the next song a fresh visitor, and the kind that was cut off
  is checked further in before it's trusted again, or left alone for half an hour. A kind
  of stream YouTube no longer gives is left alone for hours, also after a restart. A brief
  network drop, or one way of asking that breaks, never leaves songs with no way to play:
  a stream yt-dlp finds is checked and used rather than thrown away, and the signed-in
  account's streams for age-restricted songs are never set aside.
- **A slow PC no longer loses the built-in resolver to YouTube's bigger players**: preparing
  a player may take up to a minute (was 30 s), as the `tcl` ones take about 60% longer.
- **A song's cover has round corners again**: in 0.10.1 the art inside a cover drew square,
  so its corners showed past the rounded edge on the playing song's row.
- **A first run downloads yt-dlp 2026.12.12** (was 2026.11.23), which knows YouTube's `tcl`
  players.

## [0.10.1] - 2026-12-11

### Changed

- **The lyrics mini player opens with a short animation, and a tidier footer**: its controls
  settle in first and the lyrics rise into place just after, in a quarter of a second (a
  plain fade with Windows' animation effects off), and it fades out as it closes. The times
  now sit at the ends of the progress line, which leaves room for the lines to fade out
  softly at the top and bottom, and the controls line up with the right edge.
- **Less work on History while a song plays**: the playing mark's little wave no longer wakes
  featherplay 30 times a second there unless the song's row is on screen.

### Fixed

- **No jumpy frame when the mini player switches to its lyrics and back** (Windows): for a
  moment the old layout showed at the new place, in a window grown around it or cut off,
  before the new one was drawn. The mini player now stays out of sight until it's drawn at its
  new size, a frame or two, and then appears whole.
- **No white or dark flash when the window comes back after a while minimised** (Windows,
  drawn on the graphics card): the window now stays out of sight until its first frame is
  drawn, a tenth of a second or so, and then appears whole. If that frame takes longer than a
  quarter of a second, the window shows its background colour until it's ready, as before.
- **A song first played as a dub before updating to 0.10.0 plays its original voices**: the
  dubbed stream saved for it is no longer reused after the update; the song is looked up again.
- **Lyrics keep time after a crossfade**: a song that came in by a crossfade showed its lyrics
  and its time half the crossfade late (a second with a two-second crossfade), in the main
  window and the mini player alike, until it was paused or sought.
- **The song a crossfade ends no longer jumps back**: in the crossfade's first half, its time
  and its lyrics went back to where the song was at its last pause, seek or start, often half a
  minute or more, before the next song's showed.
- **The lyrics credit glides with the lines** (by [ios7jbpro](https://github.com/ios7jbpro),
  [#38](https://github.com/candygoogy/featherplay/pull/38)): at a line change, "Lyrics from …" under the
  last line jumped to its new place at once and was drawn over the last line until the lines
  caught up; it now moves with them.
- **Lyrics fade between songs**: the lines of the song that ended fade out as the next
  song's lyrics are looked up, and the new lines (or the note that there are none) fade in
  as they come, over the loading bars fading out, where they used to vanish and appear in
  one frame. In the full lyrics view, the side panel's Lyrics tab and the mini player.
- **Translations and romanizations fade in** under their lines as they arrive, instead of
  appearing in one frame.

## [0.10.0] - 2026-12-11

### Added

- **Synced lyrics in the mini player**: a Lyrics button on the tray's mini player expands it
  from its compact card to a taller view with the song's synced lyrics (the line being sung,
  two lines before and after, a click on a line plays from it), growing upward from where it
  sits by the tray. It opens the way it was left. Unsynced lyrics scroll there, with Open in
  featherplay for the full view; the button hides while Settings > Show lyrics is off.
- **Lyrics translated into your language** (by [Sfielks](https://github.com/Sfielks),
  [#36](https://github.com/candygoogy/featherplay/pull/36)): Translate now puts a line in the
  app's language under each lyric, and follows it when you change Settings > Language.
  Settings > Lyrics > Translation language picks another of the app's languages instead.
  Switching keeps the song playing, and the lines already translated into either language stay
  for the session.
- **A song menu on Up next's songs** (by [Sfielks](https://github.com/Sfielks),
  [#32](https://github.com/candygoogy/featherplay/pull/32)): right-click an upcoming song for
  the same menu as elsewhere. Its Play next moves the song to the front, with the usual
  "Playing next" toast, instead of adding it a second time.
- **Filter, sort and a list view in Library** (by [Sfielks](https://github.com/Sfielks),
  [#33](https://github.com/candygoogy/featherplay/pull/33)): a field under the chips filters
  the tab by title as you type, the sort pill orders it by default, A to Z or Z to A, and
  Playlists, Albums and Artists can show as a list as well as a grid at each card size (the
  choice is kept for the next start). Playing
  from a filtered or sorted list plays the songs in the order shown.

### Changed

- **Calmer instrumental breaks**: during a break in the lyrics, Now playing, the Lyrics tab and
  the mini player show a quiet ♪ with the next line under it instead of freezing on the last
  sung line, and pressing Play or seeking into a break no longer blanks the lines at once.
- **Smoother lyrics**: lines glide to their place, and the blur on lines further from the one
  being sung now eases in from sharp instead of snapping on.
- **The next song's cover shows at once**: Now playing no longer keeps the previous song's
  cover while the new one downloads; a smaller copy already in memory shows until it arrives.
- **Lyrics that are timed by the word win more often**: an answer timed by the line no longer
  stops a slower source that may still bring word timing, and lyrics marked as synced without
  real timings no longer count as synced.
- **Add to queue plays before Autoplay** (by [Sfielks](https://github.com/Sfielks),
  [#32](https://github.com/candygoogy/featherplay/pull/32)): songs added to the queue now go
  before the similar songs Autoplay added, with shuffle on too, and Up next's Autoplay divider
  comes back after a restart. A song moved up with Play next from Up next is yours from then
  on, so what you add later goes after it.
- **The album stays in the lyrics view** (by [Sfielks](https://github.com/Sfielks),
  [#32](https://github.com/candygoogy/featherplay/pull/32)): Now playing keeps the album and
  year under the artists while the lyrics show, and the album link works there.
- **Less work while a song plays**: the playing mark's little wave no longer wakes featherplay
  30 times a second where no mark shows, as on Now playing with Up next closed or on Related
  or Lyrics, and on Home when the song plays from a page that has no Shortcuts tile there.

### Fixed

- **On Linux (Wayland), closing the window to the tray now hides it properly**, so logging out
  of KDE no longer waits for featherplay.
- **A podcast's channel opens**: the channel an episode names (a pasted episode link's, for
  one) no longer fails to load. It opens like an artist's page, with its banner, Subscribe
  (when the channel offers it), its latest episodes, each with its length and picture, under
  "Episodes", and its shows under "Podcasts".
  Podcast pages no longer show a Radio button.
- **Podcast shows open as playlists**: a show from a podcast's channel, its pasted link
  (`browse/MPSP…`) or its playlist link (`playlist?list=PL…`, which failed to load) opens on
  the playlist page with its episodes.
- **Romanized Japanese lyrics** no longer come out as Chinese pinyin on lines written mostly in
  kanji.
- **Lyrics lookups for titles with "ft"** (no dot) find the song without the guest credit, and
  Apple-style word-timed lyrics keep their punctuation and untimed words, without translation
  or romanization lines mixed in.
- **Deleting a playlist keeps your place** (reported by [sireoh](https://github.com/sireoh) in
  [#35](https://github.com/candygoogy/featherplay/issues/35)): deleting one from its page goes
  back to the page you opened it from, such as Library › Playlists, instead of Home, so you can
  go on clearing out playlists, and Back no longer leads to the deleted playlist.
- **Videos with dubbed audio play in their original language** (reported by
  [Chronia-bitch](https://github.com/Chronia-bitch) in
  [#37](https://github.com/candygoogy/featherplay/issues/37)): a podcast or video that YouTube
  dubs automatically into other languages could play one of the dubs, such as Chinese voices on
  an English podcast. featherplay now always plays the original voices, whatever language your
  account or the app is in.

## [0.9.2] - 2026-12-07

### Added

- **Quick Play next button in Up next** (by [Sfielks](https://github.com/Sfielks),
  [#31](https://github.com/candygoogy/featherplay/pull/31)): hovering an upcoming song after the
  next one in Up next shows a Play next button that moves it to the front of the queue without
  interrupting playback. Promoting an autoplay song moves it above the autoplay divider into the
  user queue.

### Changed

- **Redesigned full-bar player visualizer** (following feedback on
  [#27](https://github.com/candygoogy/featherplay/pull/27)): the visualizer now spans the full
  width of the floating player bar behind the controls, clipped to its rounded shape and eased
  out at both ends. **Bars** renders the spectrum left to right from bass to treble (up to 128
  density-fitted bands) with vertical-gradient bodies, hanging peak caps, a subtle bass-reactive
  floor glow, and a gentle high-frequency tilt so treble stays lively. **Line** draws a
  phase-locked, smoothed waveform as a dual-bloom luminous ribbon over a soft mirrored echo,
  damping and fading out cleanly on pause or silence instead of flatlining. Both carry a
  warm-hue-guarded +28 deg analogous colour sweep from the active accent (monochrome silver/slate
  for neutral covers), stay rectangle-only to avoid extra 4K GPU memory, and initialize the FFT
  lazily so Line mode allocates no FFT buffers.
- **Expanded Brazilian Portuguese translation** (by [Sfielks](https://github.com/Sfielks),
  [#29](https://github.com/candygoogy/featherplay/pull/29)): covers 99% of strings (1,299 of
  1,310 entries) with refined terminology and consistent phrasing across the app.

### Fixed

- **Playback desync when switching to an uncached song**: clicking a new song while another is
  playing now pauses the current audio immediately while the new stream resolves, instead of
  letting the previous song keep playing out of sync with the player bar. Pressing Play/Pause
  while a song is loading also cancels playback cleanly instead of starting once resolution
  finishes.
- **Discord status showing the default icon instead of album art**: Discord cover URLs up to
  Discord's 256-character URL limit (including longer `lh3.googleusercontent.com` and
  `i.ytimg.com` thumbnail URLs) are now kept instead of being rejected at 128 characters, with
  query-string stripping and a `hqdefault.jpg` video-ID fallback when needed.

## [0.9.1] - 2026-12-05

### Added

- **Português (Brasil)** ([#21](https://github.com/candygoogy/featherplay/pull/21)):
  featherplay's first translation, by Sfielks. It follows the system's language when that's
  Brazilian or plain Portuguese (Portugal's and other Portuguese systems stay in English),
  or Settings › Window › Language (a menu, with room for the translations to come) picks it.
  The newest strings are still in English until they're translated.
- **An experimental macOS build** ([#23](https://github.com/candygoogy/featherplay/pull/23)),
  by AG2M4N: built from source for now, with no release file yet. Media keys, AirPods and the
  Now Playing widget control it, the menu bar icon drops a mini player, the session is kept
  in your login keychain, and sign-in works through Chrome, Edge, Brave, Vivaldi, Firefox,
  Opera or Yandex Browser, or a pasted request. What's macOS's own, and its known limits, are
  in [docs/macos.md](docs/macos.md).
- **A visualizer in the player bar** (by [babaruh](https://github.com/babaruh),
  [#27](https://github.com/candygoogy/featherplay/pull/27)): Settings › Window › Player bar
  visualizer draws the music on the seek line, between the times, fading out at both ends:
  Bars (the spectrum, mirrored above and below the line, the bass in the middle under the
  play button) or Line (the waveform across it), in the bar's ink tinted by the cover. Off by
  default. It draws nothing while Windows' animation effects are off, and your choice comes
  back with them. It costs nothing while it's off or nothing plays, and stops while the
  window is minimised or in the tray. This is a first version: its look will change in a
  later release.
- **Themes** (by [babaruh](https://github.com/babaruh),
  [#28](https://github.com/candygoogy/featherplay/pull/28)): Settings › Window › Theme sets
  every colour in the window: Catppuccin Mocha and Latte, Dracula, Nord, and Gruvbox Dark and
  Light, each light or dark as it is, with its own accent (Accent's new **From the theme**;
  your own accent comes back with the Default).
  The song's cover still colours the player bar and Now playing, toned toward the theme; the
  mini player, quick search, the title bar and Frosted glass follow it, and Mica is off while
  one is on (Background is greyed out then, keeping your choice for the Default). A click
  anywhere on the Theme row opens its gallery. Every theme keeps text and the accent readable (4.5:1) on every surface. Your own
  themes are a TOML file each in the themes folder (**Open themes folder** at the gallery's
  foot); see [Themes](docs/themes.md). The theme tiles and the accent's colours can now be
  reached and picked from the keyboard (Tab, then Enter).
- **Save to library and Subscribe**: an album's page and someone else's playlist have a
  bookmark beside Shuffle that saves them to your library (it fills once saved; a click again
  removes it), and an artist's page has **Subscribe** after Radio, with the artist's
  subscriber count beside "Artist". Unsubscribing asks nothing: the toast offers **Undo**.
  The song menu (and Now playing's ⋯) has **Save to library** or **Remove from library** for
  songs the service offers it for. Each switches at once; if the music service says no, it
  switches back and a toast says why. Signed out, they ask you to sign in, as the heart does.
- **Library › Songs**: the songs saved to your library, after Liked, in the same list.
  **Library › Artists** now lists the artists you subscribe to, as YouTube Music's own
  library does (it listed the artists of your library's songs), and so do the sidebar's
  Artists list and the artists Home's Shortcuts fill in from your library. Until the list
  is first fetched after the update, they show the artists they showed before. A save,
  removal or subscription made here shows in Library at once.
- **Copy link** in the song menu, the album page's ⋯, the artist and playlist pages' ⋯ and
  every card's menu: a song's link, an album's (its playlist link, what YouTube Music's own
  Share gives, once its page has been open), an artist's or a playlist's, on
  music.youtube.com.

### Changed

- **Less memory on Home and in your Library**: the covers of a shelf or a grid are now loaded
  as you scroll near them, and the ones far off are let go, instead of every card's cover
  being loaded at once and kept. On a long Home at 1280x830 (150 %), about 30 MB less while
  you browse; scrolled quickly, no card shows empty for want of its cover, and going back to
  a page you just left loads fewer covers again than before.
- **Signed in sooner after a start**: featherplay now reads only the start of the music
  service's page when it signs in, instead of waiting for the whole page, so your account
  (Library, likes) is ready about half a second sooner, around 0.4 s after a start instead
  of 0.9 s. A first sign-in and a reconnect are quicker the same way.
- **Less memory while minimised**: hidden or in the tray, featherplay now also lets go of the
  images the window's hidden parts still held, such as Now playing's blurred backdrop and covers
  it had already cleared. Drawing with the processor, minimised and playing, it holds about
  18.5 MB instead of 23 MB.
- **Less memory with long lists**: scrolling through thousands of liked songs, a long
  playlist or a long Up next no longer keeps the cover of every row it passed, only those
  near the screen (5,000 liked songs scrolled to the end at 150 %: 69 MB of covers, now
  25 MB, most of it the covers' usual cache), and minimised for half a minute, the covers
  the graphics card drew as they scrolled by are no longer copied back into memory. A long
  list, the queue and Up next also hold their songs once instead of several times: with
  5,000 liked songs playing, about 14 MB less, 19 MB if Liked songs is open as a playlist too.

- **Less memory while songs are looked up and played**: when several songs are looked up at
  once (a list's rows got ready ahead of a click, the queue's next songs), featherplay now
  loads YouTube's player code once for all of them instead of once each, which held up to
  85 MB more for a moment; the song you clicked is still answered first. Skip silence no
  longer keeps the room a long quiet passage took until the song ends (about 2 MB a song),
  a song at normal speed holds no time-stretcher, and lyrics keep what Translate and
  Romanize found only for songs that have some.

- **Menus without animation effects**: with Windows' animation effects off, every menu in the
  window (song, playlist, album, account, lyrics, Settings' choice menus, Explore's countries)
  and the search suggestions now show and go at once, with no fade, so the page never shows
  through them.

- **Smoother sidebar and account menu**: pointing at the sidebar's rows, and the account menu
  opening over it, redrew the whole sidebar and the player bar in every frame; now only what
  changes is drawn. At 4K with Frosted glass, a frame of the account menu opening takes about
  a quarter of the work it did, and a row's hover about a sixth.

- **Fonts let go of while hidden**: half a minute after the window was minimised or sent to
  the tray, featherplay lets go of the fonts it opened for titles in other scripts (Japanese,
  Chinese, Korean, emoji...) that nothing in the window shows any more: about 1.5 MB after a
  handful of them. Fonts of what's on screen stay, so the window comes back as quickly.

### Fixed

- **Search suggestions showed the page through them as they opened**: for a moment the
  page under the list, its titles and covers, showed through the suggestions as they faded
  in. The list now unfolds under the search field as menus do, solid (or frosted) from its
  first frame. With Windows' animation effects off it shows at once.
- **A black window on its way back**: drawing with the GPU, a window brought back from the
  taskbar or the tray after more than half a minute hidden was cleared to black until its first
  frame (some 40-130 ms). It now shows the theme's background colour meanwhile, as at a start.
- **The song menu on an album page** could keep the play count line and the Add to
  playlist list from the last song menu opened elsewhere.
- **Now playing showed the previous song's cover**: a song started while another page
  showed, for example from Search, could open Now playing with the cover of the song played
  before it, while the player bar and Up next showed the right one. The same happened when a
  new song's large cover failed to download. Now playing now always shows the playing song's
  cover: if the large one can't be loaded, it shows the player bar's smaller copy, or no art.
- **Graphics memory on the lyrics view with Frosted glass off**: opening the full lyrics
  view no longer keeps 64 MB of graphics memory for as long as it's open: within half a minute of opening it, the memory goes back
  as it does with Frosted glass on (at 1920x1245, 167 → 103 MB of graphics memory and
  297 → 233 MB private). Nothing looks different.
- **Lyrics timed by the word from another version of the song**: with Lyrics timed by the
  word on, Unison's lyrics took the place of LRCLIB's even when they weren't the song's: an
  entry with made-up lines, or timed for another cut, so the lyrics vanished for the intro and
  ran 10 seconds late. Lyrics timed by the word now show only when their lines match LRCLIB's
  (or the song's own) at about the same times; if they came first and don't, the matching
  lyrics take their place as soon as they arrive.
- **Lyrics caught up visibly after the window came back**: with the lyrics showing, a
  window brought back from the taskbar or the tray first showed the line from when it was
  hidden, then scrolled to the one playing. The first frame back now shows the line playing,
  in the full view, the side tab and the narrow layout alike.
- **Lyrics vanished during a song's intro**: with synced lyrics showing, a song whose
  singing starts 10 seconds or more in hid its lines until the first one came, so starting it
  again with Previous, seeking near its start or opening the lyrics there left an empty view
  that came back only under the pointer. The lines now show through the intro, none lit yet;
  only a break after singing fades them out.

## [0.9.0] - 2026-12-03

### Added

- **Frosted glass**: on Windows, drawing with the graphics card, the player bar, menus,
  search suggestions, dialogs, toasts and Up next blur what's behind them, tinted lightly
  with the song's colours or your chosen accent. On Now playing the veil is lighter, so the
  cover's colours come through. On a Solid background, the floating mini player and quick
  search windows use Windows' transient Acrylic backdrop so they keep the same frosted look
  over other windows (on Mica or Mica Alt, they follow that instead). It's on by default;
  Settings › Window › Frosted glass turns it off, and it stays off in a contrast theme or
  when the processor draws.
- **Lyrics glow and depth** ([#13](https://github.com/candygoogy/featherplay/issues/13)):
  the line being sung glows softly, and the lines around it blur a little more the further
  they are from it, easing as the lyrics move. Hovering or scrolling the lyrics clears the
  blur. It works with synced lyrics, on Windows when the graphics card draws, and is on by
  default; Settings › Lyrics or the lyrics' ⋯ menu turns it off, and it stays off in a
  contrast theme. In an instrumental break of 10 seconds or more, synced lyrics fade out
  until the singing comes back or you move the pointer.
- **Mica for the mini player** ([#13](https://github.com/candygoogy/featherplay/issues/13)):
  the mini player, quick search and the sign-in window follow Settings › Window › Background,
  and change with it at once. Pinned on top and not focused, the mini player keeps an opaque
  backing in the material's tone instead of Windows' flat grey.
- **Card size** ([#26](https://github.com/candygoogy/featherplay/issues/26)): the card grids
  in Library (Playlists, Albums and Artists), Search and an artist's discography fit as many
  columns as the window has room for, instead of five. Compact, Standard or Large sets how
  big the cards are: in a 1920-pixel window, 10, 8 or 6 to a row. The choice is on Library's
  grid tabs and in Settings › Window › Card size, and is kept.
- **Proxy** ([#25](https://github.com/candygoogy/featherplay/issues/25)): Settings ›
  Playback › Proxy sends featherplay's traffic, and yt-dlp's, through an HTTP, HTTPS, SOCKS4
  or SOCKS5 proxy, with a user name and password if it needs them. Left empty, featherplay
  connects as before, through the system's proxy if there is one. The sign-in window uses the
  proxy when it needs no password. Proxy credentials are kept in your system's credential
  store, masked in Settings, and never written to the settings file or the log.
- **Your own Discord app**: Settings › Discord › Custom app ID shows your status under your
  own Discord application's name. Builds made without featherplay's Discord ID can show a
  status this way too.

### Changed

- **Settings look calmer**: choices sit in a sliding segmented control, and switches and
  dropdowns match it. The section list on the left has icons, shows how many matches a search
  found in each section, and glides to a section when you click it.
- **Up next opens in one movement**: the page, the search bar, the sidebar and Home's card
  slide together with the panel, and titles keep their lines while they move.
- **Listening stats**: the switch is now called **Listening stats** (Settings › Scrobbling ›
  Stats). Turned off, it also hides Stats from the sidebar and the play counts on artist and
  album pages and in the song menu.
- **Mica and Mica Alt** show a little more of the wallpaper, with clearer edges between the
  page, the bar and the sidebar.
- **Lighter and smoother**: drawing with the graphics card, featherplay hands frames straight
  to Windows without keeping a copy of the window, skips frames where nothing changed, and
  keeps the frosted bar's blur until what's behind it moves. It holds less in its graphics
  caches and gives back what it doesn't use. A hidden window, or a page you leave, lets go of
  covers out of view, Now playing's background and the stats it had read. Scrolling, menus
  and pages take less work a frame, the lyrics' glow and depth cost about what the plain
  lyrics did, covers scale and songs decode with less work, and the audio runs on fewer
  threads.
- **Starts sooner**: the first frame already shows Home, about 60 ms sooner than before, and
  the graphics card's warm-up runs only on a version's first start.

### Fixed

- **"Sign in to confirm you're not a bot"**
  ([#24](https://github.com/candygoogy/featherplay/issues/24)): when YouTube asks this on a
  VPN, a proxy or some home connections, featherplay, if you're signed in, finds the song
  through your account instead, and keeps doing so for 30 minutes or until you change the
  proxy or DNS setting. Signed out, or if YouTube blocks the network anyway, playback stops on
  that song with a notice saying what to do, instead of skipping through the queue or updating
  yt-dlp for nothing.
- **Search suggestions open smoothly** from the first letter, and the search field no longer
  shifts when its clear button appears.
- **Last.fm**: should Last.fm refuse featherplay's key while showing what's playing, it now
  stops sending at once, as it already did for scrobbles, and keeps your scrobbles waiting.

## [0.8.1] - 2026-11-28

### Added

- **Stats**: a new page under History shows what you've played on this PC, by Week, Month,
  Year or All time, and lets you step back through earlier ones. It shows the time you
  listened, your plays, the artists and songs new to you, and your daily average. A bar
  stands for each day, and the page lists your top songs, artists and albums and your
  listening by hour and by weekday. Year adds a short summary. A song counts as a play after
  30 seconds. Artist and album pages and the song menu show how often you've played them,
  and when you first did. The record stays on this PC and nothing is sent. Settings ›
  Scrobbling › Stats turns it off (**Keep listening stats**, on by default) or clears it. It
  can also bring in your past listens from ListenBrainz, each marked as brought in, and take
  them out again.
- **Fold the sidebar at any width** ([#19](https://github.com/candygoogy/featherplay/issues/19)):
  the new button before Back and Forward, or `Ctrl+B`, folds the sidebar to its icons and
  back. The page glides with it, and the choice is kept for the next start. Folded, each icon
  shows a tip with its name. In a narrow window, where the sidebar is already folded, the
  button opens the full sidebar over the page.
- **Mica backgrounds on Windows 11** ([#13](https://github.com/candygoogy/featherplay/issues/13)):
  Settings › Window › Background offers Solid (as before, the default), Mica and Mica Alt,
  which tint the window with your wallpaper, Mica Alt more strongly. As in Windows' own apps,
  the sidebar, the top row and Up next sit on the material, the page sits on a layer of its
  own, and the player bar floats as a layer under it. With Windows' transparency effects off,
  or a contrast theme, the window stays Solid, and Settings says why. The choice needs
  Windows 11 22H2 or later and isn't shown elsewhere.

### Changed

- **Smoother throughout**: drawing with the graphics card, a frame now draws only what
  changed, and each cover is kept once on the graphics card. The shaders it compiles are kept
  on disk, so later starts and the first opening of a page skip that step. The window sends
  frames to the display one at a time, without a frame of delay. Home, Explore and the artist
  page make the cards past the window's edge in the frames after the first, so they open
  sooner. Settings skips its sections far out of view while it scrolls, and the seek line
  moves a pixel at a time, at most 30 times a second.
- **Less memory**: featherplay lets go of graphics memory it no longer uses. That includes the
  kept frame when the window is idle, the leftovers of a run of resizes, and textures unused
  for 15 seconds. A hidden window lets go of all of it at once. It also runs fewer background
  threads.
- **Keys move things as their click does**: `Ctrl+B`'s sidebar, the drawer, `Alt+←`'s page
  and `Esc` animate as their buttons do. `Esc` closes a little quicker than it opens. A key
  held down, or pressed again before the move ends, still lands at once, and with animations
  off nothing moves.
- **Now playing opens and closes in one movement**: with Up next open, its panel eases from the
  side into Now playing's card and back, keeping its rows. The page fades over the next one
  as it rises.
- **Settings' fold-outs, chips and switches**: opening a fold-out no longer moves the rows
  beside it, a chip's label eases with its fill, and a switch's knob eases its colour and size
  as it slides.
- **Last.fm**: scrobbling works as in 0.8.0, with featherplay's own key. Should Last.fm ever
  refuse that key, featherplay stops sending to it and keeps your scrobbles waiting. The
  Last.fm row then says so, and a dialog tells you once. The API settings dialog notes that a
  new Last.fm key needs Last.fm Pro, while existing keys keep working.

### Fixed

- **The seek bar on Windows' media card works**: dragging it in the taskbar's media flyout,
  or the quick settings' (`Win+A`), now moves through the song.
- **A window back from the tray shows its covers at once**, instead of blank tiles that faded
  in one by one.
- **"Timed by line" waits for lyrics timed by the word**: it showed as soon as lyrics timed by
  the line arrived, while Lyrictified or Unison could still answer. When better-timed lyrics
  replace them, the lines keep their translation and romanization.
- **Hover fades**: a song row's heart and menu button, and a card's title underline, fade in
  and out with the row's or card's hover, instead of appearing at once.
- **A playlist drag scrolls evenly at the list's edge**, and the lists' scroll bars follow
  reduced motion.
- **Sound no longer stalls while the disk is busy**: the decoder tops up its buffer earlier,
  and bringing in past listens no longer holds up the music.

## [0.8.0] - 2026-11-27

### Added

- **Reorder your playlists' songs**, as [DanielKNDZ](https://github.com/DanielKNDZ) asked in
  [#15](https://github.com/candygoogy/featherplay/issues/15): on your own playlists, click a
  song to select it, `Ctrl`+click or `Shift`+click to select more, `Ctrl+A` for all, and drag
  them where they go, as in Up next, or move them with `Alt+↑` and `Alt+↓` (`Alt+Home` and
  `Alt+End` to the top or the end). Several songs move together, in their order; the list
  scrolls when you drag near its top or bottom. The new order shows at once, and goes back with
  a note if the change didn't save. `Esc` or a click on empty space clears the selection.

### Changed

- **Smoother drawing with the graphics card**: on Windows, featherplay now draws its window with
  the graphics card, so scrolling long lists and the animations stay even on large and fast
  displays. The processor, which drew it until now, stays as a lighter option in Settings ›
  Window › Performance, and takes over by itself when the graphics card can't be used (over
  Remote Desktop, say). Minimised or in the tray for more than 30 seconds, featherplay lets go
  of the graphics card's memory. Under the choice, Settings says what is drawing the window
  right now, by name. Now playing and its lyrics draw in a third of the time they took with
  the graphics card, and the window is up sooner after a start.
- **Home's Now playing card leaves the time to the player bar**: the song's time and the
  progress line along the card's bottom edge are gone, since the bar right under it shows
  both. Resume, Pause and the round buttons stay where they were, and Home no longer redraws
  the card every second while a song plays.
- **Home's "N more" shortcut tile shows what's behind it**: a small pile of the hidden
  shortcuts' covers and their first names, with a chevron that points up while the list is
  open. The list opens in the tile's column, at its width, with larger rows and the pin on
  pinned shortcuts; it's at most six and a half rows high and, opened upward, stays under the
  search bar.
- **Lighter and quicker throughout**: featherplay starts without waiting for the sound device
  to open or for the tray icon, mixes its sound with a fraction of the processor time it took,
  reads each page from the service once instead of up to five times, and no longer copies a
  long Up next at each song change or rebuilds the pages' rows while a song plays. Changing a
  setting no longer writes the settings file on the thread that plays the music. While a song
  plays, featherplay saves only where it is in Up next, in a small file of its own, instead
  of rewriting the whole queue every 10 seconds (2 MB each time with 5,000 songs).

### Fixed

- **Songs start quickly again after YouTube's player change of 27 November**: the new player
  broke the app's own way of answering YouTube's challenges, so every song fell back to the
  slower way. A first run now also downloads yt-dlp 2026.11.23, which knows the new player,
  so that slower way works from the start too.
- **Age-restricted songs play when you're signed in** (reported by
  [awookaze](https://github.com/awookaze) in
  [#18](https://github.com/candygoogy/featherplay/issues/18)): YouTube plays a song marked
  for adults only to a signed-in, age-verified account, and featherplay looked up every song
  without your account, so such a song waited 5 to 15 seconds and was skipped without a word.
  Now only that song is looked up again as your account, and it plays. Signed out, or with an
  account YouTube hasn't verified the age of, it's skipped at once. The first time in a
  session a dialog explains why, with Sign in or Verify on YouTube; after that a short note
  says it.
- **Home's covers are sharp after a start on a scaled display**: when Home came from the
  cache before the window knew its scale, its cards were decoded at 100 % and drawn blurry at
  125 % or 150 % until they were loaded again.
- **The player bar's cover is sharp**: it was decoded smaller than the bar draws it and scaled
  up. After a start on a scaled display it, the mini player's and Home's Now playing card's
  were also decoded at 100 % until the next song, and they now follow the window to a display
  of another scale.
- **A mix lists each song once**: going round at its end, a mix could list a song it had
  already listed a second time.
- **Loud songs no longer distort**: the Opus streams most songs play from were clipped at the
  decoder, so a song mastered loud, whose peaks go a little over full scale, crackled in its
  loudest moments whatever the volume. They now reach the volume and Match song volumes
  intact and are turned down with the rest, and the decoder keeps more of the detail too.
- **Smoother scrolling with the mouse wheel**: a fast spin no longer surges and stalls at each
  notch, the fine steps of high-resolution wheels and touchpads glide instead of landing
  unevenly on the frames, and on Windows the frames keep time with the display's refreshes.
  Home also scrolls past the Now playing card at less cost. A pointer that drifts a pixel or
  two while the wheel turns no longer makes the list jump ahead, up and down or sideways, nor
  lights up the rows passing under it.
- **Tab in Settings** scrolls the control it moves to into view, so its focus ring never sits
  off-screen.
- **Lyrics timed by the word no longer give up on a slow Lyrictified** (a follow-up to
  [ios7jbpro](https://github.com/ios7jbpro)'s
  [#17](https://github.com/candygoogy/featherplay/pull/17)): its server can take
  7 to 10 seconds to find a song it has to look up first, and featherplay stopped waiting
  after 5, so the song got lyrics timed by the line until you refreshed them. Now the first
  lyrics found show at once, Lyrictified gets 15 seconds, and its lyrics timed by the word
  take their place on the line being sung when they arrive. Lyrics timed by the word are
  never swapped for lyrics timed by the line, and those you picked in Choose other lyrics stay.

## [0.7.0] - 2026-11-26

### Added

- **New playlists**, as asked in [#15](https://github.com/candygoogy/featherplay/issues/15):
  New playlist in the sidebar's first row and on the Library's Playlists tab opens the new
  playlist, and New playlist… under a song's Add to playlist puts the song straight in, with
  the "Saved to" note saying where. Name it and press Create, which stays dimmed until there's a
  name. New playlists are private. A new one goes to the top of the sidebar, Add to playlist and
  the Library at once, and stays there until your library lists it; an empty playlist says it
  has no songs yet instead of showing Play and Shuffle.
- **Rename and Delete on a playlist's own page**: for your own playlists, the page's ⋯ opens the
  sidebar's playlist menu, so Rename and Delete are there too. A playlist deleted from its page
  leaves the page.
- **A fuller artist page** ([#15](https://github.com/candygoogy/featherplay/issues/15)): after
  the top songs and albums come Singles & EPs (formerly Singles, and often empty), Videos (as
  song rows with their views, played as songs), Featured on and Fans might also like. Top songs,
  Albums, Singles & EPs and Videos have **Show all** at the end of their title where the artist
  has more. For albums and singles it opens the artist's discography: every release as a grid
  of cards ("Album · 2013"), with chips for Albums and Singles & EPs, a Sort by menu with the
  orders YouTube Music offers, and a link back to the artist; Back returns to the artist too. For
  songs and videos it opens the whole list, titled "All songs" or "Videos", under the artist's
  name and photo.
- **Immersive mode** (by [ios7jbpro](https://github.com/ios7jbpro),
  [#16](https://github.com/candygoogy/featherplay/pull/16)): the full lyrics view goes full
  screen with just the song and its lyrics; the controls fade away and the pointer hides, and
  both come back for a few seconds when you move the mouse. Its button sits in the full lyrics
  view's header beside Translate, Romanize and the ⋯ (whose menu has it too), and the same
  button, ringed, brings you back. `Esc`, leaving the lyrics or Now playing, or going to the
  tray end it. A song without lyrics shows its cover full screen.
- **Lyrics timed by the word** (by [ios7jbpro](https://github.com/ios7jbpro),
  [#17](https://github.com/candygoogy/featherplay/pull/17)), off by default, in Settings >
  Lyrics and the lyrics' ⋯: each word, or syllable, lights up as it's sung, where Lyrictified
  (an independent lyrics service, asked by the song's title alone) or Unison (Better Lyrics'
  community lyrics, asked by the song's video ID) has the song timed that way. Lines in Japanese
  and Chinese wrap between characters. Both are asked at the same time as LRCLIB, so the lyrics
  wait no longer than the slowest of the three. A title with a guest ("feat. …") or in two
  languages ("原題 - English title") is found too, and a music video Unison has nothing for is
  asked once more by its song's title, artist, album and length. The credit under the lines
  links to the song's page on Unison and to who timed it, or to Lyrictified. When a song's
  lyrics are timed only by the line, a quiet "Timed by line" in the header says so, and pointing
  at it says why. With the switch off, neither service is contacted;
  [Privacy](docs/privacy.md) says what each one gets.
- **Gapless albums**: songs of one album that run into each other (live albums, DJ mixes,
  concept albums) play on with no gap when they come in the album's order. With shuffle,
  Repeat One or Skip silence on, songs end and start as before.

### Changed

- **Home's Now playing card shows more of the song**: the artist's round photo and every
  artist, the first a link to their page, then the album (a link) and the year, beside the
  artists or, in a wider window, on a line of their own. From 760 px wide, the next two songs
  in the queue show at the card's top right and the line under the song says where it plays
  from. Resume and Pause share one place, then Like, Add to playlist, Start radio and Go to
  artist and the time where they fit, with the progress along the card's bottom edge. A click
  anywhere else on the card opens Now playing. The artist's photo is asked for once per artist
  a session, only while Home shows; until it comes the card shows the artist's initial.
- **Synced lyrics ripple** (by [ios7jbpro](https://github.com/ios7jbpro),
  [#17](https://github.com/candygoogy/featherplay/pull/17)): the line being sung is a little
  larger than the rest, and the lines move up one just after another as it changes.
- **A crossfade's colours turn when you hear the song change**: the song being left keeps its
  colours, cover, title and lyrics while it's the louder, then everything turns to the new
  song's at the crossfade's middle, over 1.2 s and softly at both ends, instead of jumping as
  the crossfade starts. On Now playing the cover's colour field under the page turns too, where
  it used to change in one frame. A short fade ("Fade on skip") turns inside its length. Next,
  Previous and a click on a song without "Fade on skip" still change at once.
- **The artist page scrolls more smoothly**: its covers are made at the size they're shown and
  only as their shelf comes near, and its banner is drawn once for its size, so most frames there
  take about a quarter of the time they took in 0.6.2.
- featherplay is now drawn with Slint 1.19.1. The mouse wheel keeps 0.6.2's glide, and with
  Windows' animation effects off, menus and pages keep their short fades.

### Fixed

- Songs no longer start and end with the encoder's silence, a few tens of milliseconds that
  added up to about 50 ms between two songs.

## [0.6.2] - 2026-11-22

### Changed

- **"Single"**: when a song's album has the song's own name and its page says it's a single,
  Now playing and Home's card show "Single" (a link to it) before the year, instead of
  leaving the album out.
- **The Up next panel's foot fades into the window's background** above the player bar, as the
  page does, so on a colourful cover the bar's colour no longer meets the panel's grey in the
  corner.
- The website's picture of the app follows the bar and the panel, and drops the "Paused" label
  from the card's art as the app did in 0.6.1.

### Fixed

- **The player bar's song area is easier to hit with a short title**: it reaches at least the
  sidebar's edge above it, and ends 24 px after a long title instead of 12.
- On Linux under Wayland, Shift and the wheel move a shelf even when Shift was already held as
  the window took the focus.
- A radio's "<song> radio" label in Up next can be translated.

## [0.6.1] - 2026-11-22

### Added

- **Shelves scroll sideways** with a horizontal wheel (such as an MX Master's thumb wheel), a
  tilt wheel, a touchpad's sideways swipe, or Shift and the wheel; the plain wheel still
  scrolls the page. The card that ends up under the pointer takes its hover at once.

### Changed

- **Home's first row: the Now playing card beside your Shortcuts**, both as tall as the card,
  instead of a card across the whole page with the Shortcuts in a row of their own. The
  shelves start 144 px higher. The cover fills the card's left end. The card no longer
  repeats the queue while the Up next panel is open; with it closed, one line says what's
  next (a click opens Up next). The title shows whole where it fits, or on two lines a size
  smaller. The pill names where the song plays from (a playlist or album) and opens it; a
  radio has none. On grey and black-and-white covers the card is never darker than the tiles
  beside it, and in the light theme it's a light grey, not a dark box.
- **Shortcuts fit the card's height**: large, medium or small tiles, depending on how many
  there are and the room; what doesn't fit is behind an "N more" tile with a menu, in place of
  the sideways paging and its arrows. The Shortcut you're playing from keeps its cover, with
  a small playing mark on its corner.
- **The cover's colour is a mark, not a fill**: it's calmer (it follows how colourful the art
  is, so a pale photo gives a soft colour) and appears only on the progress line, the playing
  marks and focus rings. The play button is white (black in the light theme). Everything that
  is on or selected is neutral: the player bar's toggles (Up next, Shuffle, Repeat, Lyrics,
  speed, sleep timer) show "on" with a soft round fill, and switches, checkboxes, chips,
  selected tabs, Settings' index, text selection and the equalizer no longer take the
  cover's colour. Liked songs keeps its red. A playing mark on a cover is always white.
- **A shelf's < > arrows stay** while the pointer is anywhere on the shelf, are easier to
  hit, page from wherever the shelf was scrolled to, and each click adds a page, even while
  the shelf is still moving.
- **A single's album isn't repeated**: when the album has the song's own name, Home's card and
  Now playing show the year without it.
- **Lighter Shortcut covers**: they're decoded at the size their tiles show, not always the
  largest (about 1.4 MB less on a large 4K Home).
- The website's picture of the app shows the new Home and the neutral controls.

### Fixed

- **The player bar's song area ends after the title and artist**, not at the transport: the
  empty bar beside a short title no longer opens Now playing or lights up under the pointer.
- The `url` library is updated to 2.5.9 for RUSTSEC-2026-0592 (a stack overflow on nested
  `blob:` URLs).

## [0.6.0] - 2026-11-22

### Added

- **featherplay's own title bar** on Windows: one 48 px row at the window's top instead of
  Windows' caption and the 64 px search bar under it, so every page starts 48 px higher. The
  sidebar runs to the top with the icon, the name, and new Back and Forward buttons in its
  first row; the search field moves up into the row on the page's left edge; the window
  buttons are featherplay's, at Windows' sizes. Dragging, double-click to maximise, the
  window menu (right-click or Alt+Space), Snap layouts on the maximise button and snapping by
  dragging work as with Windows' bar. On Now playing the page's own header row (Back,
  "Playing from", Translate, Romanize, ⋯ and the Lyrics pill) is the title bar, so the lyrics
  start higher. Settings > Window > Title bar picks Integrated (this row) or System (Windows'
  own bar). On Linux the desktop's title bar stays, with the same row under it.
- **What you play counts on your account**: signed in, a song you play for more than a few
  seconds goes in your music account's History, as it does on the web and the phone, so
  History everywhere, Listen again and your recommendations learn from what you play in
  featherplay. featherplay tells YouTube Music the way its web player does, once a song has
  played 5 s. Settings > Account > Add what I play to my history turns it off; off or signed
  out, nothing is sent. Last.fm and ListenBrainz scrobbling don't change.
- **Signing in on Linux with Firefox, and with Snap and Flatpak browsers**: the browser row
  offers Firefox (and Firefox ESR) beside the Chromium-based browsers, and a browser that's a
  Snap or a Flatpak, such as Ubuntu's Chromium and Firefox, now works instead of saying it
  can't be used. Once the browser has closed, featherplay reads the session from its
  temporary profile on disk, so it no longer starts the browser a second time on Linux. For a
  Snap or a Flatpak the profile goes in the folder its sandbox may use. Windows is unchanged.
- **More browsers for the browser sign-in**: the other channels of Chrome, Edge and Brave
  (Beta, Dev, Canary, Nightly) and Yandex Browser, on Windows and Linux, and Opera, Opera GX
  and Brave Origin on Linux. With a channel beside the stable one, the row offers the
  stable one unless the channel is your default browser or the one you used last.

### Changed

- **Signing in without a browser featherplay can open**: with none installed, the browser
  option reads "Use your browser" and "None found that featherplay can open", dimmed, and
  **Why?** lists the browsers it can open; on Linux the paste option is then lit and open. If
  your default browser is one featherplay can't open, the option says so until you pick or
  use one.
- **Paste from any browser**, formerly "Paste a cookie header" for advanced users, shows
  three steps with the browser's developer tools (F12): open music.youtube.com, reload with
  the Network tab open and filtered to browse, copy the browse request as cURL. Its button
  says Sign in. It takes what you can copy: besides a bare `Cookie` header, a whole request
  (Copy as cURL, bash or cmd, or Copy as PowerShell, from Chrome, Edge, Brave or Firefox) or a
  `cookies.txt` file's contents. A long request scrolls in the field, with the wheel and with
  the text cursor. Only the YouTube cookies that haven't expired are kept; a request for
  another site says so.
- **Settings as cards by topic**: each group's rows now sit on short cards, with a quiet
  heading over each card (Playback: What plays, Between songs, Speed and volume, Connection; and
  so on for every group). The rows and their wording are unchanged. Rows that only matter
  while another setting is on sit inside it, and you can fold them away with the chevron:
  Sleep timer's Fade out, Start in the tray, the API server's port and token, the Last.fm and
  ListenBrainz switches, and the hotkeys' keys. Those rows sit a step in under their setting,
  closer together and with no lines among them, their names a size smaller, so a setting and
  what it holds read as one block, with one line after it. The output device, "When I close the window"
  and Discord's Time and Status text are dropdowns: the choice picked shows on the row, and a
  click or Enter opens a short menu of the others (Up, Down and Enter pick from the keyboard;
  each output device's adapter under its name, without Windows' number before it and left
  out where it only repeats the name). Searching settings opens whatever holds a match, and
  a setting found by one of its choices' names says which. The section index has an entry
  for Window's Home group.
- **Menus and fold-outs unfold**: every in-window menu (the song, playlist, album, artist,
  sidebar, account and lyrics menus, Settings' dropdowns and Explore's country list) unfolds
  from what opened it, its rows sliding out with its edge, and folds back as it closes;
  Settings' fold-outs (Sleep timer's Fade out, Start in the tray, Last.fm, ListenBrainz…)
  open and shut the same way, the rows under them moving along. The chevrons turn with them,
  and a dropdown's choices are a little taller. With Windows' animation effects off the
  menus fade and the fold-outs open at once.
- **Menus stand off what they open over**: the song, lyrics, account, sidebar, Shortcuts and
  album menus and Explore's country list are white in the light theme and a step lighter
  in the dark one.
- **Now playing's Up next is a card**: Up next and Related sit on a rounded card that floats
  over the page as the player bar does, with the bar's inset, corners and edge, and the
  page's colours run round it. It slides away
  and back as one piece with the bar's Up next button. On Now playing the card takes the
  page's own colour, a step darker (lighter in the light theme) as the bar is, with the bar's
  edge, and rests on a soft shadow; its tabs and rows sit closer to its edge, and the
  selected tab is a shade of the card rather than the accent.
- **Now playing's colours**: the whole page sits on the song's cover, blurred so wide that no
  shape is left, each part keeping its own colour where it was in the cover, darker and
  calmer (near white in the light theme), never stretched. It's the same with the lyrics on
  or off, so turning lyrics on no longer jumps to a bright panel of one colour, and it
  changes with the song: the new cover, its glow, the page's colours, the Up next card and
  the bar all change in the same moment, with nothing catching up after. It's
  made once per song and kept small, so nothing is blurred while the song plays. The lines and the page's text take their colours from it, so each keeps
  its contrast on its lightest (or, in the light theme, darkest) spot.
  Home's card for the song playing sits on the same field, a little darker in the dark theme,
  its cover's shadow lighter, and so does the player bar on every page while a song plays:
  the part of the field that's under it on Now playing, a step darker (lighter in the light
  theme), with a firmer edge, so it stands off the page, pairs with the Up next card and
  looks the same everywhere.
- **Home's Shortcuts, redesigned**: always the first row under the band, as a compact grid of
  small tiles, two rows of as many columns as fit, paged by the heading's arrows. Liked songs
  comes first (its button shuffles), then what you pinned, then what you played from lately,
  then your library: playlists, albums, singles, artists and your mixes, 24 at most. Opening a
  page no longer counts; a song played 30 s (or to its end) from an album, a playlist or an
  artist does. The row doesn't change while Home shows; new plays join on the next visit.
  Right-click a tile to play, shuffle, queue it, pin it, move a pin, or remove a suggestion
  (until you play it again, with Undo). Every other tile of a playlist, album or artist (on
  Home, in the Library, Search, Explore and an artist's page, and a chart's artists) has the
  same menu to pin it from; a song tile on Home opens the song menu, as song rows do.
  Settings > Window has a Home group to turn the row or its suggestions off, and to forget
  what it learned. Your mixes stay a shelf of their own.
- One pin for the sidebar and Shortcuts: "Pin to top" is now "Pin", and the album, playlist
  and artist pages' ⋯ menus have it too.
- Up next says "Playing from" the artist when you play an artist's top songs.
- **Ready for translations**: featherplay picks its language from the system's at start-up
  (Windows' display languages in their order; on Linux `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`
  or `LANG`), by the full tag or the language alone, and stays in English when none is
  bundled or English comes first. Settings > Window's Language row shows only once a
  language besides English is bundled, with "System (…)" naming the language it picks.
  Adding a language is adding its `.po` file (CONTRIBUTING.md), and
  `FEATHERPLAY_LANGUAGE=<lang>` shows one for a run, for testing a translation.

### Fixed

- A playlist cover made from a letterboxed video thumbnail no longer shows black bars.
- After a language change, the tray menu's fixed entries (Previous, Next, Quit…) switch at
  once on Windows rather than after a restart.
- History's newest song has its cover at once; it showed the empty tile until another song
  pushed it down. Liked songs' new songs likewise.
- Searching Settings no longer shows Discord's profile preview beside a Discord row it finds;
  the preview shows on the Discord section itself.

## [0.5.0] - 2026-11-18

### Added

- **Lyrics translation and romanization**: two round buttons beside the lyrics menu's ⋯ in
  Now playing's full lyrics view, also in Settings > Lyrics. Translate adds an English line
  under every lyric; Romanize, offered for lyrics in another script, adds the line in Latin
  letters. Both are plain text in the lyrics' colours, so they light up with the line being
  sung, and grow with the Large text size. Both are off by default. While one is on, the
  lines on screen go to Google Translate (an English song's first eight only, and it isn't
  translated); the answers are kept only for the session.

### Fixed

- A radio, and a list set to go on with autoplay, now fetch more songs when five are left in Up
  next rather than two, so songs to come show up a few tracks ahead instead of only at the end.
- A song picked during a short network drop (a failed DNS lookup, say) starts sooner once the
  network is back. featherplay's own request for its stream is now tried again a few times,
  a second or two apart, beside yt-dlp, and the first stream that's ready plays. Before, a
  single failed request left the song to yt-dlp, whose answer can wait out 5 s of ads: one
  song took almost 13 s to start.
- One refused stream from the quick ad-free source no longer turns that source off for 30
  minutes. Its next stream is checked before it plays, and only a second refusal soon after
  turns it off, for 5 minutes at first. While it was off, many songs waited out 5 s of ads
  before they started.
- Up next no longer shows its songs below an empty space after a new radio starts while the
  list was scrolled down: the radio's songs start at the top of the list.

## [0.4.2] - 2026-11-17

### Added

- On Linux, software centres and app catalogs that read featherplay's AppStream metadata show
  four screenshots: Home, Now playing with lyrics, a playlist in the light theme, and search.

### Changed

- On Windows too, the browser sign-in (**Use Microsoft Edge**, **Use Google Chrome**, **Use
  Brave**, **Use Vivaldi**) runs the browser as you'd start it yourself, with no pipe, and
  featherplay reads the session once you've closed it, as on Linux since 0.4.1. With the pipe
  open, Chromium tells every page that the browser is automated, and Google's sign-in can
  refuse such a browser with a security error. After you close the browser, featherplay starts
  it again on the same temporary profile, headless and on a blank page, asks it for the
  cookies over the pipe and closes it. A window left open is asked to close after 15 minutes
  (10 before), and its profile is read all the same. The sign-in page says to close the
  browser once you're signed in.
- Opening and closing the lyrics on Now playing takes less work per frame (up to a third
  less on a 4K screen). After a new cover had faded in over the last one, the old cover
  stayed underneath and was drawn again, hidden, in every frame the cover moved; it now
  goes when the fade ends. The covers in the bar, the mini player, the menus and Home's
  hero gain the same.

### Fixed

- A song picked in Up next after scrolling down the list no longer leaves the next song half
  hidden under the playing one, or below an empty space: the songs after it start at the top.
- A SponsorBlock reply holding a segment with an impossible time (far past any song's
  length) no longer stops the song's segments from being read: that segment is left out, as
  is one too short to skip.
- A line of synced lyrics whose time stamp is absurdly large is left out, where it could
  have appeared at a wrong time; the rest of the lyrics show as before.
- With **Look up YouTube directly** on, an address that a DNS answer lists twice is kept for
  the shorter of its two lifetimes, so it's looked up again on time.

## [0.4.1] - 2026-11-15

### Added

- **A narrow window.** The window now narrows to 480 px, thin enough to sit beside other work
  or in a third of a large screen. Below 560 px the sidebar steps aside for a menu button
  beside search, which opens it over the dimmed page; Escape, a click outside it or picking a
  page closes it, and it works from the keyboard (arrows or Tab, Enter, Escape). Where Up next
  no longer fits beside the page (under 952 px), the bar's Up next button opens it as a sheet
  above the bar, with the same tabs, on Now playing too. From 960 px up the player bar is as
  before. Below that it gives things up in turn, the song's title shortening first: the speed
  pill, the volume's slider (a button opens it in a popup), then the mini player, sleep timer
  and Lyrics buttons; below about 660 px the volume becomes a row in the Up next sheet, so the
  title keeps its room. Narrower still, Shuffle and Repeat move into the sheet (the Up next
  button wears a small dot while either is on), then Not for me and the times go, and the seek
  line runs the bar's full width under one row: the cover, the title, the transport, Like and
  Up next. Nothing overlaps even in a window a tiling window manager makes narrower than
  480 px; in 0.4.0, a window some Linux window managers made narrower than the 960 px
  minimum ran the song's title into the transport.
- **The pages work in a narrow window**, down to 480 px wide. Now playing below 800 px with
  lyrics on shows the song as a small header (the cover, title, artists, album and its
  buttons) with the lyrics under it, filling the window's height; without lyrics the cover
  keeps the same margin, so turning lyrics on shrinks it in place. Home's band takes a
  narrower form, with the row of buttons under the cover; its rails keep two covers in view,
  and Quick picks show one column. Album and playlist headers put the cover above the title.
  Settings rows put their controls under the label when they'd crowd it, and the Accent
  colours go on a line of their own. Song rows give the room to the title, the heart showing
  on hover in place of the length. Filter chips narrow to fit, and About's update banner and
  buttons stack. In a narrow window pages and the search field use less padding (24 px, then
  20); a wide window with Up next open keeps its layout.
- **The mouse wheel over the player bar sets the volume**, at any width and anywhere on the
  bar, one Volume step a notch, without scrolling the page. Where the bar has no slider, a
  small card above it shows the level, as a short line and the value, while it changes (Up
  and Down too).
- **The window opens where you left it.** featherplay remembers the main window's size,
  position and whether it was maximised, and opens that way the next time, also when it
  starts in the tray and is shown later. A maximised window shows maximised at once, at
  sign-in too, without first appearing at its normal size. The size keeps its look across a
  change of display scale and is cut to fit the screen; a window that would open off every
  screen (a monitor unplugged, a new layout) opens centred on the main one. On Wayland, which
  places windows itself, the size and the maximised state are kept. The first start opens at
  1280 × 800 as before.
- On Linux, each AppImage carries update information, and each release has a
  `featherplay-<arch>.AppImage.zsync` beside it (listed in `SHA256SUMS.txt`), so AppImageUpdate
  and the tools built on it can update the AppImage, downloading only the parts that changed.
  featherplay's own signed update is unchanged.

### Changed

- **A new Home.** It opens on a band in the colour of the song's cover, deep with white text
  in the dark theme and a light tint of the cover's colour with dark text in the light one:
  the cover, "Pick up where you left off" (or "Now playing") with where it's playing from,
  the title, the artist, album and year, and one row: Resume and where you paused (Open the
  source while it plays; Play on a fresh start), then Like, Add to playlist, Start radio and
  Go to artist. On its right are the next three songs and **Show all**, which opens Up next;
  they stay while the Up next panel is open, where there's room. With six or more songs next
  and a wide enough window they fill two columns; otherwise the song's side takes the room,
  and where the band has no room for them, an **Up next** link at its top right opens the
  queue instead. A queue shorter than three (a radio still loading, the end of an album) is
  filled with **More like this**, the song's related songs. They're asked for as soon as Home
  shows the short queue where they'd show (the band's column, or the Up next panel or sheet),
  once a song, and the Related tab then reuses them. With nothing next and nothing related,
  the song takes the band's width. Under the band, every shelf is one row of large covers
  that pages sideways with the arrows shown on hover, the next cover cut off at the window's
  edge; Quick picks keep their song grid, two rows. Your mixes open with **Shuffle Liked
  songs**, which plays Liked songs shuffled (the sidebar still opens the page). It replaces
  the "Pick up where you left off" card, the shortcut tiles and the cover wash behind the
  search bar.
- In the light theme the lyrics panel (Now playing's full view, the Lyrics tab and the
  stacked view of a narrow window) takes the band's light tint of the cover's colour, with
  dark text: the line playing darkest and drawn a touch heavier, the lines to come lighter,
  the lines sung lighter still, all easy to read. The dark theme, the desktop lyrics and the
  mini player are unchanged.
- **Less work while playing.** Two changes to the audio path take about 3 % and about 8 %
  off featherplay's CPU while playing: the samples between the decoder and the output are
  copied in runs instead of placed one at a time, and the Opus decoder (nearly every song is
  Opus) is built for speed rather than size, for 71 KB of the exe. With the window minimised
  or in the tray, the player bar's clock no longer wakes the window's thread every second.
  Home's band follows the player only while Home is on screen, and the playing mark's 30 fps
  clock rests on pages that can't show a mark while Up next is closed. Saving the session
  every 10 s of playback no longer holds up the controller, and a new player state no longer
  copies the whole queue: a pause or a seek copies no track. Up next loads covers only for
  the rows on screen and a few either side, and edits its rows in place when the queue
  moves instead of building the list again. Covers decode without a full-size copy (5.8 MB
  for a 1,200 px cover), and the window reads the settings once at startup, not three times.
- Skia's GPU backend, which the Windows build never used, is no longer linked into the
  Windows exe: 1.29 MB less. With that, the x64 exe is about 0.9 MB smaller than 0.4.0's
  (built the same way), this release's features and the faster Opus decoder included.

### Fixed

- The sleep timer's **Turn off** (in its popup and in the tray menu), or turning the timer's
  setting off, now clears the time left from the player bar's button; the timer was off, but
  the button still showed it running.
- A song from a Home card whose subtitle starts with its kind, as Listen again's do, no
  longer names "Song" as its first artist ("Song, Cece Natalie") on the card and in the
  player bar, so it's no longer scrobbled with "Song" as the artist either.

## [0.4.0] - 2026-11-14

### Added

- **Start when you sign in to Windows** (on Linux, **Start when you log in**), first in
  Settings > Window and off by default. It adds a `featherplay` value under the current
  user's `Run` key on Windows, or an XDG autostart entry on Linux, for the exe or AppImage
  you turned it on in, and every start moves the entry along if that file moved. When
  Windows' Startup apps or the desktop's own settings turn the entry off, Settings shows it
  off, and featherplay doesn't turn it back on by itself. Under it, shown while it's on,
  **Start in the tray** (off by default) starts with no window, only the tray icon; where the
  desktop has no tray, the window starts minimised instead. A start at sign-in never takes
  the focus and plays nothing until you press Play, and in the tray it loads Home only once
  the window opens. Uninstalling removes the entry.
- A lyrics menu, the ⋯ beside the Lyrics pill on Now playing's full lyrics view:
  - **Text size**, Small, Medium or Large, for Now playing and the Lyrics tab. Also in
    Settings > Lyrics, and `Ctrl+=` and `Ctrl+-` while lyrics show.
  - **Timing**, for synced lyrics: the lines half a second sooner or later, for this song,
    on top of any offset the lyrics carry. The credit line under them says so, and Reset
    puts them back.
  - **Choose other lyrics…**, with LRCLIB on: LRCLIB's matches for the song, the one in use
    marked, and a field to search with other words. A pick shows at once and stays with the
    song; "Back to the automatic match" forgets the pick. "None of these" shows no lyrics
    for the song: the lyrics view stays and says so, with **Choose other lyrics…** and
    **Use the automatic match** as the ways back. The Lyrics tab's empty state offers the
    same search ("Search LRCLIB yourself").
  - The timing and the picks are kept on this PC, in `lyrics.json` in the settings folder,
    for up to 1,000 songs. **Reset lyrics settings**, at the end of Settings > Lyrics and
    shown only when something differs from the defaults, asks first, then puts the text
    size, the desktop lyrics' size, place and lock, and every song's timing and pick back as
    they were. Whether lyrics and desktop lyrics are on stays as it is.
- **Desktop lyrics**: the line being sung and the next, in a borderless strip above other
  apps, in the lyrics' panel colour. Off by default; on from Settings > Lyrics, the lyrics
  menu, the tray menu or `Ctrl+Shift+L`. Unlocked at first, it moves by a drag and keeps its
  place for each screen; locked, clicks, the wheel and the pointer go through it to the app
  beneath, and the tray menu or the lyrics menu unlocks it. Its hover controls make it
  smaller or larger, lock it, open featherplay or turn it off. It fades in as it appears, and
  each new line rises into place over 230 ms as the one before moves up and fades out (at
  once, with the system's animation effects off). While it shows, lyrics count as on screen,
  so they're looked up even with the window in the tray; with it off there's no window and no
  timer. On Windows and in an X11 session; under Wayland, which leaves where
  windows sit and what stays on top to the desktop, Settings says it isn't available and why.
- **Quick search from anywhere** (Settings > Window, off by default): a global shortcut,
  `Ctrl+Alt+K` unless you set another, opens a small search box over whatever app is in
  front, on its screen. Typing brings the top bar's suggestions, top results first with the
  match marked, then searches. `Enter` plays, `Shift+Enter` plays next (the box stays open,
  and several picks play in the order you picked them), and `Ctrl+Enter` opens the page in
  featherplay. Each result reads title, artist and kind, and the footer names what `Enter`
  does for the highlighted row (Play, Play album, Play artist, Search) and shows the song
  playing. With no results, a row searches featherplay for the text. Empty, it lists your
  last five picks, kept on this PC; opening it asks nothing of the network. `Esc`, `Enter` or the shortcut again close it and give the focus back to
  the app you were in. With featherplay in front, the shortcut does what `Ctrl+K` does.
  Settings has a field to press a new shortcut in, with Reset; one another app holds, one
  the system keeps, a key without Ctrl, Alt, Shift or Win, or one of your own global hotkeys
  is refused with a line saying why, and not saved. Under Wayland the row says it isn't
  available and gives `featherplay --quick-search`, a command to bind to a shortcut in the
  desktop's keyboard settings, which opens the box in the running featherplay.
- A **sleep timer** (Settings > Playback, off by default). On, it adds a Sleep timer button
  to the player bar and a submenu to the tray menu: pause in 15, 30 or 45 minutes or an
  hour, at the end of this song, or at the end of this album or playlist; then +15 min (up to
  12 hours) and Turn off. Over the last seconds (**Fade out**: none, 10, 20 or 30 s, 20 by
  default) the music fades to silence, then playback pauses, and the volume is back with the
  next Play. While it runs, the bar's button shows the time left, as room allows. Pausing by
  hand doesn't stop it, and it isn't kept when featherplay quits. While it's off, nothing of
  it runs.
- The new settings and files are read leniently too: a value of the wrong type, out of range
  or from a newer version takes that setting's default, and the others are kept.

### Changed

- On Settings, the top bar's field searches the settings: it reads "Search settings", `Ctrl+K`
  and `Ctrl+F` both go to it, what you type filters the page as before, no suggestions drop
  down and `Enter` does nothing. After the results, and when nothing matches, a link searches
  music for the same words. Leaving Settings brings back what the field held for music.
  Settings' own field in its header is gone.

- On Linux, the browser sign-in runs the browser as you'd start it yourself, with no pipe
  and no switch about automation, and featherplay reads the session once you've closed it.
  Chromium tells every page that a browser with the pipe is automated, and 0.3.0 hid that
  with two switches; both are gone. After you close the browser, featherplay starts it again
  on the same temporary profile, headless and on a blank page, asks it for the cookies over
  the pipe and closes it, so no web page is open while the pipe is. A window left open is
  asked to quit after 15 minutes, and its profile is read all the same. The sign-in page
  says to close the browser once you're signed in. Windows is unchanged.
- Two changes take about 0.5 MB off the Windows exe and 0.8 MB off the Linux binary, which
  this release's features grow all the same: on Linux x86_64 the linker folds identical
  functions into one, as it already did for the Windows exe, and symphonia's FFT tables are
  built the first time they're used instead of being stored in the program. The Linux
  binary's size limit is now 34 MB. From 0.3.0 to 0.4.0 the x64 exe went from 28.75 MB to
  30.21 MB, and the x86_64 `.tar.gz` from 14.17 MB to 14.65 MB; the x86_64 AppImage, which now
  carries the keyboard and X11 libraries below, from 13.91 MB to 14.55 MB.

### Fixed

- The x86_64 AppImage starts on a system without the desktop's keyboard and X11 libraries,
  as the AppImage catalog's test system is, instead of exiting at once ("Library
  libxkbcommon-x11.so could not be loaded"). It now carries libxkbcommon, libxkbcommon-x11,
  libxcb-xkb, libXcursor, libXi, libXrender, libXfixes and libXext, found through its own
  binary's library path only, so the browser, yt-dlp and Deno it starts don't see them. The
  `.tar.gz` is unchanged. Their licences are in `THIRD_PARTY.md`.
- Global hotkeys changed in Settings work at once, without a restart.
- The mini player opens by the tray icon at display scales above 100 % too; it was placed
  again by its size at 100 % and ended up off the icon's spot. Opened from the hidden icons'
  flyout, it now sits where Windows' own flyouts do, in the corner at the notification
  area's end of the taskbar, on the taskbar's screen and clear of a taskbar that hides
  itself, instead of over the flyout.
- A setting of the wrong type in `settings.toml` (`volume = "loud"`, say) no longer makes the
  whole file load as the defaults. Every setting, and each key of a table such as
  `[discord_options]`, is read on its own: only the bad values take their defaults, and the
  log names the keys it dropped.
- Two saves of one file at once no longer lose a change: each write has a temp file of its
  own, and the lyrics' choices and the sidebar's recent list are saved one after another, in
  the order they were made.
- Memory no longer stays higher for the whole session after a song title in Japanese (or
  another script featherplay finds a fallback font for) draws in bold. The font cache copied
  each fallback font it drew with into private memory, Yu Gothic Bold's 14 MB collection
  among them, and Segoe UI Variable's 1.8 MB at every start; it now reads them where the
  system maps them. This is why some measuring runs sat about 15 MB higher than the others.

## [0.3.0] - 2026-11-13

### Added

- An experimental Linux build, for x86_64 and aarch64: `featherplay-<arch>.AppImage`, which
  updates itself, and `featherplay-<arch>.tar.gz`, which only says when a new version is
  out. It needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 or later) and a
  Wayland or X11 session. No libraries are bundled, and its TLS is built in, so it needs no
  OpenSSL. What works:
  - Media controls over MPRIS: play, pause, next, previous and seeking from the desktop, with
    the song, its cover, its position and the playback speed. Track notifications go to the
    desktop's notification server; with none, Settings hides them.
  - A tray icon (StatusNotifierItem) with the same menu and mini player as on Windows.
    Without a tray (GNOME without the AppIndicator extension, WSL), closing the window
    quits, and a mini player button in the player bar, or `Ctrl+M`, opens the mini player.
    On Wayland it opens where the desktop puts it, as a framed window.
  - The session and tokens are kept in the Secret Service (GNOME Keyring, KWallet). With no
    keyring running, a sign-in lasts until featherplay closes, and it says so. Nothing goes to
    a plain file.
  - Browser sign-in with Chrome, Chromium, Edge, Brave or Vivaldi. A Snap or Flatpak
    browser is found but not started, and the page says why. Linux has no sign-in window.
  - The AppImage downloads a new release, checks it against the signed `SHA256SUMS.txt` as
    the Windows setup is checked, and replaces itself on "Restart to update".
  - Global hotkeys in an X11 session. Wayland lets no app hear keys pressed in another, so
    there Settings hides them.
  - yt-dlp and Deno for Linux, pinned by SHA256 as on Windows (yt-dlp from GitHub only for
    now). One featherplay runs per home folder, and a second launch brings the first forward
    where the desktop allows it.
  - Settings in `~/.config/featherplay`, the cache in `~/.cache/featherplay` and the log in
    `~/.local/state/featherplay/logs`. The body text is Inter, set to Segoe UI Variable's
    line spacing, so the pages are laid out as on Windows. A proxy comes from `HTTPS_PROXY`
    or `ALL_PROXY` only.
- A search on Settings, in its header: from two letters it hides the rows that don't match
  and the sections left empty, and the index counts what's left. A row matches by its name,
  its line, an option's name or a few hidden keywords ("theme" finds Appearance, "scrobble"
  finds Last.fm), and the words found are marked. `Ctrl+F` on Settings goes to the field;
  Escape clears it, and a second Escape leaves it.
- The top bar's search suggestions end with up to three settings that match, from the third
  letter. A pick opens Settings at that row and lights it for a moment. **Show settings in
  search suggestions** (Settings > Window, on by default) turns them off.
- **Look up YouTube directly** (Settings > Playback, off by default), for networks whose DNS
  service or filter sends YouTube to servers abroad, where YouTube then refuses the songs
  not licensed there. featherplay asks Google's DNS over HTTPS, or Cloudflare's when
  Google's doesn't answer, where YouTube's servers are, instead of the system's DNS. Other
  hosts are looked up as before, and through a proxy nothing changes. When neither service
  answers within a second, the system's answer is used. Turning it on tries the refused
  songs again.
- A few seconds after it starts, featherplay checks whether the DNS sends YouTube's servers
  somewhere that isn't Google. When it does and songs are refused, the toast says so ("Songs
  can't play: DNS reroutes YouTube.") with a **Look up directly** button that turns the
  setting above on. Behind a proxy the check is skipped.
- Copy diagnostics has a "DNS:" line with that check's answer, "YouTube's region:" (the
  country YouTube last gave a stream for), the Look up YouTube directly setting, and, for
  the last five songs started, which step found the stream: featherplay's own request,
  yt-dlp, or one saved from the last session. On Linux the system line is "System:" with
  the distribution's name.

### Changed

- "Not for me" is a toggle. On a song it shows as disliked, the filled thumbs-down (in the
  bar, on Now playing or in the mini player) takes the dislike off, and the song plays on.
  The first press still dislikes and skips, with Undo in the toast. The tray's item still
  sets the song aside.
- Switching between Dark and Light (or the system's mode under System) crossfades the whole
  window over 200 ms: the pages, the title bar, the player bar's cover tint, Home's wash and
  an open mini player, all together. The player bar and the mini player used to change a
  moment after the rest. Without animation effects it switches at once.
- Songs YouTube refuses ("This video is not available", e.g. songs not licensed where
  YouTube places you) no longer stop the queue. featherplay
  remembers them for 6 hours: Next and the end of a song pass over them, they aren't looked
  up ahead, and one toast per queue says "Some songs here can't play right now. featherplay
  skips them." Their rows (Up next, Home, playlists, albums, Liked songs, search, history,
  an artist's top songs) show dimmed, with "YouTube won't play this song in featherplay
  right now" on hover, which screen readers hear too. A song you start yourself is still
  tried. Such a song now fails in about a second, instead of after ~4 s of yt-dlp getting
  the same answer.

### Fixed

- Home loads past "Albums for you" again. At a start, the feed shown from the cache never
  loaded its next page, and a feed stopped after 6 pages. Home now pages on with the fresh
  feed's answer, leaves out a shelf it already shows, and goes up to 10 pages.
- Songs no longer start slowly for 5 minutes after three of them were looked up at once
  (a song started with the ones ahead of it): each could fail on the same stale answer and
  count once, which turned featherplay's own lookup off. They now share one fresh answer.
- The player bar's transport and seek line no longer run into the right-hand buttons at the
  narrowest window sizes, with the speed pill showing or with Linux's mini player button:
  they move left to stay clear of them.
- The mini player's colours follow a song change's crossfade in step with the player bar,
  and it takes the neutral accent for grey covers, as the bar does.
- The browser sign-in asks a browser that's slow to start for the cookies again every 5 s
  until it first answers, in case it lost the first question.

## [0.2.2] - 2026-11-10

### Added

- The browser sign-in works with Google Chrome, Brave and Vivaldi as well as Microsoft Edge.
  The option names the browser it opens ("Use Google Chrome"): the one used last, else your
  default browser when it's one of the four, else the first one installed. With more than
  one installed, "Change" picks another. A browser whose policy turns the connection off
  says so, and one that works is offered first. With only Edge, the page is as before.
- featherplay follows a proxy script (PAC) and "Automatically detect settings" from
  Windows' settings (Network > Proxy), which work and school networks often use. The order
  is Windows' own: auto-detect, then the script, then the proxy set by hand. `HTTPS_PROXY`
  still comes before all three. The proxy is looked up in the background and used once
  it's found, so featherplay starts and plays as fast as before on a network without one.
  yt-dlp goes through the same proxy, and the log and **Copy diagnostics** say where the
  proxy came from: the environment, Windows' manual setting, the script (its server's name
  only) or auto-detect.

### Changed

- A long playlist or mix shows its first songs after one request, in about a second,
  instead of after all its pages: the New Release Mix's ~500 songs took over 10 s. The
  other songs join the list as they arrive, without moving what's on screen, and the song
  count and length in the header grow with them. Play, Shuffle or a song clicked meanwhile
  starts with the songs already there, and the rest join the queue as they arrive: in
  order after Play, mixed in after Shuffle. A playlist card's play button on Home starts
  the same way, and Up next names the playlist.
- Songs in a list start faster when you click them, also the ones YouTube holds back for
  about 5-6 s before they can play. While a song plays, featherplay looks up the songs on
  screen ahead of the click: the first rows of a playlist, an album, Liked songs or search
  results once the list opens or a scroll stops, Home's song shelves, an artist's top songs,
  Related and Up next. It takes the top first, a few at a time and at most 24 a minute, with
  one request each. It stops when you move to another page or scroll the rows away, and
  does nothing while playback is paused or the window is minimised or in the tray.
- Albums, playlists and artists open sooner. When the pointer rests on a card or a sidebar
  entry for a moment, featherplay starts loading its page, so a click shows it from that
  answer, or from the request already under way, instead of waiting for a new one: a page
  that took 0.2-0.5 s to fill shows at once when the pointer rested on its card for about
  a second. Moving across a shelf loads nothing, at most two pages load at once, an answer
  is kept for a minute, and a playlist reads only its first page before the click. Nothing
  loads while the window is minimised or in the tray.
- Back and Forward show an album, artist or playlist you left in the last five minutes at
  once, as you left it, without loading it again: a long playlist no longer reads all its
  pages a second time. Likes made since show on it. A click on a card still loads the page
  fresh, and a playlist you add songs to, rename or delete is loaded again.
- A song you point at for a moment starts sooner when you click it:
  - featherplay fetches the start of its stream when it already has the stream from
    earlier (the last session, or a lookup ahead), as it did for one it had just looked
    up. Such a click waited 50-150 ms for that start.
  - While playback is paused, the sound output starts (silently) if Windows may have let
    the audio device go idle, which it does after about 10 s with nothing playing. Waking
    it took 80-90 ms after the click. It stops again a second later if nothing plays.
- Settings > Discord: the profile preview now sits beside the options from the window's
  default size up, and stays in view while you scroll through them, so hovering Time or
  Status text lights what it changes on the card. In a window too short for the whole
  card, its lower part (the activity) is what stays on screen. A window too narrow for the
  preview beside the options leaves it out, rather than pushing them a screen down.
- After a restart, the streams featherplay found in the last session are used from the
  start, without looking any up again first. The song you resume is ready to play right
  away, even one with ads before it, which used to wait 5-6 s for its lookup. Up to 200
  streams are kept, until shortly before they expire. They're now saved during the session
  as well as at quit, so they survive a crash too, and they're removed when you sign out.
  They hold no cookies or account data.
- A song whose stream YouTube refused is looked up again by featherplay itself before it
  goes to yt-dlp: about 0.5 s without ads, instead of yt-dlp's 3 s or more plus any ads.
  The song goes to yt-dlp if that stream is refused too.
- Songs that sometimes waited 5-7 seconds to start now start in well under a second.
  About half of them used to get a stream that YouTube held back for 5-6 seconds.
  featherplay now first asks for a song's stream the way YouTube's visionOS app does, and
  YouTube hands that one over at once. When that way gives nothing, featherplay asks as
  before.
- A song that wasn't ready ahead starts about 0.1 s sooner: while featherplay looks up its
  stream, it already opens the connection to the server the stream most likely comes from.
- Songs start sooner, and a new install's first song no longer waits for a download.
  featherplay now answers YouTube's player challenges with a JavaScript engine built into
  the app (QuickJS-NG) instead of starting Deno for every song. Deno is still downloaded, in
  the background, for yt-dlp, which only the songs featherplay can't find by itself need;
  "Getting ready" shows only when a song really waits for it, and a background download
  that fails is tried again later without a toast.
- When YouTube moves to a new player, songs keep playing with the previous one while the
  new one is prepared in the background, so no song waits the few seconds that takes.
- Copy diagnostics names the built-in JavaScript engine and its version.
- featherplay.exe is about 2.4 MB smaller. The logo, the Made with Slint badge in About and
  the scroll bars' arrows are drawn as shapes, so the app no longer carries an SVG
  renderer, and the code that sends requests and runs background work is shared rather
  than repeated for each use.
- The window uses a little less CPU while a song plays: each step of the playing mark no
  longer draws the hidden hover buttons, tooltips and menus.

### Fixed

- The mixes on Home ("Discover Mix", "My Supermix", "Archive Mix" and the like) open and
  play. They loaded for up to a minute, then said "This didn't load": a mix always offers
  one more page of songs, and the last one is empty or brings back songs it has already
  listed. featherplay now stops there, lists each song once, and opens a mix in a few
  seconds.
- A sign-in that Windows can't save is no longer silent. When Windows' Credential Manager
  refuses to store the session, featherplay stays signed in until it closes, as before, and
  now says so in a toast: "Signed in, but Windows couldn't save it for next time." Until now
  it only asked you to sign in again at the next start. The log keeps Windows' error code,
  and Copy diagnostics shows it ("Last sign-in save error").

## [0.2.1] - 2026-11-09

### Changed

- Toasts are rounded pills that stand out from the page in the light theme too, and their
  button ("Undo", "View") now looks like a button, with a focus ring from the keyboard; the
  toast stays open while it has the focus. A toast saying something went wrong starts with
  an alert sign and stays 5 seconds instead of 3. A new toast while one shows brings its
  line in, so the change is seen.
- Music videos show by their short title: "Mirror ft. Bruno Mars" instead of "Mirror ft.
  Bruno Mars (Official Music Video) (feat. Bruno Mars)", everywhere the title is shown and
  in scrobbles. Only video tags such as "(Official Video)" or "(Visualizer)" go, and a
  "(feat. …)" that repeats a featured artist already in the title; "(Live)" or "(Remix)"
  stay. Plain songs are unchanged.

### Fixed

- Songs could start slowly for half an hour: one bad answer from YouTube, met by a few
  songs at once, turned the fast way of starting them off for 30 minutes, so each song took
  3 to 10 seconds. Now featherplay asks again at once with a fresh session (about half a
  second), counts that answer once, and is back to the fast way after 5 minutes at most.

- The first run's helpers download works behind a proxy. featherplay, and yt-dlp with it,
  now go through the proxy set in Windows' settings (Network > Proxy, "Use a proxy server"),
  as they already did through `HTTPS_PROXY`. A proxy script or "Automatically detect
  settings" isn't read yet.
- The helpers download tries harder before it gives up. A download that can't connect,
  times out, is cut off or meets a server error is tried twice more, and a new file that
  antivirus is still scanning is waited for, up to about 6 seconds. When GitHub can't be
  reached, yt-dlp comes from featherplay's site and Deno from Deno's own download server,
  each checked against a SHA256 pinned in featherplay's code, as GitHub's are.
- When the helpers still can't be downloaded, the toast says why: no connection ("Check VPN
  or proxy"), antivirus, a damaged download or a full disk. Its **Copy diagnostics** button
  copies what Settings > About's does, which now also names the proxy and how the last
  helpers download failed.

## [0.2.0] - 2026-11-09

### Added

- **Check for updates** in Settings > About, beside the version, with when it last checked
  or why it couldn't. The About banner also says when the update is downloading, when a
  download didn't finish (it's tried again an hour later), and when the last update didn't
  install, and it links to what's new. A Scoop install shows `scoop update featherplay`.
  A long session checks again, once a day, when you resume playback or reopen the window.
- An equalizer and "Even out loudness", in a new **Sound** section of Settings, both off by
  default. The equalizer has five bands (60 Hz to 12 kHz, ±12 dB) with Bass, Treble and
  Vocal presets, and Custom… opens the bands; boosts turn the overall level down a little,
  so nothing distorts. Even out loudness is a compressor, Light or Strong (Pear's Audio
  Compressor settings). Both apply while a song plays. Streaming quality and Output device
  moved to Sound too.
- **Match song volumes**, on by default (Settings > Sound): songs YouTube measured as louder
  than its reference level play turned down to it, as YouTube Music's own player does, so a
  loud master doesn't jump out after a quiet one. Quieter songs play as they are. Each song
  keeps its own level through a crossfade, and switching it applies to the playing song at
  once, without a jump. Songs that play through yt-dlp have no value and play unchanged.
- Skip silence, off by default (Settings > Playback): Start and end skips the silence before
  a song starts and after it ends, and Everywhere also shortens silences of 2 seconds or
  more inside a song to half a second. The player bar, Discord and Last.fm stay in step:
  the time jumps ahead, and skipped silence doesn't count as listening time.
- Crossfade, off by default (Settings > Playback): the end of a song fades into the next
  over 2, 5, 8 or 12 seconds. The fade starts before the music ends, not before a silent
  outro. Songs from the same album, Repeat one and the end of the queue never fade. Next,
  Previous and a click on another song cut, unless **Fade on skip** is on: then they fade
  over 2 seconds.
- Playback speed (Settings > Playback): 0.5×, 0.75×, 1.25×, 1.5× or 2×, at the same pitch,
  remembered across restarts. Away from 1× the player bar shows the speed as a small pill
  that opens the same choices. Times stay in the song's minutes; Discord, the media card
  and scrobbling follow the speed (a scrobble counts the song's time heard).
- Keyboard shortcuts for the transport: `Ctrl+Left` Previous, `Ctrl+Right` Next, `Ctrl+S`
  Shuffle and `Ctrl+R` Repeat (not while you're typing in a field).
- Every button of the player's transport, and the speed pill, shows a tooltip after a
  moment's rest: its name (Shuffle and Repeat say whether they're on) and its shortcut, in
  one style with Play, Lyrics and Not for me, whose tooltip is now one line ("Dislike and
  skip"). **Show tooltips** in Settings > Window turns them all off.
- **Keyboard shortcuts** in Settings > Window lists every shortcut, the media keys and your
  global hotkeys; `Ctrl+/` opens the list from anywhere.

### Changed

- Home no longer shows "Music videos for you": its cards are built around the picture, and
  featherplay plays only the sound.
- "Prefer song versions" now applies to music videos started from anywhere (Home, search,
  artist pages, playlists, the queue), not only the radio's: featherplay finds the song
  version ahead, while you point at a video or while the songs before it play. A start
  never waits for it: a video clicked before its song version is ready plays as the video,
  to its end. The player bar, the media card, lyrics, Discord and the scrobble name the
  song that plays, with its cover.
- Search suggestions come while you type, from the third letter, instead of only after you
  stop: at most five requests a second, and an answer never replaces a newer one.
- Home's "Pick up where you left off" card is shorter and stops where the shortcuts under
  it stop, instead of running the window's width: the song, its progress and its buttons
  in one column beside the cover, then the next three songs in the queue as a list.

### Fixed

- Pausing, resuming and skipping no longer click: the sound ramps out and back in over
  30 ms.
- A radio's music video that plays as its song version no longer skips parts of the song
  with SponsorBlock's segments for the video (its intro, its skits).
- An update's toast waits until the window is back from the tray or the taskbar, and stays
  10 seconds, so it's no longer missed; a failed check tries again an hour later, not the
  next day.
- A toast's button does what it says. "Restart to update", "Undo", "View", "Sign in" and
  "Get it" closed the toast and did nothing; Settings > About's update button worked. On
  0.1.2 the toast's "Restart to update" still does nothing, so update to 0.2.0 from Settings >
  About.

### Security

- The Amuse endpoint answers only the Amuse widget's page (`https://6klabs.com`) and apps
  on the PC. Any website open in a browser could read what was playing while Amuse was on;
  now other pages get a 403 and no CORS headers. It also refuses requests whose `Host`
  isn't 127.0.0.1, localhost or [::1] with its port, so a page can't reach it through DNS
  rebinding. A home-made overlay that read it from a local file or another site, as Pear's
  plugin allows, is refused too.
- Automatic updates are signed. Each release's `SHA256SUMS.txt` now carries a minisign
  signature, made on the maintainer's PC, for that version. The installed copy checks it
  with the keys built into featherplay before it downloads a setup, and refuses an update
  with no signature, a bad one, or one for another release: About then says the update
  couldn't be verified and links to featherplay.candygoogy.dev. Someone who could upload
  files to a GitHub release can no longer make copies install them. Copies up to 0.1.2
  update to this one with the SHA256 check only.

## [0.1.2] - 2026-11-07

### Added

- Opus playback. Songs play the Opus stream (about 130-140 kbps) when there is one, which
  sounds better than AAC at about the same data use. A **Streaming quality** setting
  chooses: High (Opus) by default, or Standard (AAC at 128 kbps).
- featherplay works without signing in. Search (every tab), artists, albums, public
  playlists, Home, Explore, radio, lyrics and playback all work signed out, and the app
  starts on Home rather than the sign-in page. The library, Liked songs and History ask you
  to sign in where they would show, and so do likes, dislikes and Add to playlist. "Your
  session has ended" now shows only when a session really ends.
- "Use Microsoft Edge", beside the regular sign-in and the cookie paste: Google's
  sign-in in a real Edge window, with Edge's address bar, passkeys and Windows Hello, in a
  temporary profile that's deleted afterwards. featherplay keeps only the YouTube Music
  session from it. The regular sign-in window stays the default.
- Amuse support: an **Amuse** switch in Settings > Local API, off by default, answers the
  Amuse now-playing widget on port 9863 as Pear's Amuse plugin does. It only reads, and it
  has no token, so while it's on, any app on your PC, and any website open in a browser on
  it, can see what's playing.

### Changed

- The sign-in page lists the ways in as one card: Sign in with Google (recommended), Use
  Microsoft Edge and Paste a cookie header, each a row you can click or reach with Tab and
  Enter. When Edge can't be used on your PC its row says so, and **Why?** shows the
  reason. A line says what featherplay keeps, and **Continue without signing in** takes you
  Home.
- The sign-in window has a slim browser frame: back, reload, and a read-only address with
  a padlock for https, the real host in full and "Google's page" on Google's own sign-in
  hosts. The address comes from WebView2, never from the page. A link that would open a
  new window opens in this one, under the same address. It opens centred over the page and
  fits short screens.
- The sign-in page has no search bar and sits in the middle of the space beside Up next.
  **Why?** and **Paste a cookie header** ease open, and a way in that fails says what
  happened and offers **Try again**, instead of a technical message.
- Signed out, Library, History and Liked songs show the same sign-in card in the same
  place, and the sidebar has a small card to sign in from.
- Now playing shows "Playing from" at the top (click it to open the album, playlist or
  Up next), the song's buttons beside the title, and the artists and the album with its
  year on lines of their own. Long titles take two lines, and in small windows the title
  steps down a size so nothing crowds the player bar.
- A song with no lyrics keeps the cover view: the Lyrics button says "No lyrics" and the
  Lyrics tab says where featherplay looked. After a failed lookup, both offer to try again.
- Discord has a group of its own in Settings, its options beside a preview card with your
  account photo, the status and the activity as your friends see them. Hovering an option
  lights the part of the card it changes. The Play song button shows to your friends only:
  Discord hides it from you, and the card says so. The local API moved to a Local API group.

### Fixed

- Songs start sooner. The stream links YouTube sends before a short ad are no longer taken
  as refused: featherplay waits the few seconds out in the background, and for a song you
  click it races yt-dlp so the first that plays wins. Songs ahead in the queue are prepared
  in play order.
- yt-dlp's daily update ran at every start instead of once a day.
- The tray's mini player closes when you click the taskbar or another app, and no longer
  closes by itself right after opening, or when you press its buttons.
- featherplay starts and plays nothing, instead of exiting, when the sound device can't be
  opened.
- A search tab with no results says so instead of "The music service sent something
  unexpected".
- On Now playing, the player bar's Up next button now hides and shows the side panel (Up
  next and Related), and the page remembers your choice.
- With that side panel hidden, Now playing's cover and its title, artists and album sit as
  one block in the middle of the window, the cover larger where there's room, and long
  credits shorten with an ellipsis instead of running off to the right.
- Opening Up next in a window just over 1100 px wide no longer darkens the page behind it:
  the sidebar folds to its icons while the panel is open, and the page makes room.
- Resizing the window by its edge keeps up with the pointer better: on a 4K screen each step
  of the drag takes a third to over half less time than before.
- featherplay starts on a Windows without the Visual C++ Redistributable: the installer
  brings the runtime it needs. The portable exe still needs it (Scoop suggests it).

## [0.1.1] - 2026-11-04

### Added

- Native ARM64 builds: `featherplay-arm64.exe` and an ARM64 installer, with ARM64 yt-dlp
  and Deno.
- Automatic updates for the installed copy. A newer release downloads in the background,
  its checksum is checked, and "Restart to update" installs it. A setting turns this off.
  The portable exe still only says that a new version is out.
- Search suggestions while you type: completions, and songs, albums and artists to open
  directly.
- A Volume step setting (1, 2, 5 or 10 %) for the mouse wheel and the Up and Down keys.
  The volume shows above the slider while it changes.
- "Skip songs I've disliked", on by default. A disliked song is passed over when the queue
  moves on, but still plays when you pick it.
- Like or dislike a whole album, or remove those ratings, from the album's ⋯ menu.
- A pin for the tray's mini player that keeps it open and on top. You can also click or
  drag its progress line to jump within the song.
- A setting to open the main window, instead of the mini player, with a left click on the
  tray icon.
- A sign-in whose cookies hold several accounts or brand channels asks which one to use.

### Changed

- Album likes and dislikes go out three at a time, so a whole album is done about three
  times faster.
- The main window comes back from the tray with Windows' restore animation.

### Fixed

- Audio no longer skips or stutters while the CPU is fully busy.
- featherplay starts without a sound output, for example with the speakers off, and says
  so when you press Play, instead of closing silently.
- Pages fit next to the Up next panel in a narrow window instead of running under it.
- Song notifications show featherplay's name and icon instead of "Windows PowerShell".
- The lyrics take the playing song's colour on every page.
- Settings lines up with the page's edge.
- A song you disliked no longer plays when you start its list again from the page.

## [0.1.0] - 2026-11-03

The first release: a native Windows player for YouTube Music, for Windows 10 and 11 (x64),
as a per-user installer or a portable exe.

### Added

- Home, Explore (new releases, charts, moods and genres) and History, including what you
  played on other devices.
- Your library in the sidebar: liked songs, your own and saved playlists, albums and artists,
  most recently played first.
- Search for songs, albums, artists and playlists, with filters (`Ctrl+K`). A pasted YouTube
  or YouTube Music link finds the song.
- Album, playlist and artist pages, and a right-click menu on songs and playlists: play next,
  add to queue, add to a playlist, start a radio, rename or delete your own playlists.
- A click usually plays at once: the song under the pointer, the next one in the queue and
  the one you left off on are fetched ahead.
- Radio from any song, and autoplay of similar songs when a list ends (or the list repeats).
- Up next: reorder, remove and clear the queue, with Related songs beside it.
- Synced lyrics from LRCLIB or YouTube Music, in the cover's colour; click a line to jump to
  it. They're looked up only while on screen, and a setting turns them off.
- Audio only. When a music video has a song version, the song plays; radio can leave out
  user uploads and podcast episodes, and SponsorBlock skips the non-music parts of music
  videos.
- The last session comes back paused: queue, song and position. Nothing starts on its own.
- Like a song, or mark it "Not for me" to skip it and dislike it on YouTube Music.
- Choice of output device, with a fallback to the default one if it goes away, and a volume
  slider that follows a loudness curve.
- Media keys and the Windows media overlay, Previous, Play and Next on the taskbar thumbnail,
  and a notification-area icon with a mini player.
- Keyboard and mouse: `Space` plays and pauses, `Ctrl+L` shows or hides lyrics, `Alt+Left`
  and `Alt+Right` or the mouse's back and forward buttons move between pages.
- Optional track-change notifications and global hotkeys, off by default.
- Scrobbling to Last.fm, ListenBrainz or both, with cleaned-up titles and artists. Plays that
  can't be sent wait and go later.
- Discord status, off by default.
- Switching between Google accounts and their brand channels.
- Dark, light or follow Windows, with the accent taken from the cover or a colour you pick.
- Sign-in through a small WebView2 window, or with a pasted `Cookie` header. The session is
  kept in Windows Credential Manager.
- A per-user installer with no admin prompt. It upgrades in place, and its uninstaller
  removes settings, cache, helpers, sign-in data and Credential Manager entries.
- A local API, off by default (Settings > Integrations): what's playing and the controls for
  stream overlays, Stream Deck plugins and scripts, over HTTP and a WebSocket on 127.0.0.1.
  It follows Pear Desktop's API Server (port 26538, its routes and events), and every request
  needs the token shown in Settings.
- A daily check for a newer featherplay on GitHub, shown as a toast and in Settings > About.
  A setting turns it off.
- When songs can't play, a plain message says why, and featherplay updates its helpers.
- One featherplay at a time: starting it again brings up the window that's already open.
- A log file and crash reports in `%LOCALAPPDATA%\featherplay\logs`, with cookies, tokens and
  keys left out. Settings > About opens the folder and copies a diagnostics summary for bug
  reports.
- A Language setting. featherplay ships in English and is ready for translations
  (CONTRIBUTING.md says how to add one).

[Unreleased]: https://github.com/candygoogy/featherplay/compare/v0.14.2...HEAD
[0.14.2]: https://github.com/candygoogy/featherplay/compare/v0.14.1...v0.14.2
[0.14.1]: https://github.com/candygoogy/featherplay/compare/v0.14.0...v0.14.1
[0.14.0]: https://github.com/candygoogy/featherplay/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/candygoogy/featherplay/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/candygoogy/featherplay/compare/v0.11.1...v0.12.0
[0.11.1]: https://github.com/candygoogy/featherplay/compare/v0.11.0...v0.11.1
[0.11.0]: https://github.com/candygoogy/featherplay/compare/v0.10.2...v0.11.0
[0.10.2]: https://github.com/candygoogy/featherplay/compare/v0.10.1...v0.10.2
[0.10.1]: https://github.com/candygoogy/featherplay/compare/v0.10.0...v0.10.1
[0.10.0]: https://github.com/candygoogy/featherplay/compare/v0.9.2...v0.10.0
[0.9.2]: https://github.com/candygoogy/featherplay/compare/v0.9.1...v0.9.2
[0.9.1]: https://github.com/candygoogy/featherplay/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/candygoogy/featherplay/compare/v0.8.1...v0.9.0
[0.8.1]: https://github.com/candygoogy/featherplay/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/candygoogy/featherplay/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/candygoogy/featherplay/compare/v0.6.2...v0.7.0
[0.6.2]: https://github.com/candygoogy/featherplay/compare/v0.6.1...v0.6.2
[0.6.1]: https://github.com/candygoogy/featherplay/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/candygoogy/featherplay/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/candygoogy/featherplay/compare/v0.4.2...v0.5.0
[0.4.2]: https://github.com/candygoogy/featherplay/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/candygoogy/featherplay/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/candygoogy/featherplay/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/candygoogy/featherplay/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/candygoogy/featherplay/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/candygoogy/featherplay/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/candygoogy/featherplay/compare/v0.1.2...v0.2.0
[0.1.2]: https://github.com/candygoogy/featherplay/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/candygoogy/featherplay/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/candygoogy/featherplay/releases/tag/v0.1.0
