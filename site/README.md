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
own, from the song's start, every sung line in the order it's sung. The demo opens on the first chorus of Josh Woodward’s
“She Dreams in Blue” at 1:04.12.

## Swapping the songs

Change the files above: the songs and their texts in `src/sets/free/songs.ts` (the shape is
`src/data/song-types.ts`), the covers in `public/covers/`, the sound in `public/music/`, then run
`node scripts/fields.mjs` for the new covers' colours. Update the 140 peak heights per track in
`src/sets/free/peaks.ts` so the opening waveform matches the recording. Run `node scripts/og.mjs`
to redraw the homepage and invitation link previews after changing their covers.

The Playwright specs read the songs from the set through `tests/set.ts`. A few unit tests name
the songs on purpose. Then check and build:

```
pnpm unit
pnpm build && pnpm budget
```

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
