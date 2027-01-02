# How featherplay is built

This guide follows a click from the Rune window to the audio device and back. It maps
the [threads](#threads-and-how-they-talk), [crates](#the-crates) and [files](#files)
involved. Paths are relative to the repository root.

## The repository at a glance

| Folder | What's in it |
|---|---|
| `apps/featherplay` | Native startup, Rune views, window state, the desktop integrations and the offline probe. Rust and app tests live in `src/`. Fonts and logo artwork live in `ui/`. |
| `crates/*` | The libraries for playback, catalogue access, storage, integrations, platform services and the window-independent controller. |
| `vendor/` | Audio dependencies and Rune's GPU backend, patched through `[patch]` in `Cargo.toml`. Each has a `VENDORED.md` that lists its changes. |
| `packaging/` | The Inno Setup installer, the Linux AppImage and archive (`packaging/linux/`), the winget and Scoop manifests, the third-party licence list, and the release signing scripts. |
| `site/` | The website: static Astro pages on Cloudflare, plus one small Worker that serves `/music/*` in byte ranges (`site/README.md`). |
| `docs/` | User-facing docs, such as `docs/local-api.md`. |

## The Rune app

Only `apps/featherplay` depends on Rune. Its `Cargo.toml` pins a Git revision and selects
the runtime, rendering, text, accessibility and desktop features. Views are Rust functions
that return Rune elements. The build script bundles the gettext catalogue, renders icons
from `ui/logo/`, turns the mark's shapes into glyphs and embeds the Windows resources.
`i18n::Language` selects the catalogue and sets Rune's locale and label callback on
startup and on language changes. Rune supplies dictionary names in that locale.

### Startup and test modes

`apps/featherplay/src/main.rs` chooses the entry point at compile time. All three builds
produce a binary named `featherplay`.

| Build | Entry point and behaviour |
|---|---|
| Default | `launch.rs` parses the command line, handles a second launch and starts the controller. A second launch waits as long as the first may take to quit (`PATIENCE`), then says in a system message that it isn't answering. It passes an empty argument list to Rune so a link can't supply framework options. The native window supports GPU rendering and a CPU fallback. |
| `probe` | `probe.rs` runs the views headlessly. `transport/offline.rs` sets up a temporary home inside an absolute, local `FEATHERPLAY_HOME`, a demo catalogue, a local AAC fixture and null audio output. A filter limits which actions can reach the controller. |
| `perf-harness` without `probe` | `perf.rs` drives the native app from `FEATHERPLAY_PERF_SCRIPT`. With a script and `FEATHERPLAY_PERF_FIXTURES=1`, it substitutes fixtures for the catalogue and stream resolver. The desktop rigs supply local audio with `FEATHERPLAY_PERF_AUDIO` and collect step results in `FEATHERPLAY_PERF_OUT`. |

Only the AppImage update rig needs the additional `update-test-server` feature. See
[CONTRIBUTING.md](CONTRIBUTING.md#tests) for the separate test runs.

### Window and state

Under `apps/featherplay/src/`, start with these modules.

- `shell.rs` builds the Rune `App<State>`, wires the setup, poll, key and close handlers,
  and composes the header, navigation, current page, Up next, player bar and overlays.
  The default size is 1280×800. The minimum for opening and resizing is 480×600,
  wider above 100 % zoom. A window made narrow before zooming can still have
  only 320 points for its contents. `ui/size.rs` names the four widths a view can have:
  narrow under 800 points, medium to 1039, wide to 1399 and extra wide. The shell picks
  the class once per view. Up next is a panel as high as the window beside the library, and a
  card over the song and in a narrow or medium window. The sidebar is a menu in a narrow one
  and icons in a medium one. `shell/sidebar.rs` folds it and opens the
  menu. The row over it stays where it is, and the page is laid out once for each end.
  `ui/parts/navigation.rs` draws a selection across the row. Each mark fades in place.
  Page links and saved music share the same width and label tracks through a fold.
  Once the tabs fade, the list closes the space under Liked songs.
  The gear for Settings ends the account's row, or has a row above the picture in a rail.
  Its key stays the same, so it keeps the focus. It changes places while it can't be seen.
  `ui/parts/tabs.rs` draws a line on the chosen tab itself, measured from its name.
  Changing views replaces that line along with the contents. A filter fills its own
  button. Filter groups let an arrow choose the next item and keep focus there while
  results load. Artist releases keep sort order in its own group beside the filters.
  The pictures in the lyrics menu form a horizontal group inside a vertical one.
  `lyrics/menu.rs` returns the focus to the selected picture from either end of the list.
  The menu belongs to the page, not to its button, which every layout puts somewhere else.
  It keeps the place where it opened until the window changes size.
  Only form answers share a sliding ground in `ui/parts/slots.rs`.
  `stage::Column` starts each music page one `Class::inset` from the sidebar.
  Covers and their placeholders use the full grid width. Song lists,
  History and Stats limit their rows to `ui::size::SONG_COLUMN`.
  Collections measure the cover separately.
  A short window stacks the header above the songs when the minimum cover
  would take space reserved for the title, credits, actions and player bar.
  When a cover moves above a list or back beside it, `browse::view`
  keeps the scroll view under the same parent. When the header mounts,
  it adjusts the scroll offset to keep the songs at the same height on
  screen. A page at the top stays there so the whole cover shows.
  The space to the right still scrolls the list.
  Settings uses its own frame for the section list and form.
  The sidebar and the top row are one frame. `shell/sheet.rs` draws the page's ground on
  it, `Class::lead` says how far below its edge every page begins, and `ui::from_edge`
  puts that on the page's own list and on a cover column beside it, whose content fades
  out there. At the bar `controls::page_end` takes away what is on the sheet, not the sheet.
- `scene.rs` decides what is on screen: where the song is (in the bar, beside the library
  or over the whole window), which view of it shows, the order of the layers, which of
  them takes input and where the focus goes back to. It owns the one movement of each. The
  library stays in the tree under the song, and is neither built nor drawn once it is
  covered. While
  the song opens, the library is built again only when a poll or a handler changed
  something (`Scene::polled`). The scene also
  remembers where a page was scrolled and what was searched for in Settings, and brings the
  page back that way. Each visit to a genre has its own scroll position. Stats keeps
  the period and whether Top songs was expanded, and waits for the count before
  restoring the position. Only while replacing a page, the scene suppresses Rune's move to
  the nearest surviving control. Keyboard focus goes to Play or the first control on
  the new page. Back restores the opener. Rune still returns focus when a dialog closes.
  Code outside the page that acts on it, such as a shortcut or a menu,
  asks `State::library_live` first: it is false under the song, the card of Up next in
  a narrow or medium window and the sidebar's drawer. A reply to an earlier edit asks
  `State::library`, which names the page wherever it is. That card takes the input from all but
  the player bar. Where the cover, the words and Up next do not fit side by side, Up next lies
  over the words or has their place. `song::words` says which, and the Lyrics button then puts Up
  next away. `stage.rs` and `shell.rs` only draw what its `Frame` hands them.
  `stage::next` draws Up next as one surface, whatever its shape. The shell passes the
  width the page regains when the panel closes, so `home::shelves` can keep songs on
  their rows. `home::rail` and `browse::rows` count whole columns for a page turn.
  Both use `ui::parts::list::shelf_arrow` to take unavailable directions out of keyboard navigation.
  `ui::parts::list::ShelfEdges` lets the next and previous columns show through the
  page padding. A single clip fades the strip into the surface beneath it. The padding
  falls outside the first and last cards, so the fade leaves both ends clear.
  No screen puts the song beside the library yet.
- `state.rs` owns the current `Page`, navigation history, settings, playback snapshot and
  each feature's state. `State::enter` starts the work for a page. An account change
  replaces the catalogue source and clears the old account's page state and pending work.
- `home.rs` handles Home and History. `home/shortcuts/sidebar.rs` lists all of one
  kind with the pins first, or only the pins and what was opened or played lately.
  `folders.rs` publishes an immutable per-account snapshot to both lists after a local
  edit. The sidebar indexes unpinned entries by ID. The Playlists shelf keeps folders
  ahead of the visible catalogue indices, so a folder can never act as a playlist in
  the queue, selection or removal code. A drop uses the IDs under the pointer and the
  saved order, which includes missing playlists. Only the local folder file changes.
  The Library cache pairs the account key with a SHA-256 fingerprint of the stored
  login. A missing or mismatched pair waits for a new answer from `Source::whose`.
  Folder reads follow accepted edits on the ordered writer, even across sign-out.
  Clearing invalidates all older writers under the lock that guards the final save.
  Import reviews belong to the source and folder generation they were made for.
  Partial reads merge with stored rows by id. Only a complete list retires missing rows.
  `home/shortcuts/menu.rs` builds the menu of a playlist, an album or an artist once, for
  its row in the sidebar and for ⋯ on its page. The page leaves out what stands beside ⋯,
  and `playlists::picked_menu` takes its place while songs are picked.
  The menu keeps the playlist commands it opened with so a library refresh cannot
  move keyboard focus. Commands that no longer apply are disabled until ownership agrees
  again. Reopening the menu shows the current commands.
  When an artist page names an older channel, the sidebar folds its pins, visits, plays
  and hidden suggestions into the page id, keeping the first occurrence of each.
  Each identity's `artist-pages.json` remembers the two ids across restarts without
  changing the pins file older versions read.
  Each identity's `recent.json` keeps those visits, including albums, playlists and
  artists played from cards. Turning off or forgetting suggestions leaves the visits alone.
  `home/shortcuts/recent.rs` takes rows out of Recent. `dismissed.json` keeps their keys and
  leaves the visits and plays as they are, so Home and Stats don't change. Opening or playing
  one drops its key. A page that is read again and a queue that goes on don't count as that.
  Each removal and return waits as one key until it was written into the newest file, and is
  forgotten then, so a window that stood open brings back no old one. What still waits is
  tried once more at quit. Only keys that no saved
  visit or play needs are dropped past 200. Starting a removed one with suggestions off notes a visit
  and no play. A sign-in that isn't kept has all of this in memory.
  `home/shortcuts/slide.rs` moves a scrolled list's place along while its rows close up or
  come back. Room under the last row keeps the old end until then, so nothing jumps.
  `home/shortcuts/said.rs` has the one answer to whether the library has something: yes, no
  or not known. The notes of the rows, the menus and their commands all go by it. The last
  word counts, of a page, of a save here or of a list, by when it was asked for. Music's part
  of the playlists and the website's are held apart, each with its own time and its own ids
  (`cache::Grid` has the website's), and an answer older than the part it is for is ignored.
  A confirmed save that comes from the disk is a word as well, unless there is one from this
  run. No needs both
  parts, and is as old as the older one, so Recent also reads the website's list once when it
  holds a playlist nobody has said anything about. Unknown has no note.
  `sidebar::keep_keyboard` hands the focus on when its row goes, whatever took it: to the next
  one, else to the last, else to the button over the list.
  Home takes suggestions from counted
  plays in `played.json` and the library, never from visits alone. The settings keep
  which of them it is; a drag that opens another list only peeks at it. The order is made
  when a list is shown, so that nothing moves under the pointer. All pins are there, while
  Home's tiles stop at 24. `home/shortcuts/drops.rs` says what a drag does there:
  where among the pins a card goes, which rows take songs, and what opens after 450 ms.
  `home/quiet.rs` is the page for nothing, offline and failed, for Home and `browse/view.rs`
  alike. `tried` keeps an error on the page while its request is made again, and
  `ui/parts/quiet.rs` draws the sleeve and the words, and a small one for a page that
  stands while its next part or its renewal did not come.
  `browse/recovery.rs` watches one visible read that got no answer
  (`ApiError::unanswered`). Home and Explore use the Home request ID.
  Search, details and Library use the Browse generation. The next try waits
  5, 15 or 45 seconds. A network notice or a successful catalogue read can
  bring it forward. Leaving the page or changing accounts drops the wait.
  Hiding the window cancels it and showing it allows one more try.
  When the connection drops or returns (`connection`), `State::event` puts the page and its
  history back only if `Catalog::login` still names the same login.
  Library keeps eligibility on each failed shelf and reuses the website
  grid when only Music needs another read. The saved login's reconnect
  schedule, split video search and later podcast pages are separate.
  `browse.rs` handles the
  library, lists and search results. For Back and Forward, `browse/ahead.rs` keeps
  completed answers for up to six recent searches, for five minutes. Each visit has
  its own answers for All and the filters. All supplies the top result. A new search
  for the same words gets its own answer. Each answer carries its own spelling hint
  from `didYouMeanRenderer`. Only the Music reply supplies it in Videos. The
  suggestion starts a new visit under the active filter when pressed.
  A show keeps its next shelf with the visit. `browse/podcasts.rs` requests one
  page on Load more or starts a new order from a matching service menu. The
  queue keeps the order at Play. Only the small `Track.episode` reference goes
  into a session. Opening details reads and formats the notes and inline links
  in `ytm/src/convert/episode.rs`, drawn by `browse/notes.rs`.
  A chapter selection reaches the controller as one action so a new episode
  can resolve at that time without seeking the previous track.
  `browse/view/library.rs` is the Library's page, one
  shelf for all kinds: it builds only the cards in sight, and takes its room from
  `Shelf::room`, which the shell sets. A kind that was read is there at once on the way back
  to it and is read again in the background. An empty Albums answer leaves the full
  grid to the other kinds even if a refresh fails. A page at the top stays there.
  When a scrolled grid changes size, the Library remembers the first whole card
  under the tools by section and ID, and how far down the screen it was. A refresh
  can move the card to another row. The next resize or zoom keeps the same card
  unless the scroll offset has changed since the last layout settled. Beside it,
  `letters.rs` jumps to a letter, `picks.rs` picks several cards or songs and carries them,
  and `covers.rs` reads the first songs of a playlist that has no picture, for its cover.
  For a new playlist the cover and the page retry a missing first page three times.
  A failed cover read waits for another visit.
  Liked songs has two lists on one page (`browse/liked.rs`): the songs, and behind them, once
  those are all there, the first page of the liked videos that aren't songs.
  The service can take a moment to list what was saved or removed here: `browse/saves.rs`
  shows its older lists with the change in them, in the Library, in the sidebar and on the
  disk, and the page of the thing itself, until a complete list has it. New playlists
  also appear in the destination picker. For the current account, the app remembers
  up to 256 recent creations by the ID in the create reply. A copy or import can
  join that list even if an append stops or the first count fails. If a live read,
  even a partial one, shows a playlist as not owned, `Saves::ownership` records that
  denial so `playlists::made` drops stale local ownership.
  `browse/view/removal.rs` takes the picked cards out of the library, and is the same thing
  turned round for Undo. One runs at a time, and while it does, Save, Subscribe and Remove
  wait. Every card is told to the account once, after a look-up where its card doesn't name
  the list or the channel. Nothing is kept for later: a card leaves once its answer is there,
  a refused one stays, and what an answer was lost for is looked for in a list that is read
  anew. If that has no answer either, the message says so, and what an Undo did not bring
  back can be tried again. What was saved again meanwhile leaves the Undo
  (`removal::put_back`, after every change and once more before it runs, since a list can
  have some again), which goes with the last of them. At the end the lists on the disk have the change too. A change of
  the login ends it, and is asked for once more between a look-up and its write.
  `carry.rs` is what a drag of cards, songs or sidebar rows carries, for whatever takes it.
  What a hand holds is taken once, at the press, and is the only thing a drag, a drop or a
  tool of the selection reads: if the selection or the list has changed by the time it
  counts, nothing happens. A drag goes where the mark was shown: a list that changes under a
  pointer at rest takes nothing until that moves. Rows of the sidebar are keyed by what they
  are, so a press or a held key ends with its row. Adding songs returns their entries, which
  are matched with what was asked in one place, so Undo takes out these and no older copies.
  Likes have no Undo: a song goes the way of its heart and stays picked, so the same button
  takes the like back. How a song is rated is
  answered in one place, `menus::rating`: on its way, confirmed here, as its own copy says, or
  as the copy in the player or the queue says, since radio and search leave ratings out.
  A fresh row requested after confirmation can replace that rating, including an explicit
  neutral one (`Track::like_known`). Live pages can fill in missing likes and dislikes
  for the current song and the next songs after a restart. The player snapshot stays
  intact. The song menu remembers up to 512 ratings, giving local changes priority,
  and 512 complete pairs of library actions. Live reads date those pairs when requested,
  even before a menu opens. A row from the queue can fill a gap but has no read date.
  At capacity, recently opened menus and confirmed changes take priority over pairs
  seen only on a page. Opening a menu never changes its read date. Changing account clears both.
  A like or a dislike is sent for every song it is asked for, and a
  rating is taken back only where it shows. A heart does what it showed as the press went down,
  or nothing (`controls::of_rating`).
  `search.rs` owns the search field and suggestions. When the field is empty,
  pressing it or using the search shortcut opens recent searches. Moving focus
  there leaves them closed. If the user has moved down the list of suggestions,
  the shortcut selects the query and brings its row back into view.
  The shell keeps the header under the window root and raises it
  above the other controls while suggestions are open. This keeps focus in the
  same editor as the panel opens and closes. `playlists.rs`, `menus.rs` and
  `queue.rs` handle edits and actions for the displayed items.
  What Up next holds is in `queue/panel.rs` (the parts), `queue/song.rs` (a row and what a hand
  does with it) and `queue/travel.rs` (where the list is, the mark of the current song and the
  way back to it).
  `queue/picks.rs` has the songs that are chosen together, the row with the focus and the keys of a
  row. `queue/room.rs` moves the rows that make room for a song or close over one that went. They
  also give way to a song that is dragged, and stay there after the drop until that edit is
  answered. `carry.rs` represents dragged songs, albums and playlists, including covers
  from Search and the shelves on Home, Explore and artist pages. `queue/drops.rs`
  handles drops on the button and between songs. A `Gap` identifies the two songs on
  either side of a drop. Only vertical pointer movement or a scroll of the user's picks a
  new row, so sideways motion on release keeps the chosen gap even if playback advances;
  when the list changes the place goes with its songs, and there is none once both
  are gone. The window or the controller refuses the drop then (`QueueInfo::refused`), and what is
  only said leaves the Undo of an earlier edit or removal, which comes back after it. All of them tell the songs apart by the
  queue's own number for each entry (`EntryId`), never by place or recording, so two copies of a
  song are two songs here. Before a row key can move or remove a song, the window
  checks that the entry at the focused position still has that number. The header
  acts directly on the selection.
  `queue/comments.rs` owns a single recording’s bounded discussion. Only a visible
  Comments tab starts reads. The WEB client in `crates/ytm/src/api/comments.rs`
  discovers the exact recording’s section with a field mask, then follows its opaque
  cursors. The converter joins rows by entity keys. Account, queue entry and view
  changes invalidate late responses. Avatars bypass the cover cache and disk.
  An avatar that arrives fills the picture its row already draws, without a new view.
  A long comment reads its height in the view only once someone has unfolded it:
  such a read builds the whole window again for each row that scrolls in.
  The editor holds up to eight in-memory drafts by sign-in, channel, recording
  and target. Public actions bypass the controller’s retry queues. They re-read
  the target form and compare the active Music and WEB channel IDs before one
  redirect-free request. A lost acknowledgement leaves the outcome unknown.
  `queue/related.rs` keeps the answers of the last 32 songs and the requests still on their way,
  so a song is asked about once per account by itself. One that failed is asked for again on a
  later visit, when the song's sound comes through after a stall, or with Try again.
  Starting a new list or radio keeps just the waiting `picked_ranges` for a
  **Play next** message. Another play transfers those songs to the new offer.
  `Queue::station` identifies the replacement even when a radio arrives later.
  The controller checks that number before restoring or forgetting the picks.
  Restoration uses `PlayNextAll` so later pages respect the promised order.
  The offer lives only in memory and expires with the message or a new edit.
  For Undo of songs that were added, removed or moved together, `queue/undo.rs` in `crates/core`
  keeps a second queue that never had it. What is no edit happens to both: a song ends, a late
  page or a radio's songs arrive, something is learned of a song. Undo puts that queue in place
  of the other. Every other input lets it go: `Player::leaves_undo` names those that do not, and
  a new input has to be placed there. So does music that goes on to a song that came after the
  edit, or back to the start of the list. An edit has a number (`Asked::number`). Its message
  shows once it was really done and as long as it can be undone (`QueueInfo::undo`), its button
  and Ctrl+Z undo that one or nothing, and with it the second queue goes too
  (`QueueAction::ForgetUndo`). What becomes of an edit is told at once (`queue::say_done`), also
  while a crossfade still shows the last song and holds the state of the next one back. After a
  change of the list nothing in it lights up or can be removed by the pointer until that has
  really moved (`wheel::keep_still`). A press on a skip counts only for the song it began on
  (`controls::of_song`).
- A press, a held key and a drag do what they were for as they began, or nothing. Whatever can
  come to be for something else under a pointer that is down has one of two ways to that. Where
  the focus goes with the thing, as in the sidebar, the accounts, the devices and the cards of
  the Library, the key of a row says what the row is, never its number. So the row takes the
  press and the focus along, and a press ends with it. Where the focus stays on the place, as on
  the next songs, the rows of a playlist, the shelves of Home, the lines of the lyrics and the
  buttons for the song that plays, the key is the place, and the press goes through
  `Aimed::on_aimed_press` in `ui/parts/pop.rs` with what stands there. One of them is enough. A
  generation that only the handler knows is not, since the handler is a new one after each
  build. The pages of `browse.rs` are keyed by their visit, so a press on a button of one ends
  with that page.
- `playing.rs` has the one sign that says in every list, and on cards, what a song or the place
  it was started from does: it is starting, plays, is paused or couldn't start. `State::send`
  tells it what was pressed, so the ring is there in the next frame, and the edit's number
  (`QueueInfo::answered`) tells it when the controller's state is newer than the press. A
  sign's values are `Live`, so any number of rows draw it and none of them is built again
  while it moves. In the focused window the bars move at 15 frames a second. Losing focus
  eases them back to rest. A hidden window, a sign outside the viewport or reduced motion
  puts them at rest immediately. Resting bars ask for no frames.
- `song.rs` draws the song's page: the cover, the title and the words on the cover's own
  colours. `song/measure.rs` says where each part stands for a window, a look (cover, cover
  and words, words alone) and a text size. `song/ground.rs` makes the ground, an 80 by 50
  picture in a narrow band of lightness per theme, so that one set of inks can be read on
  every cover. At rest it is a finer opaque picture with a fixed noise, so that no bands show.
  The page opens as a circle of light from the bar's cover while the cover flies
  to its place over everything else. `scene.rs` holds the positions, and the poll paints the
  light and moves the rest without building a view. With reduced motion everything stands at
  one of its ends and only `scene.rs`'s `veil` dissolves. See
  [Motion](CONTRIBUTING.md#motion) for the shared speeds and how a movement turns.
- Home uses the bar's artist links and shortens the album title beside the year
  while at least 48 points remain. At rest, `home/band/edge.rs` draws the fade
  beside the cover once, with the song page's fixed noise before rounding.
  While covers change, the small field and gradient move together as before.
  Home and the song page share the release lookup
  in `controls/now_playing.rs`.
  It keeps the year and single status by album, and Home's portrait by artist, with one
  request in flight per kind. Only the song page asks for a missing album. A music video's song version
  never comes with its album. The songs that continue a queue name the one before them again,
  and `Player` takes its album from there. If that isn't on its way either, the page asks for
  the song by its id, once a session, and the answer goes into the queue
  (`Action::AlbumFound`). The line keeps its place in the meantime. A failed read is made again
  when the song or the page is back.
- Another song: `controls/cover.rs` slides its sleeve over the last one, in the bar and on the
  page, once its picture is there. Its `Names` say when the words and the colours may set
  off, which is later while someone skips along. `controls/flow.rs` is the one clock of the
  colours: it says whose they are and how far they have come, at `speed::LIGHT` or, in a
  crossfade, as long as the sound takes. The page and the bar only read it, so they change
  together. In `ui/light.rs`, `Change::between` blends the two colours directly in
  OKLab. `Change::PAGE` and `Change::BAR` control how the colour spreads from the cover.
- `lyrics/page/` lays out and moves the words on that page and knows nothing of the app.
  `plan.rs` works in listening time and `travel.rs` moves the viewport on the frame
  clock. [Follow the voice](CONTRIBUTING.md#motion) explains how the two meet.
  `lyrics/page/back.rs` is the way back to the line that is sung, once someone has read ahead.
  `lyrics/mount.rs` hands it the song, the clock and the inks. `lyrics/menu.rs` holds what can
  be done with the words, and `lyrics/immersive.rs` full screen and the page's keys.
  The language menu and More share the same row of tools. The language
  menu reads the requests already held by `lyrics/lookup.rs`.
  `parallel::pronunciation` matches a reading to timed words once. When
  the match is uncertain, the whole reading uses a single time span.
  `page/phrases.rs` chooses a shared break in two long rows. The voice
  and reading slide inside their own clips while the translation stays put.
  Scrolling restores all rows and leaves playback alone.
  On Windows, `crates/platform/src/windows/window/fullscreen.rs` intercepts the move to the
  restore size that Windows requests before maximising. It saves those bounds for
  Restore and lets a normal window go straight to its old size.
  `song/measure.rs` centres the timing strip on the bar's Play button where it fits.
  `lyrics/mount.rs` ends the scrollable words and their fade above the measured
  strip, including when its controls wrap or the page shows only two lines.
  A line of the page at rest is drawn from fixed values. It follows its `Live` values only while
  something moves, as Rune paints what follows one again in every frame.
  `song::words` is the one answer to whether the lines can be seen on that page. Tapping,
  translation, what wakes the player and the bar's button all ask it.
  `lyrics/view.rs`, `motion.rs` and `sweep.rs` draw the lines in the side panel.
  The page and side panel both use `lyrics::effects`. The side panel includes that
  result in its memo key so a change of contrast or renderer updates the current line.
  The side panel shares the page's listening-time plan and `Trips` but measures
  its own rows. `motion::track` reads the next words during layout. `poll_follow`
  wakes at departure and scrolls the whole list. The playback clock still picks
  the active line and drives its word mask. `sweep::Carets` measures the shaped
  row for both views. The clips change direction with the words.
  The page is a `RetainedRegion`. When a poll changes only its own lines (more of
  them near the edge, or the next one lit), Rune builds the page alone. Whatever
  the rest of the window reads has to go through a whole view.
  When the same song gets a new answer, `Wording` changes the keys of the
  corrected groups inside their existing targets. Timing alone keeps every key.
  When the lyrics close, `scene::Words` keeps the last page visible without input
  while its text fades. A reading or translation keeps its space until it fades too.
  On an explicit move between panel and page, `panel` hands the source line and
  its distance from the reading position to the same sheet in the other layout.
  The side panel follows the last sung line even after a blank cue or the end of
  the last verse puts its light out. With no end time, the page, strip and panel
  allow six seconds for that verse and another 800 ms before it goes dim.
  The page, Mini, the side tab and the desktop strip use `page::line_name` to name
  each timed line with its visible reading and translation, in that order.
  During a line change the side tab keeps its last layout, even if an answer
  arrives with the cue. `Follow::version` uses the latest readings and translations
  when the glide ends, or after one second if the cues keep coming. Only the side
  tab waits. At rest it keeps the sung words or the line being read in place.
  As on the page, the other lines move from their old positions while new text
  fades in. Reduced motion keeps only the fade.
  `lyrics/lookup.rs` asks for the words. For LRCLIB's line-timed LRC and YouTube Music's
  timed lines, `crates/lyrics/src/parallel.rs` checks for Japanese or Korean readings
  in Latin letters. Four different pairs must
  share their respective timestamps before any offset. LRC allows a thousandth rounded
  to a hundredth when the two stamps use those precisions. Plain lyrics stay intact.
  Unison and LRCLIB's word-timed Lyricsfile keep all their lines.
  Playback times can coincide after an offset or an early first word. Readings from
  a line-timed source still carry over when the whole sequence of sung lines matches.
  Each reading must fit the whole line. Japanese needs two matched kana sounds in
  runs or at fixed edges. Korean requires every syllable to match. A reading stays
  with its sheet by line number. The player and Discord use that reading first,
  then one from the per-song cache. Only lines in other scripts still missing
  a reading go to Google Translate. Each line in a batch carries matching
  numbered tags. Unmatched lines alone are tried in smaller batches, up to
  eight requests per romanization lookup. A network error stops the lookup.
  Successful readings and confirmed blanks stay cached. Unresolved rows can
  be requested on the next visit. A 429 pauses both Google endpoints across
  songs for five minutes, or up to an hour if Retry-After asks for more seconds.
  Translate uses the sung lines, including any translations in the file. The two
  options have separate requests and cache answers by text. A change of translation
  language keeps the last translation while waiting. A failure clears it and offers
  Try again only if at least one translated line had words. Changing the app
  language dismisses that message. The reading stays. Words that show stay until
  better ones come (`Lyrics::stays`).
- `controls.rs` owns the player controls. The bar is in `controls/bar.rs`: a
  card that floats over the foot of the window. Its `Places` give every part a fixed place for
  the width of the window, and what has no place there is in More (`controls/more.rs`), in one
  order. `ground` alone decides what the card is made of. The page runs on under the card and
  fades there. `Class::foot` in `ui/size.rs` is the room the card takes, and a list ends with
  `ui::past_bar`, so that its last row clears the card and a dragged one scrolls it before it
  is under the card. The bar shows whole artist names up to the last one that fits,
  then an ellipsis. Each visible artist with a page gets a separate link with the
  full spoken name. The song menu also lists artists beyond the end of the line.
  Where a single link serves the whole credit, `controls::first_artist_page` skips
  names without a catalogue page.
  `controls/words.rs` picks the words after the artist that say what is
  wrong or set, and why a control is dimmed. `controls/beside.rs` gives them their places: the
  artist is cut first, then the last words go to More. The words move when one comes or
  goes. From 800 points up, Like and Lyrics stand just outside Shuffle and Repeat,
  equally far from Play. The song target ends before the heart. In a narrow bar
  Like is in More and Lyrics stands beside More.
  The times stand beside the song's line, each with the room of the song's
  length, so the line stays where it is while the song runs.
  What the app says by itself is one card on the bar's upper edge (`messages.rs`): what it is
  about, what happened to that, and up to three covers that are held already (`art::held`).
  `State::tell` takes a `Message`. A short one goes after 4 s, or 6 s with an action.
  One with an action takes the place of an earlier Undo, one without lets it come back
  (`Message::lasts`), so Ctrl+Z is for the newest or for none.
  The timer restarts when the pointer or focus leaves the card. Every card with
  an action has a Close button. On an update it does the same as Later.
  What takes a while keeps its place and its number moves
  (`Mark::Part`, `State::worked`). What failed stays until it is closed (`Message::failed`),
  and a short one may stand in for it. While the drawer of a narrow window is open the card
  stands in its layer, at the same place, so its buttons can be reached. After those come `preferences/recovery.rs` and
  `preferences/announcement.rs`, which are asked and not told. `messages/moves.rs` moves the
  card without a new view, and `messages/card.rs` measures and draws it. The text
  takes up to three lines, except in a recovery warning, which is never cut.
  The label and announcement keep the full sentence. When a message takes the
  place of one with a button, its own buttons (including Close) do nothing for
  0.6 seconds, by pointer, keyboard or screen reader, and stay guarded until the
  frame reaching that deadline has been shown, so a press meant for the last one
  is lost and not misused. Brief interruptions keep the original deadline. A press
  must begin and end on the same message. What has the keyboard's focus is kept
  above it, as it is above the bar (`wheel::clear_of_bar`).
  This also brings a control into view when a screen reader moves focus to it.
  An inline confirmation in Settings reveals its Cancel button when it opens.
  `controls/light.rs` paints the song's light on the card. A new song's colour flows out of its
  cover, and Shuffle sends one wave through it. Both only change the bytes of one small picture.
  On the song's page a second picture has the tones the page gives the bar. Another song's
  runs through it from the cover on the page, and the same wave goes over it. The page's own
  ground is not painted for the wave.
  `controls/visualizer.rs` draws the sound over the seek line on one live canvas at up to 30 fps.
  In full screen `controls/visualizer/reflection.rs` moves that canvas's drawing under the
  cover as the controls leave. It widens without lyrics and mirrors the sound under words
  alone. The lower ends of the bars hold the peaks. A radial gradient carries the cover's
  light. In silence the bar keeps a faint line. The full-screen drawing fades out and gives
  up its frame wake until the playback clock finds sound again. Pausing lets the drawing
  sink and removes the tap. A covered window stops listening at once.
  `controls/order.rs` draws Shuffle and Repeat, which have the song's colour while they are on.
  `controls/volume.rs` draws the volume's capsule, which opens out of its button and stands on
  the bar, and `controls/volume/hand.rs` decides when it opens and what the button, the wheel and the
  keys do. `ui/parts/opening.rs` is the movement of what opens out of a button: the volume, Up
  next and every menu of the bar, of a song and of a card. What Up next holds rides with the
  corner that leads, and its `Parts` show names and what ends a row once there is room for
  them. A menu lies in its last place from its first frame to its last. Menus, dropdowns and
  what `frosted/soft.rs` opens from a button share a rounded mask (`ui/parts/rows.rs`) that cuts the paint at the edge of the moving
  ground. The rows follow its width in both directions. Once it settles the mask and its
  separate layer go away. Focus, presses and scrolling work across the whole list from the
  start, even where the edge has yet to reach. The ground takes no presses:
  beside what the menu will be they close it. Closing goes the same way back, with the last build
  of the menu under another name, since Rune gives the focus back once the menu itself has gone.
  When a menu moves to another anchor, `menu::keep_row` restores the focused command
  by key inside that menu. If it is gone, focus stays on the menu, outside the Tab
  and arrow order. Enter does nothing until the person chooses another row.
  Song, card and bar menus handle zoom keys inside the modal. Each passes the same
  transaction to `appearance::zoom_key` so it can read the key before Shift changes
  its character. A change of zoom closes the menu and stops speaker discovery if
  Play on was open.
  Nobody can press that one, and opened again it turns round. A new menu takes a press
  at once. The playlist picker and the playlists beside a song menu keep each row
  in place until closed. The picker centres on the playlists known when it opens,
  even if a refresh arrives before the first frame. A refresh can append rows.
  A missing or unowned playlist stays disabled in its slot. The opening list
  leaves room below for recovery buttons. Only a window resize can change its
  height, so a reply never scrolls it. Focus follows the playlist ID, and a
  press checks ownership by ID before writing.
  The rest of the double click that opened or changed the menu never picks an
  entry (`pop::Entry`). For that `pop::watch` at the root
  counts the presses as they go down, also over a menu, and `Pop` notes by itself which run of
  them brought what it shows (`pop::Presses`). The movement only sets live values, so no view
  is built on the way. `ui/parts/pop.rs` keeps the state of one menu: what it grew out of, its
  size, and the size it had when another list took its place. `pop::beside` moves one that
  would cover its button next to it. A list opens with its chosen entry in view and focused, and
  that stays so wherever a new list of devices puts it, until somebody scrolls, presses or uses a key
  (`menu::at_chosen` and `menu::Held`). Every menu gets it from `motion::pop`. No panel and no dialog goes above `chrome::BELOW`, since
  the window's own buttons take every press there. A button that only shows with the pointer
  goes through `parts::revealed`, which keeps it in view while it has the focus from a press.
  Each change of the volume by the window has a number, which every later `PlayerState` has
  too (`volume_asked`). One with an older number leaves the shown level as it is.
  `lyrics.rs` coordinates lyrics across views. `account.rs`, `preferences.rs`, `rooms.rs` and `stats.rs` own their pages.
  `account/page.rs` and `account/menu.rs` draw what they are told and send an `Act` with the
  revision it was made on. `account/live.rs` signs in and out, and `account/preview.rs` shows
  the same steps in the probe, which has no account. Google's page has a window of its own
  (`account/live/frame.rs`): its address comes only from WebView2, and closing it by hand lets
  the page read the session first. The question before a sign-out stands over any page, and
  `State::asking` is true while it or the one before closing does.
  The existing account switcher supplies each identity's Music Premium badge
  (`accountItem.unlimitedStatus`, read by `ytm::convert::accounts`). A complete row
  without a badge means free. A partial reply, an unknown plan or an offline start
  keeps the last answer in `premium.json` in the identity's Library cache, bound
  to the same login fingerprint as the folder lookup. Only the quality preference
  travels in settings exports. When Premium is unavailable, the setting shows High
  and keeps the saved Premium choice. Older versions read that choice as High.
  Settings are listed once, in `preferences/table.rs`, with the section, the words people search
  for and the setting each hangs under. The page, its search, the suggestions in the music search
  and the tests go through that list. What a setting needs is checked there too, by
  `table::usable`, when its row is drawn and again when it is pressed. `preferences/rows.rs` says
  what each row holds, and which of its controls takes the focus of somebody who was sent there,
  `preferences/page.rs` lays them out in one or two parts, and `preferences/frame.rs` has what
  stands still around them. A title with a longer explanation uses `ui/parts/info.rs`.
  Its button wraps with the last word. The title and description anchor a scrolling
  dialog in the popup layer. Dismissal returns focus to the button. Settings uses the same top
  row and sheet as the other pages.
  Its field and the music search share `search/view.rs` and keep separate edits and shortcuts.
  The title and form align with the field when the sections are beside them,
  or with Back when it comes before the field. With at least 800 points
  available, the sections can take the sidebar's place and use its navigation rows. With
  the list hidden, the title stays in reach and opens the sections. `ui/tint.rs` checks the
  list's contrast and colours the edge of a search result from the theme or the cover.
  `ui.rs` and `ui/` supply the shared controls, fonts, icons and colours.
  A new or rebuilt view takes its values from four files. `ui/tokens.rs` has the spacing,
  heights, corners, type and focus ring. `ui/look.rs` has the colours by their use
  (`State::look`), made from the `Theme` of `ui/theme.rs` and moved until they can be read,
  and the edge and shadow of every raised surface (`Depth`: `low`, `lift`, `pop`, `front`, `held`).
  `ui/light.rs` turns a cover into the song's light, with the lightness of the theme and
  the hue of the record. When the whole cover is grey, everything lit by it
  (`light::bar`: the bar, Up next, the band on Home, the song page, Mini, the desktop
  lyrics, the foot of Quick search) keeps the hue of a custom theme's ground.
  `ui/size.rs` has what changes with the width of the window.
  `ui/parts.rs` and `ui/parts/` have the shared parts of the new design, each drawn once from
  those files: buttons, sliders, menus, notices, rows, cards and covers. The player bar is
  made from them. The probe's gallery (`probe/gallery.rs`) shows each of them alone.
  Rune fades the tips in and out and skips the wait between neighbouring buttons.
  It has one tip style per window. Over the bar and Up next, `Look::tip` borrows the
  song's hue for the tip, time stamp and volume surface, preserving text contrast.
  `ui/parts/cover.rs` draws a light rim inside dark discs on artwork. The veil
  follows the same hover group as the buttons, including keyboard focus.
  A button that shades the whole picture needs no separate rim.
  `ui/parts/dropdown.rs` draws every choice that opens a list, from Settings to
  sign-in. A choice among the commands of a menu is a `menu::item`, which marks the chosen
  row the same way (`dropdown::badge`).
  An answer can have a second line or a hint at the end. `Can::No` replaces
  the hint with the reason, keeps keyboard focus and omits the press handler.
  The page keeps the control and its focus target. What opens (`Sheet`) is laid out once,
  at its final size, anchored to the button's layout so its press animation cannot move the list.
  While it opens and closes, `Flight::paint`
  moves the edge, the selected name and the ground under it between the button and the
  chosen row, and shows each row as the edge passes it. Row backgrounds and the search
  field follow the moving edge without rewrapping the text. A sheet can hold more than answers
  and have several pages (the headphones in Settings > Sound), which change in the same
  place. Dropdowns and menus share `pop::Presses` to recognise the opening double click
  across controls. A second press there closes the dropdown. Moving to another answer
  starts a new press. The closing picture takes no input, and the place of an answer that was clicked
  takes the second press of a double click.
  `ui/parts/dialog.rs` sets the frame, heading, artwork and actions for questions. In a low
  window what a question says scrolls (`dialog::question`). Its answers stay in view, and so
  does what has the focus.
  `playlists/sheet.rs` animates the form for new playlists, edits, copies and Save
  Up next. The modal owns the keyboard and restores the previous focus. The sidebar,
  Library, playlist pages and picker share names and ownership by playlist ID.
  `playlists/editor.rs` reads a fresh editable header on opening and before saving.
  Only a Delete command for that ID proves ownership. The editor uses the full
  description in the edit form. A changed header stops the save and keeps the draft.
  `PlaylistChange` carries only changed text. An edit is sent once, then read back
  even if the answer was lost. **Check details** never repeats the write.
  Only a confirmed name-only change offers Undo. Undo and Delete check the current
  name and ownership, allowing the exact previous name during local rename lag.
  A first read may be too early for a newly created playlist. Check details lets
  the listener read again without losing the creation record. A change of login
  invalidates the question and its replies. Closing a Delete question cancels its
  check and frees the playlist immediately. Each edit retires the previous notice
  for that ID. A retry of a failed Undo or Delete reopens the question.
  Later playlist pages join the queue by play request and playlist ID, even if the
  title has changed since the first page. `Saves::mend_source` uses the same rule as
  playlist pages for play requests, later pages and player snapshots. A local rename
  takes precedence for 60 seconds. A deletion stays in effect for the session.
  Both changes send `Action::PlaylistChanged` to the controller. If the queue came
  from that playlist, the controller updates its name or clears the name and page, then
  saves the whole session without changing the tracks.
  Cancelling Add to playlist keeps the songs selected and returns focus to their Add button.
  Retrying a failed add reopens the picker with the songs still missing, in order.
  Its heading gives the count and first title. Only choosing a destination can
  send the songs, after the usual login, ownership and membership checks.
  A delayed creation leaves a newer form alone and offers Open on its message.
  A question over the window takes its place and gives it back, one fading into the other.
  `playlists/copy.rs` reads the source while the form is open. If the count differs
  from the rows read, including unavailable songs, it offers another read. The same
  discrepancy twice lets the person copy the available songs. The page limit still
  gives a partial copy. A missing shelf counts as a cut page, an empty shelf as zero
  songs. Copies and New playlist with selected songs use `playlist_write` in the
  controller. Creation takes at most 1,000 songs and stops before the first duplicate.
  Appends take up to 500 each. Empty playlists need only the create request.
  An import needs at least one song. `dialog::import_wait` checks this for both
  the Create button and Enter before the form closes.
  `imports.rs` is the Import page. `playlist_import` in the controller reads the
  file, searches with the signed-out client one song at a time (`search.rs`, `PACE` apart, a
  pause of `REST` when the service asks for fewer, and waits without giving a song up while
  there is no connection) and keeps every import with its answers in
  `state.rs`. Choosing a match or leaving a song out answers the other open copies
  of that file line in the playlist. The page saves all those rows together and
  opens the next unanswered question. One import searches at a time.
  `matching::first` uses the same judge as automatic matching, then rules out
  version markers and conflicting lengths. Its result is derived on arrival
  and on the disk thread at reload. Only unsent checks take part in the two
  first-match actions. `imports/page/first.rs` saves one playlist record per
  press and holds one `FirstChoice` for Undo. Each manual answer removes the
  places it touched. Leaving the playlist or opening Create clears Undo.
  Imports and copies share `playlist_write`.
  Only the ID in the create reply identifies the playlist. Without a reply the app
  waits for the person to decide whether to make another one, also in New playlist.
  Each song is unsent, pending or sent. The writer checks permission before and after
  saving each pending batch (`Account::keep`). A refusal releases the songs. If the
  reply is lost, the batch stays pending until the person chooses **Add the rest**.
  That reads the playlist first and stops for a change in visibility. Pending songs
  become sent but unconfirmed. The writer continues with unsent songs in file order.
  Only the last read in a series can authorize a write or settle the count.
  An explicit denial releases the batch even if session renewal or the account
  check fails. A signed-out account still gets sign-in advice.
  At the final count, `Listed::confirm` reserves one occurrence of each previously
  confirmed song, then matches remaining IDs one for one, regardless of order.
  Earlier confirmations prevent repeat writes even after a removal elsewhere.
  Only newly confirmed songs get fresh marks in **Add to playlist**.
  A song under a different ID or without one counts towards `Writing::measured`
  but leaves its file row unconfirmed. Only choosing that row again makes it
  eligible for **Add the rest**. If the read fails, `write::look` can repeat it
  without writing to the account.
  `playlists::confirmed` puts acknowledged playlists into the sidebar and picker,
  even if the count cannot find them. A local deletion takes precedence
  over a late count. Later checks and additions can restore a missing row without
  registering a new creation. Only a read before resuming or a check the person
  requested can report the playlist missing and end the import's link. A count
  after writing and a background check both preserve the link and delivery record.
  **Delete…** on the initial copy or import success message
  opens the sidebar's confirmation for the current name and ID. Only confirmation
  sends the delete request. A confirmed rename or its undo saves the new
  name in the import linked to that account and playlist ID.
  After a successful local deletion, `imports::deleted` drops any operation
  for that playlist, clears its ID and delivery states and saves the answers.
  `Wish::deleted` excludes it from **Do the same** until an explicit new creation.
  An answer that is listened to has a voice of its own (`controller/aside.rs`)
  while the player is paused, so it reaches no history, stats or scrobbler; the bar shows it
  through `controls/bar/aside.rs`. `imports/guide.rs` has the steps for each service and every
  address that they open, in one table; look at them again before a larger release. Which
  service a pasted link is of is said by `link/elsewhere.rs` in the controller, offline.
  `playlists/marks.rs` asks which playlists have the songs of **Add to playlist** and
  decides what a press on one of them does, apart from the view that shows them. The service
  takes one song a question and tells of a write 10 to 25 s late, so for a minute what was done
  here counts over its answer. It knows a music video by the id that was put in, not by that of
  the song the account lists instead, so a page that the app read lately counts too. In doubt
  there is no mark: a wrong one keeps a song out.
  `menus/aside.rs` is the small menu of playlists beside a song's menu. It decides when the
  pointer rests on **Add to playlist**, and keeps the menu while the pointer is on the way to it:
  within the wedge from where it left the row to the two near corners. Both menus are one modal
  without a size of its own, so whatever lies outside the two is outside. The song comes from the
  menu, not from the list behind it. A song's menu keeps its playlist and entry IDs or its
  queue entry ID. Removal follows that entry through a reorder and uses the same edit and
  Undo as the selection bar. `Home::own_playlists` puts the playlists in order: added to
  last (`home::filled`), played last, pinned, then as the library has them.
  `ui/parts/glide.rs` lets rows and cards go to their new places when their order changes.
  `frosted.rs` gives the player bar frosted glass, and one blur more to a menu that is open for
  a moment. Up next, a dialog, the drawer and the search's list take the glass from the bar,
  which turns solid in the same colour first. So the window blurs at most twice, and a third
  time only while one menu goes and another comes. `frosted/table.rs` says for every surface
  how much of the page comes through, and holds the test that small text can be read on it.
  `frosted/soft.rs` brings what comes over the page for a moment and takes it away, solid or
  glass. A menu or list is in place from the start. Its background grows from the button
  or row that opened it. In a scrolling menu or sheet, Enter can take the opening
  selection from its first frame. If a row has scrolled out of view, the first
  key that would act on it brings it back into view with focus. The same guard
  in `ui/parts/menu.rs` covers short and virtual lists in the sidebar and the
  drawer. In a page's own list and in Up next it centres the row in the part
  clear of the player bar. A menu of the page opens over the bar. If the drawn
  list or bar disagrees with layout, all three positions come from layout.
  Moving the picked songs of a playlist acts at once and shows where they went. A virtual slot can scroll into view even when the button inside
  it is gone. The button then takes focus by name. A screen reader can still
  activate a row by name.
  `ui/parts/pop.rs` resizes the same surface when a list replaces a menu. A dialog rises
  and fades in. On the way out a picture stays until the blur has faded. One live value
  moves the surface and its blur together, so a view is needed only at either end.
  Two dialogs can share a layer, so a surface is known by its layer
  and its own key. The surface itself has that opacity: glass in a layer that fades
  shows the page sharp through it. What moves in which way is named in `motion::Glides`. A
  hidden window draws no more views and shows its last picture first when it is back, so
  `shell/leaving.rs` hides it only after the question about closing has gone.
  `ui/motion.rs` turns off the fades Rune adds by default and names the few that stay.
  Its `Motion` moves the scene and the sidebar. The poll sets the Rune `Live` values
  made with `Followers` as described in [Motion](CONTRIBUTING.md#motion). It
  also raises a new page, which waits while a mouse button is down. Movement, notices and
  colour fades run on the window's frame clock, playback positions on real time.
- `launch.rs` attaches native integrations, the mini player and desktop lyrics once Rune
  supplies a window handle. A Wayland window recreated after hiding gets a fresh handle.
  `desktop/live.rs` connects the window to the tray, media controls, hotkeys and session
  events. `placement.rs` handles window size and position.
- `renderer/desktop.rs` runs Rune's event loop and sees each event first. When the graphics
  device is lost, `renderer/loss.rs` closes the mini player, the desktop lyrics and Quick
  search in that turn, since a window that keeps the lost device can stop Windows from giving
  a new one. The main window takes a new device and the first two come back where they were.
  If the card is gone, the processor draws all of them until it is back. A main window made
  for the card closes and opens again for that. Rune can still make a device on the system's
  software adapter on its way, for instance if the card refuses a window. Windows' own can
  crash, so the next check, before any other event, leaves it for the processor. It stays
  only if the processor can't open the window twice. The card is tried once more after 30
  seconds, at most three times in a run. That waits while Quick search is open or something is
  dragged, and doesn't happen if the processor is chosen. The small windows follow only when
  the main window stands on the card. They come back after three losses in five minutes, not
  after a fourth. A removal can count twice there, if the card then refuses a small window. No
  setting is changed; a place that someone has just given the lyrics is still saved. On
  Windows a start without a card takes the same way, as soon as Rune has found none. It counts
  as one loss and uses one of the three tries.
- On Windows, Windows itself animates the main window as it opens and as it returns from the
  tray (`windows/window/opening.rs`). It animates neither a cloaked window nor the second
  show of one, and Rune shows its windows cloaked. So the cloak is lifted as the first show
  begins, a maximised start is maximised while still hidden, and the tray brings the window
  back minimised for one refresh before Rune restores it.
- On Windows `appearance/live.rs` asks for the background and `renderer/switch.rs` gives it to
  the open window. The first Mica of a run makes that window see-through: its surface on the
  card is made anew with alpha, and the old picture stays until the first new one is drawn.
  Only a window that never had the processor's picture under it, such as one first opened
  hidden, is replaced by a new one. It stays while that one is on its way to its first
  picture, two seconds at most: not once the new one is minimised, hidden or closed. A close
  that reaches the old one goes to the new one (`switch::end_overlap`). Back to
  Solid, the page's own ground is on screen before Windows takes the material away. Each
  change writes how long it took to the log.

## How the app closes

Rune hides the windows, runs `State::on_quit`, then `transport::last`, and ends the process
without dropping anything. `on_quit` hands over what only the window holds: an import, the
volume, the desktop lyrics' place and the window's place. Windows also calls it to ask
whether it may shut down, and may call that off, so it stops nothing. `transport::last` runs
only when the process ends. It has the controller quit in its own order (leave the room, the
last play, the session, the queued writes) for at most 12 seconds, then waits for writes and
the log. Ctrl+C and a desktop's Quit reach the controller first: it asks the window to quit
(`UiEvent::Quit`) and goes on for up to 3 seconds, so the window's changes still arrive. `Drop for State` does the same when Rune returns with an error. A second launch in
that time gets no answer, waits for the first to end and starts.

## How a click becomes sound

Here is what happens when you click a song row, from the page to the speakers.

### 1. The page sends an action

Double-click a song in History or click its cover. The shared row in
`apps/featherplay/src/browse/rows.rs` distinguishes those gestures. Clicking the
current song's cover toggles playback.
To start a new queue, `home/view.rs` checks the list generation and calls
`State::edit_queue` with `QueueAction::PlayFrom`.
The edit carries the list, starting row and where it came from. The window checks that
the catalogue still accepts the source and sends `Action::QueueFrom` with that source
and the displayed Up next snapshot. `State::send` applies the room's rules first.
`Transport` passes the action to the controller on an unbounded tokio channel.

The controller can resolve upcoming songs ahead of playback
(`crates/controller/src/controller/streams.rs`). A stream is loaded, preloaded, joined on,
saved or restored only while the client that issued its URL is on (`YtDlpResolver::usable`).
When the resolver turns a client off (its `health_epoch` goes up, looked at after each
refusal, as each resolve ends, and before a kept stream is used), the controller drops every
stream that client issued: resolved ahead, saved in `streams.json` (written again at once),
and the player's kept-aside ones, the next track's preload with its gapless join, the spare
and the parked one (`Input::StreamsDropped`). The current track plays on, and its stream
goes once another is loaded. A resolve started before that which answers with such a URL is
asked again; one stopped meanwhile is dropped. Each resolve carries a number, so the answer
of one stopped before can't pass for a later resolve of the same song. The queue's next
tracks are then resolved again ahead, the next one first.

### 2. The controller turns it into player inputs

The controller (`crates/controller/src/controller.rs`) runs one loop (`Controller::run`). It
waits on a timer tick (while playing or loading: every 250 ms, or once a second in the
middle of a song, where nothing follows the position: `Player::next_tick`,
`Controller::next_tick`), the background results (`Msg`), the integrations' commands
(`UiCommand`), the window's actions (`Action`), the sleep timer's next wake
(`crates/controller/src/controller/sleep.rs`) while it runs, and a held playlist removal's
cap of 30 s (`crates/controller/src/controller/playlist_tools.rs`). Whatever comes in between
two slow ticks first brings the position up to date (`Controller::catch_up`). The controller
checks
the source again. An edit names its songs by their entries in the queue (`EntryId` in
`crates/core/src/queue.rs`, new for every song that is added, the same through moves, shuffles
and song changes), so it does nothing to one that is gone, and **Clear** also checks that the
queue is the one the window saw. Each edit has a number, and the next state says which is the
last one that is through (`QueueInfo::answered`), also when it changed nothing or was refused.
Chapter sleep uses verified cues from the last eight episode pages on this account.
The controller checks the queue entry, follows the existing playback ticks and reselects
the next boundary on a manual seek. With no later cue it arms the normal episode end.
When a playlist page starts a queue, it sends the playlist entry IDs in play order with
each batch of songs. The controller pairs them with the consecutive queue keys assigned
before shuffle (`PlaylistRows`). A row on that page can then tell two copies of a song
apart even after a move. This association lives only in memory.
`QueueAction::PlayFrom` becomes `Input::PlayTracks` in
`crates/controller/src/controller/queue.rs` for the state machine in
`crates/core/src/player.rs`.

The player is pure logic, with no I/O. It answers each input with a list of `Effect`s:
`Resolve`, `Load`, `Play`, `Crossfade`, `Scrobble`, `StateChanged` and others. The
controller carries each one out (`Controller::effect`). Results come back as new inputs, so
only the controller loop ever touches the player.

### 3. The resolver chain finds a stream URL

With **Premium** selected and last known for the current identity, the native
signed-in web player runs first. The first song of a run relies on the answer of
the run before. If YouTube's own answer changes the quality before the first Play,
that song is prepared again. One player answer supplies 774 (Opus), 141
(AAC) or, if neither is available, ungated 251 (High Opus), in that order.
A media 403 on 774 requests 141 once more as the account. A refusal of 141
or 251 sends the song to the ordinary clients. A refused account 251 also
rules out another account request for that song. A gated answer or failed
Premium lookup goes to the High chain below. A rate limit stops there.
The same answer can still supply AAC after the ordinary clients fail. The resolver
remembers refused formats per song for 30 minutes or until the route or
quality changes. These two format changes leave the usual expiry retries
available and resume from the playhead or seek target.

The controller saves the effective quality with anonymous streams. Signed
streams stay in memory for the active identity only. The actual format stays
with each song. Changing accounts or channels retires signed streams and
supersedes pending lookups. A quality change drops all prepared tracks.
The playing voice can finish. Sound path reads the loaded format and bitrate, including a
fallback. Now playing uses the same reading in the title’s tooltip and
accessible description. Premium prepares the queue and skips stream lookups
for page and hover hints.

Windows lets a sound device sleep after a few idle seconds, and the next play waits
for it. `Action::WakeOutput` starts it early with three seconds of silence (`AWAKE`): when
the window opens, and while paused when the pointer rests on a song or reaches Play. Each
new pointing starts the three seconds over. It does nothing while the engine finds out
whether a lost output was unplugged.

`Effect::Resolve(id)` starts a resolve on tokio (`spawn_resolve` in
`crates/controller/src/controller/streams.rs`). It calls `YtDlpResolver`
(`crates/streams/src/ytdlp.rs`), whose order of steps is in `crates/streams/src/chain.rs`
(`Chain::run`):

1. **The native step** (`crates/streams/src/native.rs`), one InnerTube request per client
   made from Rust. The clients are data (`crates/streams/src/native/clients.rs`: name,
   version, user agent, device fields, which timestamp, what ads mean), asked in
   `clients::ORDER` while each is on. The visionOS client goes first. Only its bare
   `UNPLAYABLE: This video is not available` answer, common for songs made for kids,
   adds `IOS_PRODUCER` (client 92). It offers AAC 140 at both Standard and High. Both
   clients give direct URLs without an ad gate. If neither plays, the TV client
   (`TVHTML5`, as yt-dlp's `tv_samsung`) usually waits for ads before the song.
   The embedded player comes last (`WEB_EMBEDDED_PLAYER`, SABR only
   since 2026-12-14, so off most of the time). The TV and embedded clients' URLs need
   YouTube's `n` and `sig` challenges solved. They're solved in QuickJS, a JavaScript engine built into
   the exe (`crates/streams/src/js.rs`), with yt-dlp's EJS solver scripts. Each new
   YouTube player is preprocessed once, in a short-lived child process of featherplay
   itself (`--preprocess-player`), and cached by version and variant
   (`players/{id}-{variant}.js`, as yt-dlp keys it, in `crates/streams/src/native/players.rs`).
   The variant is the one the embed page's script names: `main`, or `tcl`, whose
   `signatureTimestamp` is the 8-digit form ending in `001`. A client that must send the
   8-digit form takes the `tcl` variant of the page's player (`PlayerKey::with_sts_001`),
   installed in the background the first time, and is skipped until it is. A new player is
   made in the background while an older one answers; with no player of the page's variant
   at all (a first start, a variant switch), visionOS answers at once and only a client that
   needs the player waits for that one install (`Inner::player_for`). Resolves at once with
   the same player share one loaded copy of it (12 MB), which answers the player's own
   challenges first. A player install that fails is tried once per resolve, not again for
   the next client that needs it, and an installed player is written back to the kept page.
   A player that keeps failing to download or preprocess transiently backs off for that
   player key for 5 minutes after three failures in a row (leaving visionOS, which needs
   no player, and yt-dlp unaffected), and resets on success or a route change.
   A song blocked in this country or still being processed (`SONG_REFUSALS`) ends the
   resolve here: yt-dlp gets the same answer.
   An age check from any client ends the step at once; a bot check from any client is its
   answer when none gives a stream. The step itself goes off for 5 minutes only after three
   embed pages in a row couldn't be fetched; what each client answers is that client's
   health (below).
2. **yt-dlp with the embedded client**, if step 1 failed on our side, unless the embedded
   client's URLs are off or its answers are SABR only.
3. **yt-dlp's default clients**, with no `--extractor-args`, so they follow yt-dlp's own
   updates. A URL from a client whose URLs are off (or on probation) is read past its first
   MiB once its ad gate has passed, and handed over if that plays: step 1 gave nothing, so
   it's the route left, never thrown away unread. That URL alone is handed over (until it
   expires or is refused); the client's other URLs stay off. If the step fails in a way a newer yt-dlp
   might fix (that check refused included), it runs `yt-dlp -U` and tries once more; a
   `yt-dlp -U` that failed (GitHub out of reach) isn't run again for an hour.

**Client health** (`crates/streams/src/health.rs`) is kept per client, by the name a URL's
`c=` carries, and keeps two things apart: the client's **answers** to the native step, and
its **URLs**, whichever step gave them. Failing answers only stop the native step asking it
(yt-dlp asks the same client with its own version, player and visitor, so a broken native TV
request doesn't block yt-dlp's TV URLs): answers without a stream three times in a row turn
them off for 5 minutes, and answers without a URL (SABR only) for three songs in a row for 6
hours, kept in `{cache}/resolver/health.json` across restarts. A request that got no answer
is the connection's doing and counts for nothing. Refused URLs turn the client's URLs off
(none handed over, and the native step doesn't ask it): a URL refused at its first byte
leaves the client on with its next URL checked, and a second refusal turns its URLs off. A
URL refused past its first byte (served only so far) drops the visitor that got it, whose
other URLs aren't handed out any more, and puts the client on probation: its next URL is
read 4 KiB past the first MiB before it's handed over (`ytdlp::far_check`). Only such a
read of a native URL that plays ends the probation: a song too short to read past its first
MiB says nothing of the client, and yt-dlp's URLs share the `c=` of native clients (TV) while
asking with their own version and visitor. A refused check or a second such refusal within
30 minutes turns its URLs off for 30 minutes; a
refusal of a URL from a visitor dropped already counts for nothing. A check of a gated URL
is told to the health once, after its recheck. A client whose time off ends comes back on
probation, and after a time off for refused URLs one refused check turns them off again for
30 minutes. The signed-in account's client (`WEB_REMIX`) has no shared health record.
Each time a client goes off or a visitor is dropped,
`YtDlpResolver::health_epoch` goes up, and the controller drops the streams `usable` turns
down (see above). `health.json` is read leniently (a bad entry is skipped, a file over 64 KiB
ignored) and written as the other saves are, through a temporary file of its own.

The ordinary chain starts anonymously. A song refused for its age check ("Sign in to
confirm your age", "this content is age-restricted") is asked once more as the signed-in
account, natively: the music web player's `player` request, made by the ytm crate's
`YtMusic::stream_player` with the session's auth (the controller hands it to the resolver:
`signed_player` in `crates/controller/src/controller/startup.rs`), its challenges solved as
the embedded client's are. That answer ends the resolve, and the song is asked so at once
for a while. Signed out, or with an account that isn't age-verified, the resolve fails at
once (`ResolveError::AgeRestricted`) and a toast says why. The same signed-in native step
also runs when an anonymous lookup hits YouTube's bot check ("Sign in to confirm you're not a
bot", `bot_check_step`): once it succeeds, the chain remembers the bot-checked route for 30
minutes and skips anonymous lookups until that window ends or `Chain::route_changed()` clears
it (when the proxy or DoH setting changes). Signed out, or if the signed-in lookup is still
blocked, `ResolveError::BotCheck` stops playback with a notice instead of skipping through the
queue. yt-dlp never gets the cookies. A signed-in lookup that gets no answer (sleep and
resume, Wi-Fi dropping) is `ResolveError::Network`. The controller asks again for the
song the player waits on after 2, 8 and 30 s (`NETWORK_RETRIES` in `controller/streams.rs`),
never keeps it as unavailable, and then stops on it (`FailKind::Network`). Rate limits
from the native request, yt-dlp or the audio server stop immediately until Play.

A final anonymous refusal at High or Standard gives the signed-in account one
try per song and identity in the session (`Chain::last_try`). Only the player's
request for the current or next song qualifies. It sends the song ID even with
play history off, independently of reporting a play. Previews have no session
for this step. Hints defer it (`ResolveError::Deferred`) until the player takes
over. The chain records the attempt before sending it (`chain/turn.rs`), so two
last tries for a song never run at once. A route past a bot check asks with the
account directly and doesn't count here. A cancelled lookup, a dropped connection and a playable
answer give the turn back. Only a refusal, a rate limit or an unreadable answer
keeps it for the session. A song for
Premium members gets here after the first client's answer, without yt-dlp. The
request reads the status and body once, without the account reader's renewal
retry. A refusal keeps the anonymous message. A login or age check on the
account request is reported separately. A rate limit or unreadable answer is
reported once. If the anonymous clients refuse again, their answer stands.
Signing in clears earlier refusal marks so the queue can try those songs with
the account.

At Premium a queue hint can already have an account answer. When the ordinary
clients also refuse a song, the hint uses that answer without waiting for the
player. Only a final `Unavailable` enters the controller's five-minute cache.
Next, Previous and automatic playback use it as well as preloads. Choosing a
song or retrying it asks again. A guest follows the host and can still look
for another copy. Network failures, rate limits and login checks stay out of
this cache.

After a network stop during playback, `controller/recovery.rs` waits up to two minutes
for one system notice of Internet access (Windows NetworkInformation or NetworkManager
on Linux). It drops the old route's streams and tries the same entry once at its saved
position, without another set of timed retries. A pause, new choice or lost output
cancels the wait. The deadline covers the load and includes time spent asleep.

The chain also handles ad gates. A URL with ads before the song is refused until they could
have been skipped, so the chain waits that out, or races steps 1 and 2 when the player is
waiting. It remembers songs and clients that were refused, and skips them for a while. The
module docs in `chain.rs` give every rule.

yt-dlp and Deno (which yt-dlp needs) are downloaded on the first run. See
[Helpers](#the-helpers-yt-dlp-and-deno).

The answer is a `ResolvedStream` (`crates/streams/src/lib.rs`): the URL, the format (itag
774 or 251 Opus/WebM, 141 or 140 AAC/MP4, or 234 over HLS), its length, expiry and loudness. It returns to the
controller as `Msg::Resolved`, and on to the player as `Input::Resolved`. A video with
several audio tracks (its original voices and YouTube's dubs) has each format once per
track; every step takes the original's (`AdaptiveFormat::track_rank` natively,
`Quality::ytdlp_formats` for yt-dlp), even when a dub is listed first or is the default.

### 4. The download

The player answers with `Effect::Load` and then `Effect::Play`. The controller calls
`AudioEngine::load_track` (`crates/audio/src/engine.rs`), which sends a message to the engine
thread.

The engine makes a voice for the track (`crates/audio/src/voice.rs`). Its decoder thread
opens the stream (`crates/audio/src/media.rs`). An HTTP stream is fetched in 1 MiB `Range`
requests into a temp file in `{cache}/tmp`, readable while it downloads
(`crates/audio/src/download.rs`, with `crates/audio/src/http.rs`). A plain GET is throttled
to about twice real time, and range chunks aren't. A start already fetched into memory
(`crates/audio/src/head.rs`) is used without a request.

On a partial reply, the first byte must match the request and the total size,
if given, must agree with the stream. A full reply to a later request is usable
if its size matches. The download discards the repeated start before it writes
any bytes. A mismatched reply takes the same fresh-address path as a server error.

A request the server refuses (HTTP 403) ends the download, and the download says so at once
(`download::OnRefused`), before the decoder gets to the gap. The engine reports the URL and
the byte the refused request started at. Byte 0 means an expired URL or an ad gate not over
yet. A later byte means a URL the server serves only so far (visionOS URLs from byte 262144,
since 2026-12-14).

A visionOS or `IOS_PRODUCER` answer can also supply a finite HLS master URL. It travels with the file
through the stream cache and saved streams. Only a file refusal or the absence of a
usable file opens the playlist. A refusal still retires the visitor, so a new resolve
can ask for a fresh file. A refused preload is replaced with the playlist when available.

The decoder thread (`voice/song.rs`) keeps feeding the same voice from the file while
`voice/hls.rs` fetches the original audio track in group 234 and the piece at the
decoder's position. Playlist durations locate the piece and its ID3 clock locates the
samples. Symphonia reads the packed AAC. A rate change is converted to the voice's
original rate before the ring. Near the join the decoder looks for the last 20 ms of
the file within 100 ms of the clock to correct for encoder delay. If the overlap is
silent or ambiguous it trusts the clock. Unlike an MP4 file, packed AAC has no edit
list. At a clear onset the decoder can recognize one quiet packet of encoder delay.
The playlist end trims at most the padding in the last packet. The next compressed
piece loads while this one plays.
Seeking discards that request. The usual speed, mixer and output paths stay in use.
Live fragments and HLS share the restricted HTTP client, response limits and
cancellation. Tail and silence scans need a complete file and do not run on a playlist.

Sound path switches to 234 only after the playlist decoder has audio. A dropped
playlist request leaves the buffered file playing to the gap, then reports a
connection error. Without a playlist, or when both requests are refused, the
usual refusal handling applies.

- A preloaded voice, which doesn't play and so may never reach the gap, is dropped, and
  `PreloadRefused` is told at once, as for a prefetched start refused. The player's preload
  of it goes and the song is resolved again; refused again soon after, it's resolved only
  when it's reached (`Input::StreamRefusedAgain`), so a URL refused every time can't loop.
- The current track plays on to the gap. `RefusedAhead` comes first, and the controller
  resolves the song again meanwhile. `Refused` comes once the decoder reaches the gap (its
  ring plays out after). The player then loads the new stream at the playhead, which the
  engine keeps at a refused seek's position. If the song was heard and recovery fails,
  Play retries the same song at that position.

The controller tells the resolver (`YtDlpResolver::refused`) once per URL. A refusal that
comes after a skip counts for the track it belonged to and leaves the new one alone.

### 5. The decoder

`crates/audio/src/decoder.rs` decodes as soon as the first fragment is there, before the
download ends. AAC in MP4 uses symphonia. Opus in WebM uses the vendored `opus-decoder`
behind symphonia's decoder trait (`crates/audio/src/opus.rs`). The decoder thread stays
about 1.5 s ahead of playback and does all the blocking work, so the audio callback never
waits on the network. For files the decoder trims both ends: the codec's delay at the
start and the encoder's padding at the end are dropped (an MP4's edit list; a WebM's
pre-skip and its last block's `DiscardPadding`), so songs that join in the album join here.

**Live broadcasts.** `crates/core/src/live.rs` and `player/live.rs` keep confirmed live
stations (`Track::is_live()`, `PlayerState::live()`) apart from finite songs and radio
mixes. `crates/streams/src/native/request/live.rs` resolves an uncached signed-out
broadcast stream without falling through to a sidecar. `crates/audio/src/voice/live.rs`
and `live/aac.rs` decode AAC fragments directly into a bounded 12 s ring with no temp
file, range requests or seek; pausing disconnects the voice and Play starts at the live
edge. Stations stay out of `session.json`, scrobbles, listening stats and Listen together
rooms.

### 6. The sound chain

In order, from the decoded samples to the device:

1. **Skip silence** (`crates/audio/src/silence.rs`), on the decoder thread. It drops
   silent blocks before they reach the ring and tells the reader how much went, so the
   position stays in track time. A separate scan (`crates/audio/src/scan.rs`) finds the
   silences of the whole track for the seek bar's marks.
2. **The ring**, a lock-free buffer between the decoder thread and the audio thread
   (`voice.rs`). On Linux ALSA can ask for two 50 ms periods back to back as output
   starts. The decoder buffers 100 ms of playback before the mixer starts, allowing
   for speed and resampling, or the rest of the track if it's shorter.
3. **Speed** (`crates/audio/src/stretch.rs`) keeps the pitch by default. When songs follow
   the speed, `stretch/resample.rs` uses a windowed-sinc filter on the same source clock.
   The two modes share the 10 ms crossfade. Each voice knows if it plays an episode, so
   even in a crossfade the episode keeps its pitch. At 1.0x the samples pass through
   untouched. Only when the speed first leaves 1.0x does the engine thread make a
   stretcher for the voice and hand it over, as the audio thread never allocates
   (`VoiceShared::offer_stretch`).
4. **Per-voice gains** (`RingSource` in `voice.rs`): the song's level for "Match song
   volumes" (from the stream's loudness), the **crossfade** gain, and a short de-click ramp
   on pause, stop and skip.
5. **The mixer** (`crates/audio/src/mix.rs`) adds the current voice and any voice fading out,
   a block at a time; a voice that ends goes back to the engine thread to be dropped. A
   stereo song at another rate than the device's is brought to it here
   (`crates/audio/src/resample.rs`).
6. **The master bus** (`crates/audio/src/dsp/mod.rs`): **headphone correction**
   (`crates/audio/src/dsp/headphone.rs`, up to ten parametric filters and a peak-clamped
   preamp with a loudness-matched `Compare` mode, prepared off the audio thread and
   transferred through a wait-free seqlock, on local outputs only), the **equalizer**
   (`crates/audio/src/dsp/eq.rs`, `crates/audio/src/dsp/biquad.rs`), the **compressor**
   for "Even out loudness" (`crates/audio/src/dsp/compressor.rs`), the volume, and a safety
   **limiter** (`crates/audio/src/dsp/limiter.rs`) while any of the first three is on,
   then **Mono** and the left/right **balance** (in Settings,
   `Bus::stereo_step`), which only mix or lower the first two channels, gliding to a change
   over 256 frames; centred and not mono they leave the samples untouched. Every output has a
   bus, so the equalizer, compressor, balance and limiter reach Play on's speakers too. The optional visualizer tap takes mono
   samples from the mix into a ring of atomics (`crates/audio/src/scope.rs`). The
   `Scope` reader can turn those samples into frequency bands or a waveform.

Settings reach the audio thread as atomics. Nothing on that thread waits for a lock (a
gapless join only tries one), allocates or does I/O.

**Automatic crossfades.** When a song fades straight into a ready preload, the engine
checks the buffered opening in 10 ms blocks with the Skip silence detector, using a
lower threshold (−80 dBFS) to protect quiet introductions. It keeps
100 ms before the first block with sound and enough audio for startup. Only the first
read of the fade can pass that silence. The ring stays intact until then, and the
source clock and `AudioEvent::Skipped` follow the same path as a decoder skip.
Skip silence takes precedence. Manual skips already sent `FadeOut`, so there is no
current voice to fade from. Episodes and gapless joins keep their openings too.

**Gapless joins.** Once the album's next song is preloaded, the player names it
(`Effect::JoinNext`, `AudioEngine::join_next`). When the current voice runs out, its
`RingSource` goes on into the preloaded voice on the next sample, and the engine sends
`AudioEvent::Joined` instead of `Ended`; the player moves on without a `Load`. Without a
join (another album, shuffle, Repeat One, skip silence on, a preload not decoded yet) the
track ends and the next one loads as before, a few ms to one device buffer later.

### 7. The output device

`crates/audio/src/devices.rs` opens the device through cpal (WASAPI on Windows), with a
buffer of about 50 ms. The output thread joins Windows' "Pro Audio" scheduling class
(`featherplay_platform::thread`). When the output starts, the engine sends
`AudioEvent::Started`. The controller turns it into an input, the player emits
`TrackStarted`, and the log gets a "first sound … ms after the load" line that breaks the
wait down step by step.

If the output goes away (cpal says the device is gone or, on Windows, that the system default
changed under an output that follows it), `Engine::output_lost` in
`crates/audio/src/engine/thread.rs` reopens it: the same device if it's back, else the
default. It stays paused and sends `AudioEvent::DeviceLost`, which the player shows as a pause,
unless "Keep playing when the output device changes" is on and music was playing: then it plays
on from where it was. It also plays on when the output that reopened is the same named device:
only the stream failed and nothing moved to other speakers. Three outputs lost in quick
succession stop the retries.

On Linux, ALSA's PulseAudio plugin can report an I/O error while it waits for the server's
first timing reply. cpal keeps polling that stream. On a backend error before the first
buffer, the engine gives ALSA half a second to deliver it. A disconnect still counts at once.
The next Play after the engine gives up gets a fresh set of attempts.

The Output device list in Settings comes from
`featherplay_audio::output_devices`: each device's `id`, which the settings keep and
`set_device` takes, and its `name`, which the rows show. On Windows both are the endpoint's
name, as before. On Linux (`crates/audio/src/devices/linux.rs`), with a sound server
(PulseAudio, or PipeWire through pipewire-pulse) the list is the server's outputs: the sink
names are the ids, the descriptions the names ("Built-in Audio Analog Stereo"), read over the
server's socket by cpal's PulseAudio host (pure Rust, no libpulse). Without a server it is
ALSA's hardware outputs, one per card and device and name, the plugins and virtual PCMs left
out. A chosen sink plays through ALSA as System default does: through the PulseAudio plugin's
PCM with the sink as argument (`pulse:DEVICE="<sink>"`), else PipeWire's
(`pipewire:NODE="<node>"`), which cpal opens with the vendored change (`vendor/cpal`); with
neither plugin, through cpal's PulseAudio host. System default stays ALSA's `default` PCM. A
saved id that matches nothing (a device unplugged, or 0.11.0's ALSA names) opens the default.

In Settings > Sound, `preferences/headphones.rs` follows `UiEvent::Headphones`.
The controller selects the profile by the open stream’s stable `ActiveOutput::local_key()`,
including during fallback. A missing key or a network speaker leaves the control unavailable.
`headphones/picker.rs` puts the search, the saved model and its curves on the dropdown's
`Sheet`, and opens the embedded OPRA list on the blocking pool. A weak
reference to each opening discards late results. The window holds the list only
while the picker is open and sends the vendor, model and optional curve ID to the controller.
The single comparison switch sends `SetCompare`. Strength and comparison leave the
user’s five bands alone. `headphones/path.rs` pairs `WatchSoundPath(true)` with
`WatchSoundPath(false)` and a cancellable 750 ms wake. Every snapshot consumes the
limiter peak for that interval. Closing the panel or hiding the window stops both.
`State::drain` skips a view rebuild through `preferences::quiet_sound_update` when
`UiEvent::Headphones` or `UiEvent::SoundPath` arrives while hidden, off Settings,
with the output rows or Sound path popup closed, or unchanged.

### 8. Back to the window

After each change the controller sends `UiEvent::Player` with a `PlayerState`. Its Up next
(`upcoming`) is a `SharedTracks` (`crates/controller/src/controller/interface.rs`), a shared
slice of the queue's own entries (`Queue::shared`; the queue copies them before a change
while a state still holds them): the controller sends the same one again while the queue
still matches it, so a pause or a seek copies no track, neither do the window's copies of
the state, and a long queue is held once. The entries' numbers come with it in the same way.

The `UiLink::events` callback in `apps/featherplay/src/transport.rs` sends the event on a
standard channel and wakes Rune. A second channel carries `Post` updates from workers.
`State::drain` handles up to 64 messages from each channel per poll and requests another
wake if a batch reaches the limit. The initial poll picks up events that arrived before
Rune installed the wake callback. `State::event` gives the feature modules their updates
and refreshes the window's playback snapshot.

While an audible track is playing, `State::poll` advances the displayed position from
the last sample and playback speed. One timer wakes for the first of the bar's next
second, the next step of the seek line and the next lyric or chapter cue
(see [Motion](CONTRIBUTING.md#motion)).
The mini player and the desktop lyrics are told a place and a speed once and
run on by clocks of their own (`ui/small.rs`), until the two differ by 40 ms. The bar's clock is a Rune
`LiveText` (`controls/sliders.rs`), set again only when its second changes, so a second
builds no view, except while the seek line has the focus or a screen reader reads the
window: the line's value tells the time. Anything else that shows the song's time asks
for its own views, as the Discord card in Settings does each second. While other windows cover
the window whole or it is minimised, Rune builds no view and draws at most one settled frame
a second, so it shows the time at once when uncovered. Rune leaves live values out of that
frame, so `renderer/covered.rs` gives what was just built its place first, and Up next and the
sidebar move there at once. While the window is covered (`Tx::window_visible` is false),
the seek line follows the clock without asking for more frames. The bar's visualizer and
the sign of the playing song rest too. Hidden or minimised, the main clock rests unless
a smaller window is showing. The tray reads the time on hover. Hiding or minimising asks
the controller to trim memory. After 30 seconds either way the window's graphics go: Rune does
that for a minimised window, `renderer/tray.rs` for one in the tray, and for the device that
Rune keeps after the last small window closed. The covers go in the same moment
(`State::graphics_went`), not before, as the window comes back at once until then. It gets a
new device before it is seen, and its covers are read meanwhile (`art::wake`); if the card has
gone by then, the processor draws it. The covers stay with a page of more than 128 of them, and
where the window doesn't wait for a device (drawing with the processor, the tray on Wayland)
or the app isn't told (macOS). The desktop lyrics open at start only
once the window has its device (`renderer::once_drawn`), so both use one. A
visible secondary view can still need progress updates. `unseen.rs` writes a line of figures
about the app's memory to the log as the graphics go, and another once the window has been
out of sight for a minute.

The queue and browse views use Rune's virtual rows and grids
(`apps/featherplay/src/queue/panel.rs`, `apps/featherplay/src/browse/rows.rs`). They
mount visible items and some nearby ones. Mounting a cover subscribes to its URL in
`apps/featherplay/src/art.rs`. Requests for the same URL can share a load. Unmounting
the last subscriber cancels a pending request. After a second of audible playback in
a visible window, `art/ahead.rs` can also request the song's cover and then the next
one at the size the song would open at. Only signed-in playback outside a room does
this. These requests share the same transfers and disk budget, without decoding.
The song page keeps the thumbnail while it is open. A late upgrade fades over it
unless motion is reduced. The in-memory cache tracks decoded bytes
and entry count separately from the disk cache. A worker makes every size of a cover. The
full size of one that a row draws smaller stays in its small file until something draws it
(`Cover::whole`), when the file goes; it counts towards the limit either way. Covers that
arrive while a drag payload is active wait in `after_drop` until the drop finishes so a
redraw cannot shift row indices mid-drop.
`State::update_theme` combines the appearance setting, system preference, palette and optional
cover accent.

## Threads and how they talk

| Thread or runtime | Owns | Started in |
|---|---|---|
| Main thread (Rune event loop) | The window, `State`, page views, visible art and desktop callbacks | `apps/featherplay/src/launch.rs`, `apps/featherplay/src/shell.rs` |
| `featherplay-controller` | The controller loop, player, music API client, resolver, audio engine handle, settings and scrobblers | `apps/featherplay/src/transport.rs` |
| Shared tokio runtime (up to 4 `featherplay-tokio` workers) | Resolvers, downloads, API calls, page loads, artwork and local API. The controller thread runs its own future with `block_on`. | `Transport::launch` |
| `featherplay-audio` | The engine: voices, the output device, `AudioEvent`s (invoking the controller's sink directly and sharing `featherplay-tokio` for downloads) | `crates/audio/src/engine.rs` |
| `featherplay-decode-<n>`, `featherplay-scan-<n>` | One decoder per loaded track; one silence scan per track | `crates/audio/src/voice.rs`, `crates/audio/src/scan.rs` |
| `featherplay-remote` | While playing on a speaker, in place of the output device: pulls the mix through the master bus in real time for the speaker's stream, only while it listens | `crates/audio/src/remote.rs` |
| cpal's output thread | The audio callback: ring to mixer to bus to device | `crates/audio/src/devices.rs` |
| `player-js` | One QuickJS run: a player loaded for the resolves waiting on it, or a load | `crates/streams/src/js.rs` |
| `featherplay-discord` | Discord's blocking IPC | `crates/controller/src/presence.rs` |
| `featherplay-proxy` | Asks WinHTTP for a proxy script or auto-detection | `crates/proxy/src/lookups.rs` |
| `featherplay-log` | Appends log lines to the file | `crates/controller/src/diagnostics.rs` |
| `featherplay-writes` | Serialises background saves, including listening stats, settings and session updates | `crates/controller/src/task.rs` |
| `featherplay-endsession` | A hidden window that hears Windows' end-of-session messages and second launches (to show the window, with `--quick-search` to open the quick search box, or with a join link to look a room up: the room code's number in the message's lParam) | `crates/platform/src/windows/session_end.rs` |
| `featherplay-desktop` (Linux) | Registers the tray and MPRIS, delivers the latest menu and playback state and handles teardown off the window thread | `apps/featherplay/src/desktop/live/native/bus.rs` |
| global-hotkey's thread (Linux, X11) | The hotkeys' key grabs. global-hotkey takes one event handler per process, so featherplay installs one that looks each press up among the keys registered now (`ROUTES`). Each is registered on its own, so one that another app holds stops none of the others. The three hotkeys send a `UiCommand`, the quick search's key opens the box | `crates/integrations/src/hotkeys.rs` |
| `featherplay-signin`, `featherplay-browser-signin`, `featherplay-browser-pipe` | WebView2 runs its own COM apartment and message loop on Windows. Browser sign-in waits up to 15 minutes for the browser to close. On Windows and for Chromium on macOS, the app then starts it headless on its temporary profile and asks for cookies through the DevTools pipe. On Linux and for Firefox on macOS it reads the profile's cookie database | `crates/platform/src/windows/webview.rs`, `apps/featherplay/src/account/browser.rs`, `apps/featherplay/src/account/browser/cdp.rs`, `crates/platform/src/linux/browsers/cookies.rs` |
| `featherplay-instance`, `featherplay-session-end`, `featherplay-spawner` (Linux) | The single-instance socket, which a second launch asks to show the window, with `--quick-search` to open the quick search box, or with a join link to look a room up (`join` and the code's number, `common::instance::request`); `SIGTERM` and `SIGHUP`, which close the app as Windows' end of session does; the thread the helpers start on, so the kernel ties them to the app | `crates/platform/src/linux/instance.rs`, `crates/platform/src/linux/session_end.rs`, `crates/platform/src/linux/process.rs` |

There are also short-lived threads, such as opening the log folder and registering the app's
identity. And there are child processes: yt-dlp, Deno, and featherplay itself with
`--preprocess-player`.

They talk like this:

- **Window to controller:** `Action`s on an unbounded tokio channel (`UiLink::actions`).
- **Integrations to controller:** `UiCommand`s (`crates/integrations/src/lib.rs`) on another
  unbounded channel (`UiLink::commands`). The media card, taskbar buttons, tray, hotkeys and
  local API all send these. Unbounded means a window procedure or WinRT callback never blocks.
- **Controller to window.** `UiLink::events` queues each `UiEvent` and wakes the window.
  The callback must return without waiting for a frame.
- **Background work to controller:** `Msg` on the controller's own channel. Tasks never touch
  the controller's state directly.
- **Controller to engine:** method calls that send a std channel message to the engine
  thread. Play, pause and volume are atomics the audio thread reads directly.
- **Engine to controller:** `AudioEvent`s, sent directly into the controller's channel from the engine's sink.
- **UI loads.** Workers send owned results through `Post::send`. Only the window thread
  applies these updates to `State`.
- **Shared data:** the `Catalog` (`crates/controller/src/catalog.rs`) is the current data
  source (signed-in API, visitor, or fixtures). The UI and the controller both hold it.
- **Library writes.** For example, `toggle_saved` in `apps/featherplay/src/browse/view.rs`
  passes the album or artist operation to `menus::request`. It guards against repeated
  clicks while saving and applies the result only to the same page generation.

## The crates

| Crate | Package | What it does | May depend on |
|---|---|---|---|
| `crates/core` | `featherplay-core` | Pure logic: the track model, the queue, the player state machine, scrobble rules, the session cookie rules and `cookie:` header both sign-ins use (`session`), translations (`tr!`) and the matching of the user's languages to the bundled ones (`i18n::best_match`). No I/O. | serde only |
| `crates/platform` | `featherplay-platform` | Everything that talks to the OS, one module per OS (`windows`, `linux`, `macos`), and which features an OS lacks (`supports`), among them the entry that starts featherplay at sign-in (`autostart`: the HKCU `Run` value, XDG autostart file or macOS launch agent). | core |
| `crates/proxy` | `featherplay-proxy` | The proxy every HTTP client, yt-dlp and sign-in browser go through (custom proxy from Settings supporting HTTP/HTTPS/SOCKS4/SOCKS5 with live route tracking and `shared_api_client()`, else the environment, else Windows' settings; a proxy with a user name and password is never handed to a sign-in window or browser, so with one those ways refuse and point to pasting, `apps/featherplay/src/account.rs`), DNS redirect checks (`dns.rs`), optional DNS over HTTPS for YouTube hosts (`doh.rs`, "Look up YouTube directly"), and TLS roots with a built-in fallback when a system has no certificate store (`roots.rs`) | platform |
| `crates/store` | `featherplay-store` | Paths, settings (with the desktop lyrics' table), the saved session, the lyrics chosen per song, per-account playlist folders (`folders.rs`), per-output headphone choices (`headphones.rs`), the local listening stats record (`stats.rs`), secrets in Credential Manager, the Secret Service or the macOS login keychain, the library and silence caches | core, platform |
| `crates/ytm` | `featherplay-ytm` | The YouTube Music client over ytmapi-rs: requests (`crates/ytm/src/api.rs`; the sign-in reads music.youtube.com's page only as far as its client version, `crates/ytm/src/api/page.rs`; which playlists have a song is asked of www.youtube.com with the same session, because YouTube Music leaves that out, `crates/ytm/src/api/holding.rs`, and so are all liked videos, of which YouTube Music's queue then says which are music, `crates/ytm/src/api/liked_videos.rs`), parsing (`crates/ytm/src/convert.rs`; live broadcast detection in `convert/web.rs`; what a page says about the library, read by icon and endpoint: each song row's library tokens, an album's or playlist's save toggle and audio playlist, an artist's subscribe button, in `convert/library.rs`; an answer larger than `model::MAX_ANSWER` is refused before it's parsed), the library writes (`save_playlist_to_library`, which saves albums too by their audio playlist, `song_library`, `subscribe`), and the plays reported to the account's history as the web player reports them (`crates/ytm/src/api/plays.rs`; the controller's `controller/history.rs` decides when) | core, proxy |
| `crates/streams` | `featherplay-streams` | The stream resolver: native step (including uncached live broadcasts), QuickJS, yt-dlp, the helper downloads | core, proxy, platform |
| `crates/audio` | `featherplay-audio` | The audio engine: range downloads and live streams, decode, sound chain, output | core, proxy, platform |
| `crates/lastfm` | `featherplay-lastfm` | Last.fm: signing, auth, scrobbles, the offline queue | core, proxy |
| `crates/listenbrainz` | `featherplay-listenbrainz` | ListenBrainz: now playing, listens, token checks | proxy |
| `crates/lyrics` | `featherplay-lyrics` | LRC parsing, LRCLIB lookups and its text search ("Choose other lyrics"), lyrics timed by the word from Unison (TTML and enhanced LRC) and LRCLIB (Lyricsfile), off by default, the limits on what a text may unfold to and on one line (`lrc::Room`, `lrc::MAX_LINE`: past them it counts as untimed), the check that two sources' lines and first sung words agree (`agree.rs`), and whether a slowed or sped-up version's lines run on the original's clock (`LrcLib::copied_times`), the fit of a song's lyrics timing to taps on its lines (`tap.rs`), and optional batched translation and romanization | proxy |
| `crates/integrations` | `featherplay-integrations` | Hotkeys (the three of Settings and the quick search's), SponsorBlock, Discord, the local API, and Listen together's room protocol and relay socket (`together.rs`, `together/socket.rs`); `UiCommand` and `NowPlaying`, which the platform's tray, media controls and thumb buttons map to and from; the tray's hover text and the track's toast | core, proxy, store, platform |
| `crates/speakers` | `featherplay-speakers` | Play on speakers: DLNA renderers found by an SSDP search, their device descriptions, SOAP control (AVTransport, RenderingControl, ConnectionManager) and the HTTP stream of the app's mix | nothing of ours |
| `crates/controller` | `featherplay-controller` | The app's logic that needs no window: the controller loop (`controller`, with the sleep timer and its fade in `controller/sleep.rs` and undoable playlist removals and queue saving in `controller/playlist_tools.rs`), scrobbling (`scrobbler`), listening stats (`stats.rs`, `stats/import.rs`), playlist reordering and removal (`playlist_edit.rs`), local playlist find, sort and row picking (`playlist_tools.rs`), reading playlists from other apps' files and matching their songs to search answers (`playlist_import.rs`), making a playlist of any length (`playlist_write.rs`), the offline OPRA headphone catalogue and per-output correction (`headphones/`, `controller/headphones.rs`), Discord presence (`presence`), the data source the pages share (`catalog`) and the recorded `fixtures` (behind the `fixtures` feature, compiled out of the shipping player), diagnostics (the log, `log!`, crash files, Copy diagnostics), link parsing, the search suggestions' pacing, the update check and download, Listen together's rooms (`controller/together.rs`), the detached task helpers, and `Place` (where a pick leads or a queue came from), which the app maps to its pages | core, platform, proxy, store, streams, ytm, audio, integrations, lastfm, listenbrainz, lyrics, speakers |
| `apps/featherplay` | `featherplay` | The Rune app, desktop integration, account flow, probe and desktop harness | controller, integrations, audio, streams, ytm, lyrics, store, proxy, platform, core |

Library crates have no dependency on Rune or the app. The controller stays independent
of a window. The platform crate depends only on core among the workspace crates.
`Cargo.toml` defines the workspace pins and lints.

The [light build aliases](CONTRIBUTING.md#building-with-limited-memory-or-disk-space)
in `.cargo/config.toml` use one build job and disable incremental compilation and debug
information. They keep the same Rust views and assets. `cargo build-light` builds the
native player and `cargo test-light` enables the workspace probe tests.

```
featherplay (app) ─┬─ controller ─┬─ lastfm ────── proxy, core
                   │              ├─ listenbrainz ─ proxy
                   │              └─ audio, integrations, lyrics, speakers, streams, ytm, store,
                   │                 proxy, platform, core
                   ├─ integrations ─┬─ store ── platform, core
                   │                ├─ proxy
                   │                ├─ platform
                   │                └─ core
                   ├─ audio ─────── proxy, platform, core
                   ├─ streams ───── proxy, platform, core
                   ├─ ytm ───────── proxy, core
                   ├─ lyrics ────── proxy
                   ├─ store ─────── platform, core
                   ├─ proxy ─────── platform
                   ├─ platform ──── core
                   └─ core
```

The vendored crates are
`vendor/ytmapi-rs` (its reqwest dependency no longer enables HTTP/2, so every reqwest
client uses HTTP/1.1 and the player leaves out h2, and filtered searches keep result
shelves alongside a spelling suggestion),
`vendor/opus-decoder` (rustfft in place of a naive DFT, a table for its pulses, no logging),
`vendor/symphonia-core` (its FFT tables built on first use, not stored in the binary, and
memory for a packet that follows the bytes the stream really has),
`vendor/cpal` (its ALSA host opening a PCM it doesn't list, such as a sound-server output by
name, stopping WASAPI output wakeups while paused, and sleeping the PulseAudio worker while
corked) and `vendor/rune-gpu` (Direct3D 12 pictures shown through Direct3D 11 on AMD cards, whose
driver otherwise keeps a core busy while the window is idle, and frames that never wait for a
pipeline worker without a processor). Each `VENDORED.md` lists its changes by number.

## Where things live

### Files

`crates/store/src/paths.rs` decides the folders. With `FEATHERPLAY_HOME` set, they are
`{home}/config` and `{home}/cache`. Otherwise they are `%APPDATA%\featherplay` (config) and
`%LOCALAPPDATA%\featherplay` (cache) on Windows, and on Linux the XDG folders
`$XDG_CONFIG_HOME/featherplay` and `$XDG_CACHE_HOME/featherplay` (`~/.config`, `~/.cache`).
`{state}` below, the logs' folder, is `$XDG_STATE_HOME/featherplay` (`~/.local/state`) on
Linux and the cache folder on Windows or with `FEATHERPLAY_HOME`. On macOS, the default
config, cache and log roots are under `~/Library/Application Support`, `~/Library/Caches`
and `~/Library/Logs`, each with a `featherplay` subfolder.
On Windows nothing is created until something is saved. On Linux and macOS each start makes
the three folders with mode 0700, or sets it on ones of this user's that others may enter
(`Paths::keep_for_user`).
A file that's missing gives the defaults, and so does one that can't be used, without the next
save overwriting it (`read_or_set_aside` in `crates/store/src/atomic.rs`). One that can't be
read or understood is renamed to `<name>.broken-<date>-<time>`. One that a backup, sync or
antivirus program holds (a sharing or lock violation) is tried again for a second. The settings
are tried for five, whatever keeps them from being read, and only renamed when they were read
and aren't TOML. A file still held then, or one that can't be renamed, stays as it is until the
next start: this run's changes to it aren't kept, and the window says so until that's dismissed
(`on_held`). A run without its settings (`Settings::held`) has no custom proxy, and unless
they're turned on in it, no play reports, scrobbles, Discord presence, SponsorBlock or update
check. It leaves the saved proxy login alone. A run whose settings were broken or
empty (`Settings::put_aside`) starts the same way, writes that as the new file while it loads
(unless another program has brought a good one back, which is loaded then), and the window says
where the old one is. With held or damaged settings, or an invalid listening stats switch,
nothing is recorded locally and `playing.json` stays as it is, until somebody turns the stats
on or a later start can read the choice. A missing file
or absent switch still gives the usual default, on. A held scrobble queue's new scrobbles go to `<name>.more.json` beside it,
and the next start joins the two. This covers the settings, the lyrics' choices, the blocked
artists, the podcast positions, `session.json` and both scrobble queues. Otherwise the settings,
and the files added in 0.4.0, are read key by key: a value of the wrong type, out of range or
from a newer version takes that key's default, and the rest are kept. In `settings.toml` that
holds for every setting and for each key of a table such as `[discord_options]`; the log names
the keys it dropped. Every save writes a temp file of its own beside the target and renames it
over (`crates/store/src/atomic.rs`), so two saves at once both land whole. A start removes the
temp files of processes that are gone (`remove_leftovers`), off the controller's loop. The first
save of the settings or the queue that fails is said once a run (`tell_failed_saves`). The saves
that nobody waits for (such as listening stats and session updates) run one after another on
`featherplay-writes`, so the newer copy lands last.

**Settings > General > Settings file** reads and writes a separate JSON document.
`crates/store/src/portable.rs` lists the values that can travel. A test requires a decision
for every new `Settings` field. Version 1 checks all supplied values within 64 KiB.
Missing keys keep the receiving computer’s values. Extra keys are reported and discarded.
`preferences/file.rs` validates the shortcut set and shows which services or recording
choices the edit would enable. For Apply and Undo, `SettingsFile::replace` serializes with pending saves
and commits once before the controller or window changes any live setting.
A file whose settings can't be saved changes nothing. Undo takes back the settings, the
drawing choice and the merged folders each on its own, and names those it couldn't.

| Where | What | Written by |
|---|---|---|
| `{config}/settings.toml` | Settings, written by `SettingsFile` on `featherplay-writes` (only the newest of those waiting; sign-in, account switch and sign-out write at once, and the last one at quit); its `[desktop_lyrics]` table holds the strip's switch, size, lock and place, and `[main_window]` where the main window was left (`apps/featherplay/src/placement.rs` saves it, `crates/controller/src/window_place.rs` decides where it opens) | `crates/store/src/settings.rs`, `crates/store/src/desktop_lyrics.rs`, `crates/store/src/window_place.rs`, `crates/controller/src/controller/session_file.rs` |
| `{config}/lyrics.json` | The lyrics' timing (an offset, and a speed once synced by tapping: `crates/lyrics/src/tap.rs`) and the lyrics picked, per song (at most 1,000 songs). A pick without `lyricsfile` (0.11.1's) is asked about once, by its LRCLIB id, when its song next plays with word timing on; an empty one says LRCLIB has none | `crates/store/src/lyrics_choices.rs` |
| `{config}/imports/<id>.json`, `<id>.<n>.more` | One unfinished playlist import: the songs of the file, what was found and chosen, and how far its playlist is written, and a hash of the account it belongs to (`Source::whose`), as nothing of it is searched or written in another one. The first file is written whole when it begins, when its account changes, when the second one grows long and after a failed save. A failed edit warns once until a whole save succeeds. `imports::finish` queues a final snapshot behind pending edits on the same writer. The second one gets a JSON line for each song or playlist that changed since writing `n`: after each answer, every 20 s of a search and before each write to the account, on `featherplay-writes` (`playlist_import::Save`). The loader reads the version first, leaves newer files alone and validates each song’s delivery state after replay. Only an incomplete last record is trimmed. If another program has one of the two, both stay for the next start. If one is damaged, the first file is put aside and the other stays beside it. Removal deletes the base first, then its journals. Startup retries journals with no base, counting held and damaged bases too |
| `{config}/filters.json` | The blocked artists (channel id and name, at most 500), the same for every account on this PC; read leniently, removed when empty, saved on `featherplay-writes`. The rules (`ListenFilters`: main artist only, explicit with Skip explicit songs) are in `crates/core/src/filters.rs`, applied by the player's `passed_over`, with the window's copy updated by `UiEvent::Filters`; a guest in a room gets none in the player (`player_filters`), as the room's songs are the host's pick | `crates/store/src/filters.rs`, `crates/controller/src/controller/filters.rs` |
| `{config}/folders/<owner>.json` | Per-account local playlist folders (one level; a playlist belongs to at most one folder). Damaged or oversized files are set aside as `.broken-*`; newer versions stay read-only. Exceeding `MAX_BYTES` is refused, never truncated. `crates/store/src/portable.rs` supports opt-in export of folder names and bare playlist IDs without account identity. | `crates/store/src/folders.rs`, `apps/featherplay/src/folders.rs` |
| `{config}/headphones.json` | Per-output headphone correction choices (model, persistent curve ID, strength, on/off; never exported, never stores Original/Tuned comparison), keyed by the OS-stable local output ID (`ActiveOutput`). The offline OPRA `FPHQ` v1 catalogue (`crates/controller/data/headphones/`) is inflated lazily off the UI thread and dropped when unused | `crates/store/src/headphones.rs`, `crates/controller/src/headphones/`, `crates/controller/src/controller/headphones.rs` |
| `{config}/episodes.json` | Up to 256 podcast offsets, 12 recent display records and 1,000 played marks, keyed by identity and episode. Up to 64 speeds are keyed by identity and show. Finished rows and speed rows have zero offsets and distinct fields, so earlier versions ignore them. Display records, older completions and finally show speeds yield to the 512 KiB limit. Only sign-out clears signed-in positions. The marker `episodes.invalid` protects against interrupted writes. | `crates/core/src/player/episodes.rs`, `crates/store/src/episodes.rs`, `crates/controller/src/controller/session_file.rs` |
| `{config}/session.json` | The device-wide queue and position, restored paused, with a random `queue_tag`, and the positions of the entries Autoplay added (`continued`, left out when none), so Up next's divider comes back, and of the songs put there by hand (`picked`) and next (`promised`), and with shuffle on the order they were queued in (`queued`, ignored unless it has each song once), and what "Playing from" says (`playing_from`: the label and the page). A room's songs are saved as songs with their places beside them (`room`), as 0.11.1 and before set the whole file aside for a kind they don't know. Written whole only when the queue changed since the last whole save (`Queue::save_revision`, so learning a stream's duration updates `revision` in memory without rewriting `session.json` whole during playback), after a failed write, and at quit (on the controller's thread): the controller copies the session and `SessionFile` writes it on `featherplay-writes`, only the newest of those waiting. 0.7.0 and before read it alone | `crates/store/src/session.rs`, `crates/controller/src/controller/session_file.rs` |
| `{config}/session-position.json` | The index, position, radio, shuffle and repeat (`SessionPosition`) with the `queue_tag` of the `session.json` they belong to: every 10 s of playback with the queue unchanged, and within half a second of another song or a seek (once for several in a row: `CHOICE_RESTS`), only this is copied and written (after each whole save too). Read over `session.json`'s own only when the tags match and the index fits; missing, damaged or stale, it's ignored | `crates/store/src/session.rs`, `crates/controller/src/controller/session_file.rs` |
| `{config}/scrobble-queue.json`, `{config}/listenbrainz-queue.json` | Scrobbles waiting to be sent, at most 20,000, each with the name of the account that heard it: they go to that account only, and another one that connects drops them. Those without a name (0.11.1 and before, or while the service couldn't be asked for it) belong to the login that is there. They wait for the next one when it ended, was refused, had its API key changed or was still being made; after a disconnect, or when the login before is known to be someone else's, they're dropped. `Owner` keeps that beside the login in the credential store (`lastfm-user`, `listenbrainz-user`) and is written before the session or token so a crash or refusal never stores an unowned secret. A disconnect deletes them in the other order. A record that doesn't fit the secret (or has none) is nobody's: the next login replaces it and gets only plays under its own name. When the store won't delete the secret, Settings shows the account as connected again. An active sender reuses its in-memory queue instead of re-reading a held file. An entry that can't be read is skipped | `crates/lastfm/src/offline.rs`, `crates/controller/src/scrobbler.rs` |
| `{config}/stats/` | `plays-YYYY-MM.jsonl`: one JSON line per song heard at least 5 s, appended on `featherplay-writes` when left (and optional one-time ListenBrainz listens brought in); read for the Stats page (`apps/featherplay/src/stats.rs`). `playing.json`: the song playing as such a line, replaced at a save of the session if more of it was heard since, and removed when it's left. The next start adds one a crash left, unless its line is there already (`stats::recover`); one another program holds for over a second is left for the start after. Known limits: a power cut in the seconds after a song ends can lose that song, as its line isn't forced to the disk; clearing the stats in 0.11.1 leaves `playing.json`, so its song is back with the next version | `crates/store/src/stats.rs`, `crates/controller/src/stats.rs`, `crates/controller/src/stats/import.rs` |
| `{state}/logs/` | One log per run, named by its start (`featherplay-2026-12-18_18-09-42.log`), the last 5 runs kept; a run's file trims itself at 2 MiB to its first 256 KiB and newest 1 MiB; crash files | `crates/controller/src/diagnostics/logfile.rs`, `crates/controller/src/diagnostics/crash.rs` |
| `{cache}/covers/` | Cover art, an LRU disk cache. Each file carries its length and a checksum (`write_sealed`). For a bad seal or undecodable image, the reader checks that the file is unchanged, removes just that entry and allows one replacement download per run, shared by both crops. It remembers up to 256 such filenames and leaves further damaged files alone. Ordinary network failures log the host and reason and retry after 3 seconds, then less often (`RETRY` in `art.rs`). The allowed addresses in `art/load/url.rs` include the rooms' picture hosts, account photos, mixes, radios, generated lists and Recaps. One redirect to an allowed address is followed. Both crops limit the source to 8 MiB, 8192 pixels per side, 4096² pixels overall and 32 MiB of decoded output before resizing. | `apps/featherplay/src/art/load/live.rs`, `art/load/live/cache.rs`, `art/load.rs` |
| `{cache}/library/` | The catalog revokes the old login's cache access before replacement. Unsaved logins keep library results in memory. Each saved identity has its own lists (`liked.json`, `songs.json`, `playlists.json`, `albums.json`, `podcasts.json` and `subscriptions.json`, which falls back to the old `artists.json`). It also has Home's feed (`home.json`), visits and plays (`recent.json`, `played.json`), hidden and pinned shortcuts (`hidden.json`, `pinned.json`), what was removed from the sidebar's Recent (`dismissed.json`), artist page IDs (`artist-pages.json`), the last five Quick search picks (`picked.json`), playlists last added to (`filled.json`) and counts for Liked songs (`liked-counts.json`). Only lists that can't be fetched again are forced to disk (`LibraryList::only_here`). | `crates/store/src/library_cache.rs`, `crates/controller/src/catalog.rs` |
| `{cache}/streams.json` | Anonymous streams kept for the next start. Older files without an anonymous-only marker supply refusal records alone. Periodic writes coalesce for 5 minutes (`Streams::take_due`), while client-health sweeps and quit flush immediately. A file damaged by a power loss reads as empty and the songs are resolved again | `crates/controller/src/controller/streams.rs`, `crates/controller/src/controller/streams/saved.rs` |
| `{cache}/silences.json` | Silences found by skip silence. Not forced to the disk either: they are found again | `crates/store/src/silence_cache.rs` |
| `{cache}/client-version.txt` | The client version of the last session | `crates/store/src/session.rs` |
| `{cache}/sidecars/` | yt-dlp and Deno, and `yt-dlp.version.json`: the version yt-dlp said, with the hash of the file that said it, so it is only started to ask once per file (`FEATHERPLAY_SIDECARS_DIR` overrides this in every build, release builds included) | `crates/streams/src/sidecars.rs` |
| `{cache}/resolver/` | The native resolver's `state.json`, preprocessed players (`players/`), and `health.json` (the clients off for SABR-only answers, until when) | `crates/streams/src/native.rs`, `crates/streams/src/health.rs` |
| `{cache}/yt-dlp-cache/`, `{cache}/deno-dir/` | The helpers' own caches | `crates/streams/src/ytdlp.rs`, `crates/streams/src/sidecars.rs` |
| `{cache}/tmp/` | Audio being downloaded; stale files cleared at start | `crates/audio/src/tmp.rs` |
| `{cache}/updates/`, `{cache}/update-check.json` | A downloaded setup (AppImage, package) and the last update check | `crates/controller/src/updates.rs`, `crates/controller/src/updates/install.rs` |
| `{cache}/webview2/`, `{cache}/signin-*` | The WebView2 sign-in profile; a browser sign-in's temporary profile (on Linux, a Snap's or a Flatpak's is `featherplay-signin-*` in `~/snap/<name>/common` or `~/.var/app/<app id>/cache`, which its sandbox reaches) | `apps/featherplay/src/account.rs`, `apps/featherplay/src/account/browser/profile.rs`, `crates/platform/src/linux/browsers.rs` (`Sandbox::profiles`) |

**Start when you sign in to Windows** sets the `featherplay` value under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. Windows' Startup apps can turn it off
in `...\Explorer\StartupApproved\Run`. **Start when you log in** writes
`$XDG_CONFIG_HOME/autostart/dev.candygoogy.featherplay.desktop` on Linux or
`~/Library/LaunchAgents/dev.candygoogy.featherplay.plist` on macOS. Each starts featherplay
with `--autostart` (see each platform's `autostart.rs` in `crates/platform/src/`).
The app reads the entry from the OS. Where registration is allowed,
`apps/featherplay/src/launch/registration.rs` refreshes an existing entry at startup.

On Linux, **Show in the app menu** (the AppImage only; `crates/platform/src/linux/app_menu.rs`,
`apps/featherplay/src/preferences/startup_apps.rs`) writes
`$XDG_DATA_HOME/applications/dev.candygoogy.featherplay.desktop` (the packaged entry with the
AppImage in `Exec` and `TryExec`, marked `X-featherplay-AppImage=true`) and the icons out of the
AppImage into `$XDG_DATA_HOME/icons/hicolor`, then runs `update-desktop-database` and `xdg-mime`
(the `featherplay://` handler) where present; off removes them and featherplay's line in
`mimeapps.list`. Startup refreshes the marked entry for a moved AppImage when registration
is allowed. Another app's entry whose `Exec` or `TryExec` names the AppImage
(AppImageLauncher, Gear Lever) makes the switch
fixed, and `identity::desktop_entry` gives its name to MPRIS and notifications. The windows
carry `APP_ID` through `rune::set_app_id` and the 256 px icon through `rune::set_app_icon` in
`apps/featherplay/src/launch.rs` (Wayland `xdg-toplevel-icon-v1` and X11 `_NET_WM_ICON`).

Edits to local lists run through `LibraryCache::update` on the ordered writer.
A missing or damaged file starts empty. If a read fails for another reason,
that edit leaves the file alone and the next edit reads it again. The window brings
along pins and hidden shortcuts that missed a save on the next edit of their list.

Quick search keeps the guest's five picks in `{cache}/guest/`, separate from each
identity's `picked.json`. Older versions shared `{cache}/quick-search.json` across logins
and kept it through sign-out. It has no owner, so the app leaves it untouched and never
imports those picks into a guest or account history.

### Credentials

Secrets are kept in Windows Credential Manager under the service `featherplay`
(`crates/store/src/secrets.rs`): the YouTube Music cookie header, the Last.fm session, your
own Last.fm API key and secret if you set them, the ListenBrainz token, the user names of
those two accounts, the local API token and a proxy's user name and password. A credential holds at most 2,560 bytes, so long
values are split across entries (`key`, `key#1`, …). Windows writes up to 64 entries per
value. Sign-out also finds older chunks beyond that limit or after a gap. Entries use
`Local` persistence, so they never roam to other PCs.

On Linux they're kept by the Secret Service (GNOME Keyring, KWallet) in the default
collection, split the same way (`crates/platform/src/linux/credentials.rs`,
`zbus-secret-service-keyring-store`). A working connection is kept for the run, while a
failure is retried on later calls (with a single in-flight worker while a silent service
stays hung past the 5 s open bound). When no Secret Service is on the session bus at
startup, the controller watches `NameOwnerChanged` for `org.freedesktop.secrets` for 60 s
(`keyring::LateKeyring`) and restores saved logins automatically if one appears before
the user acts, then drops the watch so idle runs never wake. While no service answers,
`supports(Feature::SecretStorage)` is false, every secret is refused without treating an
unreadable store as empty, and a sign-in lasts for that run only: the sign-in page and
Settings say so, and so does a toast after a sign-in. Nothing is ever written to a plain
file instead. Some GNOME Keyrings answer
the store's search with an item that no longer exists; the store is wrapped
(`linux/credentials/stale.rs`) so a write there makes the item anew in the default
collection (`CreateItem`, replacing, with the store's label and attributes), a read or delete
there finds no entry, and a gone item listed beside a live one leaves the live one the entry's.

On macOS, each entry is a generic password in the login keychain
(`crates/platform/src/macos/credentials.rs`). If the keychain can't be opened,
sign-in lasts only for this run.

A session's identities share one cookie header (`crates/ytm/src/api/cookies.rs`). Only our
own music.youtube.com page loads renew it (connect, refresh, and the reload before a retry):
their Set-Cookie session cookies replace theirs by name, attributes dropped, deletions
ignored; ytmapi-rs drops the API replies' headers. The controller saves a changed header in
order after comparing the stored header with its predecessor or the last header this
session saved.

After an authentication refusal, `read_account` renews the session and retries the read
once. A History page that only asks for sign-in counts as a refusal. A failed renewal,
second refusal or refused write prompts an independent check of the account menu or
switcher (`crates/ytm/src/api/check.rs`). A signed-out response or a complete Google
sign-in page at a recognised address indicates expiry. A consent page leads to **Open
in browser**, which opens a fixed YouTube Music address. An inconclusive reply leaves
the session in place. If the account is still signed in, a refused account read fails
but a catalogue read can use the signed-out result. A 401 or 403 without catalogue
data still fails. Writes are never replayed.

Sign-out tries to write `clear` to `{config}/signed-out`, starts deleting the saved
login, then clears the library. If the clear fails, the controller remembers until
it succeeds or the app closes. The next sign-in that passes its check clears the
library if the marker says `clear` or the controller remembers a failure. If that
fails, the session stays off the disk. Sign-in itself writes an empty marker, so a
failed save never asks for a clear.
Startup and reconnect skip the login unless the file is known to be absent. A new
sign-in needs that file before writing to the store. Only a successful write and an
exact read-back let it remove the file. A renewal leaves the file alone. While a new
sign-in is checked or saved, the controller holds the old session's answers. It applies
them if validation fails, including a lost task or a check that takes over a minute.

Profiles of one system user share a saved login. Sign-out removes it for all profiles.
A refused deletion offers **Try again**. The controller checks the retry under the
same lock as saves and withdraws the offer as soon as a save may have replaced
the login, even if the store can't confirm it. A reconnect overtaken
by a renewal retries with the current login.

A new sign-in revokes old library writers. Without a sign-out it drops only lists
the service can supply again. Local lists and podcast positions stay until sign-out.
If another profile changes the shared login, this profile can show its previous
lists until the first refresh.

Last.fm, ListenBrainz and the local API's token can be taken away while an answer or a
write for them is under way. `crates/controller/src/controller/attempts.rs` numbers each
attempt: an answer counts only while nothing newer has come, checked before the browser
opens, before anything is stored and when the answer arrives. What's done to one
connection's secrets runs in the order it was asked for, so a removal runs after a write that
had already begun; what waits for the store takes no thread (`keyring.rs`, which the proxy's
login uses too). Quit waits up to 3 seconds for all of it together, then logs that the store
is still busy. A regenerated API token that the store refuses takes the old one out of it too.

Dev builds can read the cookie header from a file named by `FEATHERPLAY_COOKIES_FILE` instead
(see `crates/controller/src/controller/startup.rs`).

The Last.fm API key and the Discord client ID for official builds are compiled in from
environment variables (`option_env!` in `crates/controller/src/scrobbler.rs` and
`crates/controller/src/presence.rs`). A build without them accepts user credentials
under "Last.fm API settings" and "Custom app ID" in Settings.

### Logs and Copy diagnostics

Every `log!` line, and every `log` record from the crates, is redacted and written to
the run's own file in `{state}/logs/` by the `featherplay-log` thread
(`crates/controller/src/diagnostics.rs`). A panic leaves a crash file beside it, except a
decoder's, which only fails its song, and one of the scan for silences, which only goes without
them.
**Copy diagnostics** in Settings builds a short report (`crates/controller/src/diagnostics/report.rs`).
It includes versions, enabled services, whether you chose an output device, the kind of
proxy, and recent helper, sign-in and resolver errors. It leaves out the device name
and proxy address. It reports whether you're signed in and leaves out your account name.

## Listen together

Rooms where friends hear the same song at the same moment, each streaming it from their own
featherplay. Three parts:

- **The relay** (`relay/`, TypeScript): a Cloudflare Worker with one SQLite-backed Durable
  Object per room and hibernating WebSockets. Room state includes the current song and up
  to five more (IDs, titles, artists, albums, durations and cover links), playback position,
  play or pause, room settings and display names. The relay keeps the latest state for
  late joiners, checks every field, enforces the host's
  role (a guest's playback commands require shared control), caps message
  size and rate, room size and per-address attempts (keyed by a hash of the address with a
  random salt that changes daily, held by a `Salt` object), and deletes a room's storage when
  it ends. The host removes someone by their member token (their featherplay sends it again
  on a reconnect), never by address, so friends behind one router stay welcome.
  Reports of a song someone can't play are counted per song, one per guest. Its limits and rules are in `relay/src/rules.ts`, its tests in `relay/test/`.
- **The protocol and socket** (`crates/integrations/src/together.rs`,
  `together/socket.rs`): typed messages (JSON with a `type`, `PROTOCOL` checked when a socket
  opens), room codes and join links, the same text, video id, cover host and position rules
  the relay applies to what it forwards, and a WebSocket client over reqwest's HTTP/1.1 upgrade, so a room takes
  the proxy and TLS every request takes. A `ping` every 30 s, answered by the relay's
  runtime without waking the room.
- **The controller** (`crates/controller/src/controller/together.rs`): `Action::Together`
  in, `UiEvent::Together` (the room) and `UiEvent::TogetherNotice` (toasts, "Join Ana's
  room?") out; socket events come back as `Msg::Together`. The host sends its state when it
  changes (checked after each state push and tick), never as a tick, at most every 300 ms
  (`HOST_GAP`; a change within it is sent when it ends, from a one-off timer in the loop,
  `Together::due`, as no tick runs while paused); a guest plays the room's
  song with the host's queue behind it and seeks past 1.5 s of drift, loading another song
  at most every 2 s (`LOAD_GAP`, so song changes can't drive its YouTube requests; a held
  load or Up next waits on the same one-off timer, which each check sets again or clears, so a
  room never keeps the tick alive). While a guest, the
  speed, skip silence, crossfade, autoplay and SponsorBlock follow the room
  (`playback_prefs`). The host's speed, crossfade and skip silence rest too while it has a
  guest, and for 10 s after the last one went, as a dropped connection looks the same
  (`at_room_pace`); the settings stay as they are, and the seek bar's skip marks hide while it
  rests. A guest's Pause pauses only them (Catch up follows again), and so does a
  pause the room didn't ask for: the sleep timer's, a lost output's or speaker's (`pause_here`),
  also in a lost room and one the host has paused, or the room would start the music again. An
  output that was only switched, the old one still there 300 ms after the default changed
  (`AudioEvent::OutputSwitched`), leaves the guest with the room (`output_switched`). A guest paused while the room was silent is told
  "Paused for you" once it plays on (`together_tell_paused`).
  "End of song" takes the room going on to another song as the end. Their Play
  while following a paused room is the room's (`together_press`): sent to the host as a
  toggle when everyone controls, otherwise refused with "Only Alex can pause and skip", the
  guest still following (played alone, it once left a guest on the room's song following none
  of the host's next ones). A guest is told when the host pauses ("Ana paused the room.",
  `TogetherNotice::HostPaused`), also when the room's first song reaches them paused (at the
  join or just after it), so Play isn't their guess. The state is cut to the relay's limit counted in UTF-16 units
  (`state_message`), as the relay measures it. Unplayable songs: the counterpart, then a search, else sit it out; the
  host skips one only when its room says so and more than half of the guests can't play it
  (`skip_unplayable`). After removing someone, the host's view suggests the lock
  (`suggest_lock`). The host shares optional, validated thumbnail URLs for Up next.
  A guest can show video thumbnails for missing covers from older peers without a catalog
  lookup. A host's words for a song (title, artists) are what's shown until
  the catalogue answers, and what its lyrics are looked up by: they go to the lyrics services
  as the song starts, and aren't asked again by the catalogue's. A room's song keeps the type
  `VideoType::Room`, and each one that plays is looked up by its id (`together_fill`; alone,
  the next one too). Scrobbles, now playing, Discord's status and the statistics go by that
  answer, wait for it, and are dropped if the catalogue doesn't know the song
  (`controller/room_songs.rs`). Clearing all plays in Settings or at sign-out runs through
  `Controller::clear_stats`. Like switching off recording, it forgets local plays still
  waiting for a title and leaves pending scrobbles alone.
  While the catalogue is out of reach, the last 512 unresolved listens and scrobbles
  together wait in memory for up to 24 hours each. Retry order changes after a failure,
  but the oldest entry still goes first when the queue fills. Plays with known details
  bypass it. The catalogue is asked again after 4 s, then twice as long each time up
  to 10 minutes, with the next song, once the session is back, and at quit for as long as
  leaving the room may take. One one-off timer, and none while paused with nothing waiting.
  While connected, local picks and queue edits leave the host's queue intact. The notice opens room details, where leaving is explicit.
  When the host's connection drops, the relay says how long it waits
  (`host_away`'s `grace_ms`, or `host_grace_ms` in a welcome) and the view keeps the moment
  (`host_due`). A connection of its own that drops is tried again quickly for `RECONNECT`
  (30 s), then the room is lost (said once; a guest plays alone, and their presses there
  keep them on their own music when it's back) and it's tried further apart, up to a minute
  (`retry_delay`), until it's back, or the relay has no such room any more
  (`TogetherNotice::Gone`, "The room ended"), or the user leaves. A try still waiting when
  the room is left or tried again sees its outbox closed and doesn't connect. A host leaving
  while it isn't connected says so on a socket of its own (`together_leave_alone`), so the
  guests' room ends then rather than after the relay's wait for the host, and quitting waits
  up to `LEAVE_WAIT` (1.5 s, after the saves) for the leave to go out (`together_left`). The
  log (`listen together: ...`) tells a room's story with video ids and counts only, never a
  code, token or name: the connection opening, closing or lost, the welcome (host or guest, how
  many, the room's state), who came and went by count, each state the host sends, each state a
  guest hears with what it did (`together_follow`'s answer: loads, seeks, plays, in step) or
  why it ignored it (not following, sitting out, lost), and a guest's presses. The test `tests/it/together.rs` runs two controllers in one room on a
  stand-in relay (hyper's upgrade and the socket's own frames, `relay_side`, feature
  `test-support`).
- **Join links** (`apps/featherplay/src/launch/arguments.rs`): the Windows installer registers
  `featherplay://` for the user (`[Registry]` in `packaging/windows/featherplay.iss`) and the
  Linux desktop file declares `x-scheme-handler/featherplay`, so a link starts featherplay
  with it as its only argument. A launch with a `featherplay:` argument takes nothing else
  from its command line (Windows doesn't escape quotes in `"%1"`), and only a strict join
  link counts (`RoomCode::from_app_link`). A second launch hands the code to the running
  featherplay as a number below 2^31 (`RoomCode::to_number`, `Ask::Join`): Windows in the show
  message's lParam, Linux and macOS as `join <10 digits>` on the instance socket. Either way
  the controller gets `TogetherAction::Look` and the user confirms before joining.
  Scoop's portable copy registers nothing.
- **The room page** (`apps/featherplay/src/rooms/page.rs`) opens from the header and
  displays room details, people and controls. Its two questions, whether to join and what name
  to have, stand over the page one is on (`page::question`), and `rooms/moment.rs` shows each
  moment of a room in the probe, which has no relay. `apps/featherplay/src/rooms.rs` receives
  `UiEvent::Together`, tracks room membership and checks each action in `rooms::permit`.
  Even a paused guest shares the host's queue. Picking local music or editing that queue
  directs a connected guest to room details, where leaving is explicit. Playback
  controls go through the controller's `together_press` rules. After a lost connection
  the guest can play locally until reconnecting.

## The helpers: yt-dlp and Deno

On a first run the controller downloads yt-dlp and Deno into `{cache}/sidecars` in the
background (`install_helpers` in `crates/controller/src/controller.rs`). Only a song the
native step can't resolve waits for them.

The versions are pinned in `crates/streams/src/sidecars.rs`, each with its SHA-256, for x64
and ARM64. Each file has a second source: yt-dlp from featherplay's site (the site's build
copies it there, `site/scripts/helpers.mjs`), and Deno from Deno's own download server, with
its own hashes. After installing, yt-dlp updates itself with `yt-dlp -U`: once a day, and after a failure
a newer yt-dlp might fix. Deno stays at its pin.

Two workflows watch the pins. `.github/workflows/sidecar-pins.yml` runs weekly. It opens an
issue when a pin falls behind, and checks that the second sources serve matching files.
`.github/workflows/ytdlp-watch.yml` reads yt-dlp's issue tracker daily for breakage
reports, and compares yt-dlp's latest release with the pin. Both read `sidecars.rs`
directly, and so does `site/scripts/helpers.mjs`. Keep that in mind before moving the pins.

Helper processes start with no console window and are killed with their future
(`hidden_command` in `sidecars.rs`). On Windows each is put in a kill-on-close job object as
soon as it runs (`tie`), so it ends if the app dies, with what it started itself: yt-dlp works
in a second process and starts deno. The update's setup is in none, since it outlives the app.
On Linux every helper is tied as it starts (`platform::process::end_with_app`: the kernel
sends it `SIGTERM` when the app ends, however it ends), and starts on a thread that lives as
long as the app (`spawn_tied`), because the kernel ties a child to the thread that started it.

## Updates and signing

`crates/controller/src/updates.rs` asks GitHub for the latest release (the app's
`apps/featherplay/src/preferences/update.rs` triggers checks and presents the result). With
**Check automatically** on, the app checks at most once a day on startup or when playback
resumes. **Check now** in **Settings > About** starts a manual check. The answer goes
in `{cache}/update-check.json`. If songs keep failing with automatic checks on,
`controller/notice.rs` can request a fresh check and look for an open "Playback broken"
issue from a maintainer to link from the playback error.

For the per-user install (told apart from a portable exe by the installer's uninstall key),
`crates/controller/src/updates/install.rs` downloads the new setup into `{cache}/updates/`.
It checks it against the release's `SHA256SUMS.txt`, and that file must carry a minisign
signature (`SHA256SUMS.txt.minisig`) by one of the two public keys built into the app
(`apps/featherplay/keys/update.pub`, `apps/featherplay/keys/update-backup.pub`). The
signature's trusted comment must name that version. If anything is missing or wrong, the
release is only announced, never installed. "Restart to update" runs the setup silently
with `/RELAUNCH` and a fresh log for each attempt. Setup checks the new executable in the
temporary folder and beside the installed player, closes that copy and replaces it in
a single rename. The script starts the new player on success or the previous path
on failure (`packaging/windows/featherplay.iss`). If the loader fails before the
script starts, the player must be reopened by hand.
If setup stopped after the replacement, the installed player repairs Apps, the Start
menu and join links on its next start. If the Apps entry itself is gone, run setup again.
A Scoop install is told the Scoop command instead.

On uninstall, `featherplay-cleanup.exe` checks the registered copy and profile for locks,
removes the player and data, then clears the sign-in. Only its explicit success reply
lets Inno remove the Apps entry and uninstall log. Reinstalling restores a missing
or damaged helper. Only test removal in a disposable Windows account.

On Linux, a copy that runs from an AppImage (the runtime's `APPIMAGE`, in a folder the user
may write: `platform::installer::appimage`) takes the installed copy's place. It downloads
the release's `featherplay-<arch>.AppImage` and checks it the same way. "Restart to update"
writes it beside the running AppImage, flushes it, gives it the old file's permissions and
renames it over the old one (`platform::installer::replace_file`), then starts it once
featherplay has quit (waiting up to 5 minutes for that: started while the old copy still
runs, it would hand over to it and exit). A copy from the `.tar.gz` only announces a new version, with the
release's page. A copy the `.deb`, `.rpm` or `.pisi` installed, which a package manager owns and the
app can't replace, downloads the newer package of its own format and architecture
(`install::package_name`) the same way, into `{cache}/updates/`, and offers "Install update"
in Settings. That hands the file to the desktop's installer
(`install::open_package`): the default app for its MIME type (`xdg-mime query default`, or
`gio mime`; an archive manager doesn't count, `install::pick_handler`), opened with `gio
open` (`xdg-open` without gio), as arguments, never through a shell and never with sudo or
pkexec. featherplay keeps running; the installer replaces it, and the next start (no longer
older than the release) deletes the package as it deletes a used setup. With no installer, or
one that fails, a question over whatever page is open shows `install::install_command`
(`sudo apt install`, `sudo dnf install`, `sudo zypper install` or `sudo pisi install` and the path, quoted for a shell) with Copy
(`apps/featherplay/src/preferences/package.rs`). After a successful handoff About keeps the
command visible in case the desktop opened a viewer. The cached filename must match this
installation's format, architecture and release before launch. With automatic installs off, "Get it" downloads the package in the browser (`Release::get_url`).
`updates::Kind::Package` is detected by the marker the package puts beside its binary,
`<prefix>/share/featherplay/package` saying `deb`, `rpm` or `pisi` (`install::package_at`).
`packaging/linux/build-linux.sh` stages the files and calls `build-packages.sh` for the
Debian and Fedora packages. A separate job runs `build-pisi.sh` on the x86_64 archive.
`pisi/pack.py` makes the package offline with Python alone, no container. `check.py` checks each file
against the archive and the marker before it's uploaded. The AppImage also
carries, in `usr/lib/`, the libraries the window loads that the AppImage excludelist doesn't
expect every system to have (libxkbcommon, libxkbcommon-x11, libxcb-xkb, libXcursor, libXi,
libXrender, libXfixes, libXext), copied from the build image. `patchelf` gives the AppImage's
copy of the binary the RUNPATH `$ORIGIN/../lib`, which its `dlopen` calls search too, and
each library `$ORIGIN`; there's no `LD_LIBRARY_PATH`, which would reach the browser, yt-dlp
and Deno. The `.tar.gz` binary has no RUNPATH and bundles nothing. The x86_64 release binary
is linked with `--icf=all`, which folds identical functions as link.exe's `/OPT:ICF` does
for the Windows exe (`apps/featherplay/build.rs`).

The release itself is in `RELEASING.md`. `.github/workflows/release.yml` builds both
architectures and the installers, writes `SHA256SUMS.txt` and makes a draft. The maintainer
signs `SHA256SUMS.txt` on their own PC with `packaging/sign-release.sh` and uploads the
signature. CI never holds the signing key.

## The local API and Amuse

Both are off by default and listen on this PC only. `docs/local-api.md` is the user guide.

- **Local API** (`crates/integrations/src/local_api/`): an HTTP and WebSocket server in the
  shape of Pear Desktop's API Server, on port 26538 by default. Clients send the access
  token as a bearer token or, for WebSockets, in the `token` query parameter. The OS
  credential store keeps the token. `routes.rs` has the routes, `ws.rs` the WebSocket, `events.rs`
  the messages, and `gate.rs` the checks on `Host` and `Origin`.
- **Amuse** (`crates/integrations/src/local_api/amuse.rs`): the read-only endpoint Pear's
  Amuse plugin serves, on port 9863. It needs no token, and it answers only the Amuse
  widget's own web page.

The controller drives both (`crates/controller/src/controller/local_api.rs`). The API's
controls come in as `UiCommand`s, like the media keys, and what's playing goes out from
the controller's state, with the speed: the servers move the position on by themselves.

## Play on speakers

featherplay plays on DLNA (UPnP AV) renderers on the local network.
The Play on panel (`apps/featherplay/src/controls/panels.rs`) sends `Action::Speakers`
to start or stop discovery and connect or disconnect a speaker. `UiEvent::Speakers`
reports search progress, devices and the current output. Two devices can share a name.
The control uses `Speaker::id` (the UDN) to identify the selected speaker.

- **Finding them** (`crates/speakers/src/ssdp.rs`, `description.rs`): an SSDP `M-SEARCH`
  for `MediaRenderer:1` from a port of its own, answers read for 2.5 s, then each device
  description, fetched only from the address that answered and parsed for its name and its
  AVTransport, RenderingControl and ConnectionManager control URLs (on that host only). The
  controller searches while the Play on menu is open (again every 10 s), never otherwise.
- **The sound** (`crates/audio/src/remote.rs`, `crates/speakers/src/serve.rs`): the
  speaker plays the app's own mix, so the whole sound chain applies (equalizer, compressor,
  Skip silence, crossfade, the controller's seeks and SponsorBlock skips). `AudioEngine::play_to`
  swaps the engine's output for a `RemoteOut`: the `featherplay-remote` thread runs the
  master bus at 44.1 kHz stereo in real time, but only while the speaker's connection
  listens, and hands 16-bit chunks to it through a bounded channel (a slow reader holds the
  mix back rather than losing samples). Once the output stops in a pause the thread sleeps
  and sends nothing until the play. `StreamServer` serves them as an endless WAV (DLNA's `audio/L16` when the
  speaker's `GetProtocolInfo` lists only that) on the address that routes to the speaker,
  at a path with a random token, while the session lasts. The address the speaker was found
  at may always take the stream; another one (a speaker's second network card, a stranger who
  asked the speaker for the URL) only while nobody else has it. Sending PCM at 1.4 Mbit/s avoids encoding the stream.
  The speaker's own buffer makes it a few seconds late.
- **Control** (`crates/speakers/src/soap.rs`, `Renderer` in `lib.rs`): `SetAVTransportURI`
  with DIDL-Lite metadata, `Play`, `Pause`, `Stop`, `GetTransportInfo`,
  `GetVolume`/`SetVolume`, straight to the speaker (never through a proxy, never
  redirected, answers read up to a size cap), and only to speakers whose search answer came
  from a private, link-local or loopback address.
- **The controller** (`crates/controller/src/controller/speakers.rs`): each output keeps
  its own volume. On a speaker the engine plays at full level and the volume slider sets the
  speaker's volume (one request at a time; not saved). A pause pauses the speaker too
  (`Pause`); the play sends `Play`, or sets the stream again first when the speaker let its
  connection go or stopped meanwhile (`Renderer::resume`). While playing on one it asks the
  transport's state every 5 s, and not at all while paused; two unanswered asks, or a stop it didn't send, and playback pauses and
  comes back to the PC (`play_to(None, true)`, which sends `AudioEvent::DeviceLost`), with
  `SpeakerOutput::Lost` for the window's notice. A volume set while connecting
  wins over the speaker's own once it plays. Playing on the same speaker again waits for the
  last session's `Stop` before the new `SetAVTransportURI`, so the stop can't land after it.
- **Windows Firewall:** the stream's listener is featherplay's only one off loopback, so
  Windows asks the first time it opens. featherplay changes no rule. Declined, a speaker can
  say it plays and never fetch the stream (gmediarender does): 10 s after it took the URL
  with no fetch (a deadline of its own in the loop's timer, dropped while paused), playback
  comes back to the PC (`LostWhy::Unfetched`), and
  `LostWhy::message` and `help_page` give the window the likely cause and Windows Security's
  firewall page (`windowsdefender://network/`, where "Allow an app through firewall" is).

## Target structure

The platform and controller split dates to 0.3.0. These boundaries still guide where
new code belongs.

### Phase 2: a platform crate

`crates/platform/src/lib.rs` selects `windows/`, `linux/` or `macos/` at compile time
and re-exports a common interface. Shared types and logic belong in `common/`.
`platform::supports(Feature)` describes availability. Keep OS-specific services here
and attach them to Rune windows in the app. Cross-platform hotkey routing stays in
`crates/integrations`. Keep helper pins in `crates/streams/src/sidecars.rs`, which
the workflows and site build also read.

### Phase 3: a controller crate

`UiLink` is the boundary between the controller and its caller. The caller supplies
channels for actions and commands, a callback for events and a shared catalogue.
Tests can drive that interface without a window. Diagnostics, fixtures and the update
checker live with the controller. The app supplies the triggers, user-facing status
and the optional test stream.

### Phase 4: smaller files

Keep feature code beside its parent module. For example, `browse.rs` delegates
catalogue reads to `browse/data.rs` and row construction to `browse/rows.rs`. Keep the
core playback state machine together in `crates/core/src/player.rs`.

The Linux implementation and its [desktop, sound and packaging checks](RELEASING.md#2-run-the-checks)
followed in phases 5 and 6.
