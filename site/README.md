# The featherplay website

Astro, built with pnpm. The commands are in the repository's `CONTRIBUTING.md` ("The website").

## The demo's songs

The players on the page show six songs, each on a cover of its own, and play them whole. They
come from the **song set** in `src/sets/free/`, which holds everything that names the songs:
six tracks their artists share under Creative Commons licences (CC BY), the site's own drawn
covers, and their credits in the artists' wording.

- `src/sets/free/songs.ts`: the songs (titles, artists, releases, lengths, synced lyrics and
  their romanization where a song has one, colours, the short credit beside the players, the
  sound files), where the demo starts, the made-up playlists, the window's description for
  screen readers and the `/credits` page's wording. The shape is `src/data/song-types.ts`.
- `src/sets/free/fields.css`: Now playing's colours for each cover, written by
  `node scripts/fields.mjs`. Run it when a cover changes, then commit it.
- `public/covers/`: the songs' covers (480 px AVIF, 25 KB at most), and nothing else: a build
  ships the folder whole (a unit test checks it holds just the set's covers).
- `public/music/`: each song's sound, whole, in two encodings (Opus in WebM, AAC in M4A for
  Safari), both at about 96 kbps, so 2.3 to 4.4 MB a file. On first play the demo chooses M4A
  if the browser reports probable MP4 support or cannot play Opus. Otherwise it uses WebM.
  Neither file loads before playback.

### The sound

A song with a `clip` plays it (`src/demo/audio.ts`): nothing loads until the visitor presses
play, and then only the playing song (`media-src 'self'` in `public/_headers`). The player's
clock keeps to the sound (`followSound` in `src/demo/player.ts`): it waits while the file loads
or buffers, however long that takes, ends the song where the sound ends (and the next one
starts), and is set back to the sound when the two drift apart, so the lyric lines follow what's
heard anywhere in the song. A hidden tab stops the clock and the sound together. The Sound
switch on the credit line mutes it; if the browser refuses to start the sound, the demo goes on
muted and the switch shows it.

The files are the artists' releases, whole, with their loudness levelled and transcoded for the
web; the credits page says so, as CC BY asks of a changed work. The lyric timings are the site's
own, from the song's start, every sung line in the order it's sung. The demo opens at the end of
the first chorus of Josh Woodward’s “She Dreams in Blue”, at 1:22.77: the line sung there and the
next one are two different lines.

## Swapping the songs

Change the files above: the songs and their texts in `src/sets/free/songs.ts` (the shape is
`src/data/song-types.ts`), the covers in `public/covers/`, the sound in `public/music/`, then run
`node scripts/fields.mjs` for the new covers' colours. Give each song its lights for the 3D scene
in `src/sets/free/scene.ts`. Update the 140 peak heights per track in
`src/sets/free/peaks.ts` so the opening waveform matches the recording. Run `node scripts/og.mjs`
to redraw the link previews after changing the invitation's covers or the scene's stills (the home
page's preview is the dark still of the icon).

The Playwright specs read the songs from the set through `tests/set.ts`. A few unit tests name
the songs on purpose.

Specs that aren't about the opening's scene take `test` from `tests/test.ts`, which holds the scene
back so its stills stand in: without a GPU it takes every core while it moves, from the tests beside it too.
`journey`, `scene`, `still`, `csp`, `privacy`, `requests` and the timing specs run with the real one. Playwright's WebKit on
Windows decodes no AVIF, so there the scene's own checks are skipped and the page is the plain one.

Then check and build:

```
pnpm unit
pnpm build && pnpm budget
```

## The opening

The home page opens with a journey: from an editor's screen down to the featherplay icon in its
tray, in among the icon's pixels, and out at the player. It runs on the page's own scroll, over
one pinned stage.

- `src/components/Journey.astro` is all of it: the five stops, the player in the icon, the songs
  and the player at the end. Its controls are the page's one player's, as everywhere else.
- `src/styles/journey.css` lays it out twice. As written, the page is **plain**: each stop with its
  picture, one under the other. With `data-journey` on `<html>` the same elements lie on the
  pinned stage.
- `src/scripts/boot.js` sets `data-journey` before the first paint, when WebGL2 is there and
  motion is allowed. It takes it off again after the page has loaded if `journey.ts` never ran.
- `src/scripts/journey.ts` moves the stage. Everything on it comes from one number, 0 to 1, that
  follows the scroll, so the way back is the way there; `src/scene/path.ts` holds the stops. A
  jump (a link, a reload part-way) shows its place at once. The journey is shorter in the narrow
  layout, so when a screen is turned the script moves the page to the same place in it, or below it.
- **One wheel flick is one step.** The opening and the app share a turn (`src/scripts/smooth.ts`).
  Another turn or steady spinning speeds up the move and can ask for one more. Turning back replaces
  that request. The app comes straight after the player. A fast trackpad sweep takes a step too.
  Slow scrolling, touch, keys and the scrollbar stay native. `GLIDE` in `journey.ts` sets each single step's time.
- **What is written on every frame** goes on the very element that reads it, in properties that don't inherit
  (`journey.css`). On the stage they had hundreds of elements styled anew each time. What comes on the way is drawn
  once, too faint to see, while the opening rests (`warm`): a browser's first drawing of it can take a third of a second.
- **Every scroll shows.** The words come to rest at the stops; the picture doesn't. The camera goes on closing
  in and coming round, slowly, all the way (`ahead` in `src/scene/camera.ts`), and stands at each stop exactly
  where it did when it stood still, so the stills still match. The landing rises until the page lets go of it.

Two pills of one glass lie at the stage's foot (`nav` and `.mini`), on the same lines: a circle, a name
and a 3 px line under it.

- **The way on**, on the left: the button to the next stop, the name of the stop the stage is at, and a
  part of the line for each stop, which fills with the scroll and is the link to it. The links say the
  stops' names aloud; the name that shows is only for the eyes. As the page opens the arrow dips twice,
  unless the page is scrolled first.
- **The song**, on the right, from the first scroll until the player in the icon has it, so there are
  never two song bars. Its line is one of the page's progress lines (`data-fill`, `src/demo/lines.ts`): one
  animation to the song's end, which no tick of the clock touches. The time is in the line's label. The
  pill is as wide as the longest name among the songs needs (`short` in `src/demo/player.ts` leaves out
  a version in brackets). With a longer name in the set, widen `.mini > div`; a test in `opening.spec.ts`
  says when.

A window 620 px high or less has both a size smaller. A phone has neither: it has the dock.

A window higher than it is wide, or up to 800 px wide and over 620 px high, has the upright layout, its words
over the picture (`NARROW` in `journey.ts`, the same query in `journey.css`). There the first screen leaves
out the covers: they would lie on the picture.

The first paint is a still that matches the scene's first frame, with the real words and controls.
In a window wider than it is high that frame is always a part of one picture: a longer window shows more
of the wall beside the screen, a higher one more above and below it (`camera.ts`). The stills `poster` and
`work` are that whole picture, 1.417 by 1 of the width of a 16:9 frame, and `--picture-at` in `journey.css`
lays it where the scene will draw it: the tray's icon 97.1% across and 65.5% down, in the picture and in
every window. To take it again, give the scene a canvas of that shape with the camera's `wide` at 1.417
(so the lines and the vignette keep the size a 16:9 frame has), then run `scripts/scene-assets.mjs`.
`tests/still.spec.ts` lays the still and the scene on each other in four windows. A window higher than it is
wide has the still `phone`, stretched to it.
The scene is asked for after it. Until it's here the stage shows the still of the stop it's at,
and so it does while the GPU has dropped the scene. (The stills are lit for the first song;
another's colour is laid over them.) A dropped scene has 6 seconds on the screen to come back.
Where the browser draws WebGL on the processor, the still stays until the visitor first moves, scrolls,
presses or plays, and the scene starts then: starting it holds up such a page. `src/scene/device.ts` finds
that out in a worker. Any other machine starts the scene by itself. Tests that need it at once call `useStage()`.
Without script, with reduced motion, without WebGL2, when the
scene can't load or when a machine goes on drawing it at under some 10 pictures a second (for 3 seconds, or in two
spells of 1.5 seconds within 10), even at its smallest, the page is the plain
one. If it has to change on the way it keeps its place, the song and the song's clock. (Following a
link cancels a scene still on its way in Firefox and Safari: that is no failure, and changes nothing.
A download does the same in Firefox while the visitor stays, so the scene is asked for once more after 3 seconds.)

Without script the plain page leaves out what couldn't work: the player, the songs to choose and the
notes about them. The words, the pictures (the system theme's), the covers, the download and the
credits stay.

The first paint waits for the opening's styles alone. The build (`deferBelowStyles` in `astro.config.mjs`)
puts those of the footer and of all the sections below into one stylesheet after the opening. Until it is
here, or has failed, those sections stay hidden (`base.css`), and a link to one, a reload or a step back
further down lands once it is (`boot.js`). `journey-desk.css` and `phone.css` are the opening's own styles
for a wide and a narrow window. A new component used below the opening belongs in `styleGroups` there.

At the end the picture's last 90 px fade into the page below, whatever the song and theme. The plain
page's ground does the same.

Where the screen is 460 px high or less, on its side (a phone past 761 px wide), the landing leaves out
the note over the songs, so the credit's row is above the fold. There the picture goes on under the notch
(`beyond()` in `camera.ts`), while the stage and all its words and controls keep clear of it.

### The app's window, under it

Below the opening the app's window is pinned for 1,080 px (`src/components/Stage.astro`, `src/scripts/story.ts`).
It starts on the first screen, then appears whole, narrow beside its words, and finally in the tray.
`src/scripts/story-math.ts` picks the picture and times the move.

The window and its copy in Make it yours share `src/demo/replica.ts` and `src/styles/replica.css`.
Home and Explore use the same shelf. At either end, focus follows the arrow that can still
scroll. Hover or keyboard focus reveals the controls over the cover. The playing bars in the
lists and on the shelves rest when the browser loses focus or motion is reduced.

- One wheel flick moves the page straight to the next picture's place, 360 px between pictures.
  A waiting turn gets its place once the picture arrives. With native scrolling, crossing the halfway
  mark by 18 px changes the picture, so small movements around the mark leave it alone.
- The window takes 780 ms to move. It speeds up over several pictures and brakes before turning back.
- The tray is at the pin's end, so the next scroll down moves the page.
- While the app asks whether to close, or the keyboard guide is open, the page stays where it is (`dialog` in `base.css`, by
  its overscroll in Chromium and by the page's overflow elsewhere).
- Past it the tray's flyout stays beside the memory figure until the chart comes up to it. Where the chart is
  under its heading (up to 1,080 px wide) it goes as that heading shows, once the chart is in sight.

### The bar

The bar (`src/components/Bar.astro`, `src/scripts/bar.ts`) lines up with the opening's edges at the
top of the page and is a capsule from there on. While the player's own Download is on screen the
capsule's is a quiet one.

Each of its layouts is CSS alone. `relayout()` in `bar.ts` moves it from one to the other as one object, in 400 ms:

- One ground (`[data-ground]`) draws in from both sides and rounds into the capsule, by its real edges, so its
  corners are true at every width. Every part rides on it by `translate`, held by its icon.
- A name fades before the icons close up on it, and what is new (the song's cover, a name) comes once there is
  room for it. What the new layout leaves out stays over the row until it has faded (`data-leaving`).
- All of it follows one curve, a spring without a bounce. A change in the middle of another starts from where
  everything is, at the speed it has. The lit section's name and its pill change in the capsule by the same rules.
- A resize ends it at once, and with reduced motion it is there at once.
- A part it brings under a resting mouse opens and says nothing until the mouse moves (`movedOnto`): a section pressed at the
  top must not land with the Download menu open over it.
- Its parts really take their new places as it starts, so a browser counts it as a layout shift of about 0.05,
  though nothing is seen to jump. All that shifts on the way down stays under 0.1 (`journey.spec.ts`), and a phone has
  none of it. Where the scene fails the page turns plain, which shifts it once more: about 0.05 on a desktop, 0.3 on a phone.

### On a phone

Under 761 px the opening is a composition of its own, over the same scene and the same `t`:

- `src/styles/phone.css` lays it out, and `journey.css` keeps its own layouts to 761 px and up. It is a
  file by itself, linked from the start of `<body>` with that width as its `media`
  (`src/layouts/Base.astro`), so it never holds up another screen's first paint.
- `src/scripts/phone.ts` has what only a phone needs: the sheet, the rows of covers, the lines being
  sung. `journey.ts` imports it under 761 px, so no other screen downloads it. Where it didn't come, the next
  press on the player asks for it again, and a press made before it came (the player, the link, a choice under
  the window, a row) is answered once it has.
- **The dock** at the screen's foot is the player, on the whole home page. A tap on the song opens
  **the sheet**, a modal `<dialog>` with the full player: pulled down, flicked, Escape, its chevron or
  a tap beside it put it away, and the focus goes back to the dock.
- **The covers** are a row the browser scrolls and snaps. Once it rests, the cover in the middle is the
  song, playing or paused as it was. Two copies at either end make it go
  round. Only a hand on the row chooses: the focus scrolls a cover into view too, and never changes
  the song.
- **The first action** sends the site's address (`#download`) to a computer: shared where the system
  can, else copied, else in a field to copy by hand (`src/scripts/below/share.ts`, for every
  `[data-send]`, `src/components/Send.astro`). `boot.js` says which before the first paint (`data-share`).
- **The header** is one row that never changes shape. The sections, the opening's stops and the way to
  the files are in its list. The other pages keep the capsule.
- **The stage** is as tall as the screen without the browser's bars (`lvh`), and its words are placed
  by the screen with them (`svh`), so nothing moves when they come and go. It needs room between what the
  system covers (that height less the safe areas, or the 12 px under the dock): 584 px for the landing,
  more on a wide screen, where the monitor under the words is taller, and it is no wider than 4:5. The
  covers give way first (`--cover`), so the buttons are 12 px clear of the dock. With less room, or
  turned, the page is the plain one, and the stage comes back at the same stop when there is room again.
  `roomy` in `boot.js` and `room` in `journey.ts` have the same rule.
- **Safari's bars.** An iPhone tells of its home indicator (`safe-area-inset-bottom`) only once Safari's own bar
  has gone, 81 px or so further down. So what is placed by the small viewport goes by `--low`, not by `--foot`, and
  a short screen is known by `--short`, not by a media query on the height: both in `phone.css`. The dock and the
  sheets, which do stand at the screen's foot, go by `--foot`.
- **A finger or the keys.** `phone.ts` writes on `<html>` which was used last (`data-hand`), and after a tap nothing
  has a focus ring: Safari draws one wherever a script puts the focus then. It also moves the song to where a finger
  is on the peaks, as Safari's own slider only goes by its thumb.
- **A link to the app** (`#app`) leaves its heading clear of the header and its fade
  (`scroll-margin-top` in `phone.css`).
- **The first paint's still** is `hand` in `src/scene/stills-markup.ts`: the scene's own first frame at 813 by
  1466, framed with a height of 1760, the icon at 906 and a zoom of .48 (`scene.frame`). `phone.css`
  scales and places it as `journey.ts` will frame the scene (`fit`). Change either, or the scene, and
  the two no longer meet: take the still again.

`tests/phone.spec.ts` covers this with touch.

### The other pages on a phone

There is no app for a phone, so nothing offers it one. The bar has no Download under 761 px, on any page: the
files are among the sections, as "Files for your computer". The invitation page goes by the system instead
(`data-os`, `src/scripts/boot.js`), so a narrow window on a computer still opens the app: where the app doesn't
run it shares or copies the invitation's link, to open on a computer.

### The rest of the page on a phone

Under 761 px the sections below have a layout and some words of their own, in the same markup: each
section's component holds its phone rules, and `phone.css` what they share. `.on-phone` and `.on-desk` mark
the few words and rows only one of them has. There is no second copy of a section and nothing is moved.

- **One song bar.** The dock is the app window's player bar, so the two app windows show without theirs
  (below) and can only be looked at. Four choices under the first show the app's player, its queue, its
  lyrics and its place in the tray. While the player's own sheet is open the dock is away.
- **The sheet** (`src/components/Detail.astro`, `src/scripts/below/sheet.ts`) has what is too long for
  the page: the measurements, the folders, a song's lines, an answer, the desktop files. A
  `[data-detail]` row opens it, and `below/details.ts` fills it from what the page already says, so a
  figure is written once. Close, Escape, a tap over it and a pull on its header put it away, and the
  focus goes back to the row. A sheet more is a function there and an `OpenRow.astro`.
- **What it keeps** is a row of cards the browser scrolls (`below/kept.ts`). Only the one in view is in reach.
- **Lists that open in place** (four features, More in Settings, the footer, "Before you run it") and the
  questions on a wide screen share one motion, `src/scripts/fold.ts`: by height, and round again from
  where it is when pressed midway. The header's list slides up like the sheets. Safari takes a closed
  popover away at once, so there a copy of it slides down (`src/scripts/bar.ts`).
- **Questions** show a group at a time, and an answer opens in the sheet (`src/scripts/faq.ts` has both
  layouts' rules). A link to a question opens it from anywhere.
- **Turned** to a desktop's width or back, the page stays at the section being read (`src/scripts/place.ts`):
  the two layouts are far from equally long.
- **Without script** everything is there to read in one column, the answers and the files too, and
  nothing that needs script shows.

`tests/below.spec.ts` covers this.

### The app driven from outside its window

The app's replica (`Replica.astro`, `src/demo/replica.ts`) can leave its transport to the page. That is a
property of the replica, whatever it looks like:

- The store has `state.transport`, `"own"` or `"external"`, set with `player.setTransport()`. While it's
  `"external"` Next and Previous keep a paused song paused.
- Every replica writes it on its root as `data-transport`. `replica.css` then leaves out the player bar,
  the room kept for it (`--bar-clear`) and “Playing from”, which leads nowhere then. **A new skin has three things to do
  under `[data-transport="external"]`:** take its own transport out of the layout (`display: none`, so it's
  out of the keys' and screen readers' way too), give back the space it had, and let no view fade in from
  nothing: what a choice shows is whole in its first picture.
- The page asks for a view by name with `showStep(player, step)` and reads it back with `stepOf(state)`
  (`src/scripts/below/outside.ts`): `narrow`, `queue`, `lyrics` or `tray`. It never looks into the replica.
  A choice is one change of the store (`player.together()` tells several setters as one), so the switch,
  the words under it and the window change in the same picture.
- A phone's window is the app at its least height (480 by 600) in a low room, and its lyrics are the app's own
  Text size “Large”: 13 px or more on the page from 360 by 640 up (`phoneFit`, `tests/window.spec.ts`).
- `journey.ts` hands the transport over on a phone's width, whether the phone's own script comes or not: the dock
  has the controls either way. Where that script can't come, `data-phone-less` on `<html>` shows in place what only
  its sheet or its choices would. Where `boot.js` can't, the page stays the one without script.
- `bindOutside(player, query)` makes, while a media query matches, every
  `[data-outside]` inert, and puts the view, the queue and the tray back as they were after.
  `data-outside-view` on a window's ancestor holds that one at a view (Make it yours stays on the player).

The words in the maker's hand are `journeyNotes` in `src/data/notes.ts`; a new letter needs its
glyph in the font (`PEN_CHARS`, there). The keyboard guide the end of the journey opens is
`src/components/KeyGuide.astro`. `tests/journey.spec.ts` and `opening.spec.ts` cover all this; `a11y` and `scene`
have the opening's part of theirs.

## The 3D scene

`src/scene/` holds the opening's scene: an editor on a screen, down to the icon in its tray, and
in among the icon's pixels, drawn with WebGL2 and no library. The home page's opening uses it
(above).

- `scene.ts`: the one entry. `openScene(canvas, { songs })` loads the scene and answers
  `{ ok: true, scene }`, or `{ ok: false, reason }` with `"unsupported"` (no WebGL2; nothing was
  downloaded) or `"failed"`. The page then drives it: progress (0 to 1), theme (0 dark to 1 light), song, the nine
  levels, size, framing (a phone's), start, stop, dispose. It draws only what changed, while the canvas is in view. Set
  things in `onFrame` to have the page's own words move in the same frame. When the GPU drops the
  scene, `onLost` says to show the still; it rebuilds itself and `onRestored` says it's back.
- `pace.ts`: keeps the scene to what the machine can draw. Without a GPU a frame takes 100 ms and more
  on every core, and the page is painted by the same process, behind it. So the scene asks for no
  picture while two are still being drawn, draws at 70, 50 or 35 % of the size where they come late,
  and says (`onSlow`) when the smallest are late too. Where the view stops, one picture more has the
  full size. A machine that draws 30 a second or more has it throughout. In a hidden tab none of this runs.
- `camera.ts`: the camera as a function of progress. `path.ts`: the journey's `stops` and the
  easing the page and the scene share; a page can import it without the scene.
- `screen.ts`, `field.ts`, `lens.ts`: the shaders (the screen and the backdrop, the 750 columns,
  the depth of field). `renderer.ts` draws a frame with them.
- `assets.ts` loads the files, `stills.ts` names the fallback pictures (import it from a page
  freely, it doesn't pull the scene in) and `stills-markup.ts` those only the markup names (a script
  that imports it carries their names for nothing), `songs.ts` gives the set's songs their lights
  (`src/sets/free/scene.ts`) and grounds (`fields.css`).

Import `scene.ts` only with `import("../scene/scene")`, after first paint. Until then a page shows
a still, which stays with reduced motion, without WebGL2 or when the scene doesn't load.

**Look at it alone** with `pnpm dev`, at `/scene`: scrub the journey, change the song and the
theme, move the levels. The address takes the same values (`/scene?t=0.31&theme=light&song=4`),
`bare` for no controls and `webgl=off` for the fallback. Only the dev server has this page
(`astro.config.mjs`). The browser tests don't need it: `tests/scene.spec.ts` opens the build's own
script in a canvas of its own.
Playwright's Chromium draws without a GPU. On Windows `playwright.config.ts` gives it the system's own
software renderer (`--use-angle=d3d11-warp`), the one a visitor without a GPU has there, and runs four
browsers at a time, as each draws on several threads. A script of your own that opens the home page
needs the same renderer.

**Its files** are in `public/scene/`: two plates, the packed columns, the stills and the fine grid
over the first screen's small covers and the glass player's (`grid.*.svg`; the landed ones are clean). They're
written, with `src/scene/manifest.json` that names them, from the design's folder:

```
node scripts/scene-assets.mjs <the design's folder>
```

It takes the mockup's folder, or a hand-over of plain files (`project.*`, `tray.*`, `cells.bin`,
and stills such as `work-dark.*`); the top of the script says which is which. Names carry a hash of the content, so browsers
keep the files for a year and new ones need no other change. The script also makes the first
paint's stills (AVIF) and the three small ones (WebP, 960 px) of the page without script: `markup` in the manifest. A unit test checks the folder holds
just what the manifest names.

**Its budget** (`pnpm budget`) is separate from the first load: 1.2 MB over the wire for either
theme and 25 KB of gzipped script. Only a script's `import("…/scene")` is left out of the page's
own budgets. A plain import, a preload or a plate in the markup counts as first load, and so
does the still the first paint shows. The stills a script sets are weighed with the scene.

The first load is an upper bound: it counts every picture the page names, some 248 KB of stills. A
visitor's first paint takes one of the six openings (12 to 25 KB, by theme and screen), and the
`<noscript>` pictures (some 70 to 80 KB in either theme, 150 KB counted) load only without script.
`tests/first-picture.spec.ts` shows it, in every engine.

The page's own script has 60 KB **per visitor**, on a desktop and on a phone. The first load's 600 KB
count both. Two files are only one visitor's, each behind an `import()`:

- `desk` (`src/scripts/desk.ts`, from `home.ts`): the held tour, the keys, dragging and snapping the window,
  the shapes, the notes on the first screen.
- `phone` (`src/scripts/phone.ts`, from `journey.ts`): the dock and its sheet, and all of `src/scripts/below/`.

A window that crosses 761 px gets the other one then. `pnpm budget --files` says whose each file is. The
budget goes by those two names: anything else, or either of them reached another way, counts for both.
`tests/requests.spec.ts` compares its lists with what a desktop and a phone ask for.

The rest is one file, `player`: `src/scripts/home.ts` starts all of
it, in the order of the page, and lets the browser paint between two of them. The sections further down
(`#light`, `#leaves`, `#lyrics`, `#yours`, `#questions`) start when they are laid out, come near or get a
click or a key. Give a new section its script there, not a `<script>` of its own (a file and a request
more). `page` is what the other pages load too, the bar with it (`codeSplitting` in `astro.config.mjs`).
Each file is compressed alone, so this weighs some 4 KB less than the bundler's own split.

The second app window (`#replica-yours`, Make it yours) is a still in the markup; `src/demo/replica.ts`
fills it with a copy of `#replica`. The desk's light is three small masks (`public/img/desk`, drawn by
`scripts/desk-field.mjs`). Neither it nor the glass over it has a grain; `tests/glass.spec.ts` reads their pixels.

## The footer

`src/components/SiteFooter.astro` is on every page. It has no panel: it lies on the page's own ground, on the
frame's edges, in the page's neutral inks, whatever song plays. `tests/glass.spec.ts` reads its words over
that ground for every song and page.

## Deployment

The Site workflow checks changes to `site/`, the helper pins in
`crates/streams/src/sidecars.rs` and the workflow itself. Both Playwright runs use the same
build and music Worker bundle. After a push or manual run on `main`, Site deploys the tested
files to `featherplay-site` if the site inputs still match `main`. For a local packaging check,
run `pnpm build` then `pnpm exec wrangler versions upload --dry-run`.

Restrict the GitHub environment `site-production` to the `main` branch. Set its
`CLOUDFLARE_ACCOUNT_ID` variable and `CLOUDFLARE_API_TOKEN` secret there. Scope the token
to Individual Workers Editor for `featherplay-site`. The workflow leaves the existing
custom domain and other triggers in place.

## Music requests

The site is static, with one exception: Cloudflare's static assets ignore `Range` and always send
the whole file, so a song could neither open part-way nor seek. A small Worker
(`worker/music.ts`, with the range parsing in `worker/ranges.ts`) runs only for `/music/*`
(`run_worker_first` in `wrangler.jsonc`): it fetches the file from the `ASSETS` binding and
answers a GET byte range with `206 Partial Content` (or `416` for an unsatisfiable range). HEAD
describes the whole track. Every other path is served by the assets layer without the Worker.
`tests/ranges.spec.ts` checks the responses against `wrangler dev` and `tests/sound.spec.ts`
checks playback and lyrics after seeking in both directions.
