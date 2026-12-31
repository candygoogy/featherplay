# Contributing to featherplay

Bug reports, fixes and small features are welcome. For anything bigger than a fix, open an
issue first so we can agree on it before you spend the time. Questions go in
[Discussions](https://github.com/candygoogy/featherplay/discussions), and security problems
go through [SECURITY.md](SECURITY.md), not an issue.

## Scope

featherplay stays small on purpose, so some changes won't be merged, however well they're
made:

- Audio only. No video playback, video quality or captions.
- No downloads. It streams; it doesn't save songs or videos.
- No telemetry. Listening stats stay on the device. Don't upload analytics or crash reports.
  The only server we run for the player is the relay for Listen together.
- Windows and Linux have release builds. The experimental macOS port builds from source.
- The name, the icon and the window title never carry the YouTube or YouTube Music name or
  Google's logos.

## The code

A Cargo workspace. The app is `apps/featherplay`; the rest are libraries it uses.

| Crate | What it does |
|---|---|
| `crates/core` | The pure logic: the track model, the play queue, the player state machine, the scrobble rules and what a signed-in session's cookies look like. No I/O. |
| `crates/ytm` | The music catalogue and library over ytmapi-rs, signed in with the session's cookies or signed out; `convert` turns raw responses into `core` types and is tested on recorded fixtures. |
| `crates/streams` | Stream URLs for tracks: InnerTube requests of its own, with YouTube's challenges solved in QuickJS, else the yt-dlp sidecar. Also downloads and checks the yt-dlp and Deno sidecars. |
| `crates/audio` | The audio engine on its own thread: 1 MiB `Range` downloads into a temp file, bounded live-stream decoding (`voice/live.rs`), AAC/MP4 decoding with Symphonia and Opus/WebM with opus-decoder, the sound processing (`dsp/`: headphone correction, equalizer, compressor, limiter; crossfade, speed and silence skipping beside it), output through rodio and cpal. |
| `crates/speakers` | Finds DLNA speakers, sends playback commands and serves the player's audio mix over the local network. |
| `crates/store` | Paths, settings, the saved queue, episode positions, playlist folders, headphone choices, unfinished playlist imports, lyrics choices, listening stats and caches. Secrets go to Credential Manager on Windows, the Secret Service on Linux or the login keychain on macOS. |
| `crates/proxy` | Which proxy a request goes through: a custom proxy from Settings (`http://`, `https://`, `socks4://`, `socks4a://`, `socks5://`, `socks5h://`), else the environment, else Windows' auto-detection, proxy script or manual proxy, looked up in the background (on Linux, custom proxy or the environment). Every HTTP client is built from its `client()` or `shared_api_client()`, with its TLS. Also the check whether the DNS sends YouTube's hosts away from Google (`dns`), and the DNS over HTTPS lookup behind "Look up YouTube directly" (`doh`). |
| `crates/lyrics` | The LRC format, the LRCLIB lookup and its text search, the Unison lookup and the TTML and enhanced LRC parsers (lyrics timed by the word), and the batched Google Translate client for optional translation and romanization. No disk cache. Romanization retries unmatched rows in smaller batches, up to eight requests in all. |
| `crates/lastfm` | The Last.fm client: request signing, the desktop auth flow, scrobbling and the offline queue. |
| `crates/listenbrainz` | The ListenBrainz client: `submit-listens` (now playing, single listens, the offline queue) and `validate-token`. |
| `crates/integrations` | The services and the commands: global hotkeys (with the quick search's), SponsorBlock, Discord presence, the Listen together client, the local API and Amuse endpoint, and `UiCommand` and `NowPlaying`, which turn the OS parts' events into commands and the playing song into what they show. |
| `crates/platform` | Everything that talks to the operating system, behind plain functions and types: the tray, media controls (SMTC, MPRIS), taskbar buttons, notifications, the credential store, the browsers for the sign-in, windows, the single-instance guard, the entry that starts featherplay at sign-in, fonts, the clipboard, threads and memory. One module per OS (`windows`, `linux`, `macos`), picked at compile time; `supports()` says which features an OS lacks. |
| `crates/controller` | Everything the app does without a window: the controller that ties the crates together, scrobbling, Discord presence, the data source the pages share (demo fixtures behind the `fixtures` feature), headphone tuning and Sound path, the log and Copy diagnostics, the update check. Its tests need no window: `cargo nextest run -p featherplay-controller`. |
| `apps/featherplay` | Startup, the Rune UI and its tests. Start with `src/shell.rs` for layout, `src/state.rs` for events and `src/probe.rs` for [offscreen snapshots](#offscreen-snapshots). |

`relay/` holds the [Listen together relay](relay/README.md).
`vendor/` holds patched third-party crates and stays out of fmt and clippy. `site/` is the
website, and `packaging/` holds the installer script, the winget and Scoop manifests and
the Linux packaging (`packaging/linux/`). `scripts/` has the quick Linux check and the
Linux test rigs CI runs.

## Building

You need Windows 10 or 11 (or Linux, below) and Rust from [rustup](https://rustup.rs).
`rust-toolchain.toml` pins the Rust version (with clippy and rustfmt), so rustup installs
the right one on the first build, and CI builds with the same one.

```
cargo build --locked -p featherplay
cargo build --release --locked -p featherplay
```

A development build optimises the dependencies, though not featherplay's own code: the first one
takes a few minutes longer for it, and the window tests a third of the time.
Both build the native player with GPU rendering and a CPU fallback. Cargo fetches Rune
from the Git revision pinned in `apps/featherplay/Cargo.toml`. Keep the manifest and
`Cargo.lock` together if you update the pin.

### Building with limited memory or disk space

If you just want to run the player, use a [prebuilt release](https://github.com/candygoogy/featherplay/releases/latest).
To build from source on Windows or Linux with less memory, run this from the repository root
after installing the platform prerequisites below.

```
cargo build-light
```

This builds the native player in `target/debug` with one Cargo job, no incremental
cache, no debug information and no optimised dependencies. It keeps debug assertions. The first build can take longer,
and editing a source file can mean recompiling the whole crate. Use the regular build for
source line numbers and quicker UI edits. Both commands use the same target directory, so
switching between them leaves two versions of the dependencies there.

We measured two clean builds per platform on a development snapshot of the Rune
port with Rust 1.100.0. Dependencies were already downloaded.

| Platform | Elapsed per build | Combined peak resident memory | Target directory |
| --- | ---: | ---: | ---: |
| Windows x64 | 5 to 6 minutes | 2.32 to 2.33 GiB | 2.05 GiB |
| Ubuntu x64 under WSL, on a Windows drive | About 15 minutes | 1.93 to 1.96 GiB | 2.01 GiB |

We sampled all build processes together about every 150 ms. Shared pages can count
twice and brief spikes can fall between samples. Times depend on the machine and
filesystem. Allow extra space for downloads and memory for the OS and other apps.

For tests, install [cargo-nextest](https://nexte.st/docs/installation/) and set
`FEATHERPLAY_HOME` as described below. `cargo test-light --profile ci` builds the workspace
with the offscreen probe, one build job and at most two tests running at once. On Linux,
use the [isolated session bus](#linux-tests) too. Check native startup separately with
`cargo nextest run -p featherplay`. Keep the compiler flags the same when switching
between builds and tests so Cargo can reuse dependencies.

If disk space is tight, first check where Cargo writes its output, including any
`CARGO_TARGET_DIR` or `build.target-dir` override. With no builds running, you can optionally
run `cargo clean --profile dev` to remove debug build output. In a shared target directory
this can remove other projects' builds too. Skip cleanup if you need to keep them.

### Running a development copy

Set `FEATHERPLAY_HOME` to an **absolute local path** outside the checkout for every run
and test. The native app keeps its settings, cache and helpers there. The OS credential
store is still shared with your installed copy. Signing in or out can change its account.
The probe requires this variable and creates a temporary directory inside it.

`FEATHERPLAY_SIDECARS_DIR` names another folder for the helpers, yt-dlp and Deno, in every
build, release builds included: featherplay uses them from there instead of `sidecars` in
its cache folder, and downloads them there when they're missing. Testers' launchers and
packagers who provide their own helpers use it.

The build keys are optional. Official builds compile in a Last.fm API key and secret and a
Discord application ID from `LASTFM_API_KEY`, `LASTFM_API_SECRET` and `DISCORD_CLIENT_ID`.
Local builds and offline tests need none of these. To use Last.fm or Discord without
the build keys, supply your own Last.fm key or Discord application ID in Settings.

On Windows the exe carries the C runtime (`.cargo/config.toml`). `RUSTFLAGS` in the environment
replaces that setting, which is fine for tests but not for an exe to give away: the installer
script refuses one.

Use [Inno Setup](https://jrsoftware.org/isinfo.php) 6.7.4, the version pinned in the
release workflow. `packaging/windows/build-installer.sh` builds the player and
`featherplay-cleanup.exe` together, then creates
`target/installer/featherplay-setup-<version>.exe`. It refuses to build without the keys
unless you set `ALLOW_NO_KEYS=1`; its header lists the other settings.
For `--skip-build`, build both with
`cargo build --release --locked -p featherplay -p featherplay-store`.

After changing Windows setup, startup or uninstall, run
`gh workflow run windows-installer.yml --ref <branch>`. Each job gets a fresh GitHub
Windows machine. Cases in the same job run only after the previous uninstall passed
all checks. Never run the test script on your PC. It removes the app and its data.

### Linux

The Linux build is experimental, for x86_64 and aarch64. On Debian or Ubuntu, install the
build dependencies, desktop libraries and test fonts used by CI.

```
sudo apt-get install pkg-config clang libfontconfig1-dev libfreetype-dev libasound2-dev libdbus-1-dev \
  libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libxcb1 libx11-6 \
  dbus fonts-noto-core fonts-noto-cjk fonts-noto-color-emoji
```

Build with the same Cargo commands. Run the native player from an X11 or Wayland
session. Rune can fall back to CPU rendering where Vulkan is unavailable. For an
offscreen check, use the [probe](#offscreen-snapshots). TLS uses rustls. Without
`FEATHERPLAY_HOME`, settings go in `~/.config/featherplay`, the cache in
`~/.cache/featherplay` and the log in `~/.local/state/featherplay/logs`.

`scripts/linux-check.sh` runs `cargo check` and clippy for `x86_64-unknown-linux-gnu`
on Linux or in WSL. To build the AppImage, install `libxcursor1` and `libxi6` too.

`packaging/linux/build-linux.sh` builds the release binary and packages it for the
machine's architecture as `target/linux/featherplay-<arch>.AppImage`,
`featherplay-<arch>.tar.gz`, `featherplay_<version>_<amd64|arm64>.deb` and
`featherplay-<version>.<arch>.rpm` (`build-packages.sh`, which needs `dpkg-deb` and
`rpmbuild`, Ubuntu's `rpm`; `NO_PACKAGES=1` skips the packages). It honours
`CARGO_TARGET_DIR`. On x86_64, run `packaging/linux/build-pisi.sh target/linux` after that
build to make `featherplay-<version>.x86_64.pisi` from the archive. Pass the directory
containing the archive if you changed the target folder. This step runs offline with
Python 3 and standard archive tools (no Docker needed) and verifies every file against
the archive (`packaging/linux/pisi/check.py`).

`build-linux.sh` downloads appimagetool and the AppImage runtime, pinned by
SHA256, and takes the keys and `ALLOW_NO_KEYS=1` as the installer script does; its header
lists the other settings. It also needs `patchelf`: the AppImage carries the keyboard and X11
libraries that the AppImage excludelist leaves to the AppImage, copied from the build
machine, and its copy of the binary finds them through its RUNPATH. Releases are built on
Ubuntu 22.04, so the binary needs glibc 2.35 or newer. A build on a newer distribution needs that one's glibc;
`MAX_GLIBC=2.35` makes the script refuse such a binary.

### macOS

The macOS build is experimental, for Apple silicon and Intel Macs, macOS 11 or later. You
need the Xcode command line tools (`xcode-select --install`); then the same `cargo`
commands build it, with nothing else to install. Without `FEATHERPLAY_HOME`, settings go in
`~/Library/Application Support/featherplay`, the cache in `~/Library/Caches/featherplay`
and the log in `~/Library/Logs/featherplay`. There's no app bundle or release yet: run the
binary from `target/`. `docs/macos.md` lists what macOS does its own way. Use
`--profile ci` for both nextest commands below, as CI does on macOS.

Without a Mac, run the **macOS look** workflow by hand (Actions › macOS look › Run workflow,
or `gh workflow run macos-look.yml`). It uses the probe to draw the main pages in
dark and light, at 1100, 1568 and 2560 px wide and once at Retina scale, starts the app for
a few seconds and captures the runner's screen. The images and the app's log are the run's
`macos-look` artifact (`gh run download <run> -n macos-look`). Its `debug` input opens a
tmate shell on the runner when a step fails, open only to the SSH keys on your GitHub
profile.

## Tests

Install [cargo-nextest](https://nexte.st) and set
[`FEATHERPLAY_HOME`](#running-a-development-copy) first. Use these commands on Windows
x64. On Linux, substitute the [session bus commands](#linux-tests) for the test runs.

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --locked -p featherplay --features probe --all-targets -- -D warnings
cargo clippy --locked -p featherplay --features perf-harness,update-test-server --all-targets -- -D warnings
cargo nextest run -p featherplay
cargo nextest run --workspace --features featherplay/probe
cargo test --workspace --doc
bash apps/featherplay/po/update.sh --check
```

The first nextest run covers the app with native startup compiled in. The workspace run
selects a different entry point for the app. It exercises Rune with demo data, a local
audio fixture and null output. Keep both runs. The Linux desktop rigs use a third
configuration, `perf-harness`, which drives a real window. Enabling `probe` excludes
that harness.

CI also checks `cargo deny check bans licenses sources` against `deny.toml`.
The advisories (known vulnerabilities, unmaintained and yanked crates) change with the
RustSec database, not with the code, so `.github/workflows/advisories.yml` checks them on
the changes that touch a `Cargo.toml`, `Cargo.lock` or `deny.toml`, and every day, when a
failure opens an issue instead of failing the run.

On pushes and pull requests, CI uses the changed paths to decide whether to build the
desktop app (`.github/scripts/ci_scope.py`). Changes to only the website, the documentation
and the winget and Scoop files, in any mix, start no app test. `CHANGELOG.md` and
`THIRD_PARTY.md` go into the packages, so they do. Run both nextest commands above when
testing the player locally.

`.github/workflows/app-tests.yml` holds the tests of one system. CI calls it for each
system and Release for the ones it ships, so both run the same. CI tests x64 Linux on
Ubuntu 26.04, a release on 24.04. One machine runs the lints,
the first nextest run and the doc tests, while others share the workspace run
(`--partition slice:k/n`; the `part` list there sets how many). A last job compares what
they ran with the full list and fails on a test that was left out or ran twice. The checks
`main` requires (`check` and the two `linux` ones) each stand for all jobs of their system.

Build caches share the 10 GB GitHub gives a repository. `.github/actions/build-cache`
says which jobs have one. A cache that doesn't fit pushes out one that pull requests wait for.

After a merge, `main` often holds exactly what the pull request tested. CI, Site and Release
then skip those tests (`.github/scripts/already_tested.py`): only for the same files, tested
completely by a run of this repository in the last day. Pull requests, weekly and manual
runs always test. When what a run must cover changes, raise the number in the `app-tested`
or `site-tested` name.

The Windows x64 checks include two headless probes at 3840×2160 with 150 % scaling.
They check that a paused view stops drawing and that a long queue mounts only nearby
rows. The queue probe reports the UI thread's CPU time for two scroll sweeps, including
the row checks. The optimised probes enforce private memory limits on the test process
of 150 MiB with the view open and 80 MiB while hidden across six tracks. They report
CPU time for diagnosis. Measure desktop presentation and GPU memory separately.
Before release, run the probes on an idle Windows x64 machine
(see [RELEASING.md](RELEASING.md)).

```
cargo nextest run --release -p featherplay --features probe --profile ceilings
```

The four tests that open a real audio device are ignored by default. One plays a quiet
tone. Run just those tests with

```
cargo nextest run -p featherplay-audio --test it --run-ignored only -E 'test(/^engine_local::/)'
```

Put app tests beside the code under `apps/featherplay/src/`. Each library's integration
tests are one program under `crates/*/tests/it/`. Add a new file as a module of that
program. Nextest runs each test in a separate process and isolates the timing tests
listed in `.config/nextest.toml`. This example runs one probe test.

```
cargo nextest run -p featherplay --features probe -E 'test(play_daily_mix_and_replace_the_first_upcoming_row)'
```

Code that reads outside input (a reply from a service, a lyrics file, a client's bytes) has
property tests next to its example tests, with [proptest](https://proptest-rs.github.io/proptest/),
a dev-dependency of the crates that use it: any input gives a value or an error and never a
panic, plus what the parser promises about a good one. A `proptest-regressions/*.txt` file
holds the inputs that once failed, so they run first every time; commit it with the fix.

For a window test, follow `apps/featherplay/src/probe/interactions.rs`. Find controls by
role and translated label. Scope a repeated label to a stable key, such as `player-bar`.
Advance frames while waiting for the controller and decoder, which use wall time.
Fail with the page, focus and player state if the deadline expires. Step with
`rt.step_headless` where a test only reads the tree: it does all that `rt.frame` does but
paint, in half the time or less. While something loads, step by 0, so that a slow machine
doesn't use up a movement.

To check what a transition really draws, use `apps/featherplay/src/probe/glass.rs`. It
steps the window frame by frame offscreen and reads back the pixels, with frosted glass
on. These tests need a hardware GPU. On any other adapter they fail with `NOT RUN`, and
the `ci` profile leaves them out. The player bar is frosted, and the leak tests plant a
clear one to show that they would see an old page through it. Run them with

```
cargo nextest run -p featherplay --features probe -E 'test(/^probe::glass::gpu::/)'
```

Set `FEATHERPLAY_TEST_SHOTS` to an existing folder to keep the frames that matter
of each journey and a list of what every frame drew.

### Motion

Move something to show where it came from, where it went or what changed.
Give exits the same care as entrances. Keep the line under the reader’s
eye and the button under their finger steady.

End each window with `motion::still` to disable Rune’s automatic transitions.
Wrap the finished element in a named transition from `apps/featherplay/src/ui/motion.rs`.
Choose by purpose. The rates are per second for critically damped springs.
The times estimate how long a spring takes to cover 99% of the distance from rest.

| Speed | Rate | To 99% | Use it for |
| --- | ---: | ---: | --- |
| Touch | 80 | 83 ms | Hover, press, ink leaving |
| Mark | 48 | 138 ms | A switch, a heart, a note, ink arriving |
| Close | 42 | 158 ms | Dismiss a menu, list or volume control |
| Move | 36 | 184 ms | Close a gap between rows, change song or cover |
| Reveal | 30 | 221 ms | Open a menu, list or volume control, return from the song |
| Expand | 16 | 415 ms | Open the song from the bar, turn Up next into a card |
| Light | 11 | 603 ms | Cover colour only, through `ui::light::Change` |

**Follow the voice.** Use adjusted song time for words, overlaps and
silence. Divide by playback speed for listening time in `lyrics/page/plan.rs`.
With word times, aim to arrive on cue. Leave up to 440 ms early, or 540 ms
after a pair. With line stamps alone, normally leave 200 ms early and travel
for 440 ms. A quick reply can stay below the first line if both fit.
Never light a word early to hide a late scroll. Pause stops the song clock.
Seek to the new position without replaying skipped cues. Separate waits
for data or input from easing. Give new timing rules a reason and a test.

**Turn from the last frame.** Carry position and velocity into a turn.
Lyric travel carries acceleration too. Sample opacity before reversing a
fade. Keep departing text at its last width and line breaks. Remove its
input and accessibility targets immediately. Release it at zero opacity.
Cancel stale work on hide or replacement.

**Reduce motion.** Set geometry directly. Remove travel, scaling, blur and
sweeping light. Allow brief fades. Preserve readability, commands and focus.

**Let the window rest.** Lay out a large change at its destination.
Measure wraps once. Step `motion::Motion` in `poll` on `tx.clock()` and
update visible values through `motion::Followers`. Rebuild only at the
start, a turn or rest. Sleep until the next cue or input.

**Check both ways.** Play entry, interruption and exit at normal and
quarter speed. Step frames. Reverse at 25%, 50% and 75%. Stall the first
frame, capped at 1/60 s, and draw it before jumping ahead. Repeat with
Reduce motion. Check held presses, focus and one accessible target.
Test playback and posted results without input as in `probe/arrivals.rs`.
Rune would otherwise apply the change at once. A test `update` can hide
a missing transition in `State::poll`. Look for an old tree, a stray paint
or a wake after rest or hide. Compare cost with the unchanged app.

What the song covers or uncovers goes through `scene.rs`.
`scene/tests.rs` checks the layers, input, focus and scroll in every
frame between its places. The library is still in the tree under the song, so `rt.find`
finds its controls there: Back on the song is `song-back`. A shortcut that acts on the
library's page has to ask `State::library_live`, or it changes a page nobody sees.
`probe::switches` goes between every pair of main views and opens the menus, dialogs and
notes. It fails when an old view stays in the tree, when an element could move without a
name, or when the window is not at rest after 90 frames. `ui/motion/checks.rs` lists the
native windows, checks `motion::still` and catches new unnamed curves.
`commit_only_where_they_start_turn_and_rest` in `probe/ceilings/transitions.rs`
counts the views. `probe/ceilings/playback.rs` checks builds and wakes during
playback. `stage/tests.rs` shows how to step a movement in a test.
Keep `Instant::now()` for the sound and the network.

Rune numbers children without a key and finds the button a press belongs to by that path.
A child that comes and goes, such as the wash behind a cover, shifts the ones after it even
if it has a key itself. A click released in that same frame is then lost. Put such a child
last or give its siblings keys. `probe/presses.rs` presses and releases while covers arrive,
and fails when a cover changes the path of anything that can be pressed.

### Linux tests

CI runs on Ubuntu x86_64 and aarch64. Install the [Linux packages](#linux) above and
set `FEATHERPLAY_HOME`. On a developer desktop, use the supplied bus configuration so
the tests can't activate your keyring, notification daemon or portal.

```
dbus-run-session --config-file=scripts/test-session-bus.conf -- cargo nextest run -p featherplay --profile ci
dbus-run-session --config-file=scripts/test-session-bus.conf -- cargo nextest run --workspace --features featherplay/probe --profile ci
dbus-run-session --config-file=scripts/test-session-bus.conf -- cargo test --workspace --doc
```

Set `FEATHERPLAY_TEST_SHOTS` to an output directory to keep the Linux glyph test's image.
The desktop rig repeats that test with only DejaVu available and expects missing glyphs.
The other Linux checks in `scripts/rig/` exercise sound output, X11, Wayland, the
AppImage and distribution packages. If a mirror, image or test tool is unavailable,
the AppImage rig warns that the system was **NOT tested**. Missing runtime libraries
or package dependencies still fail if the same files fail on the baseline image too.
Set `RIG_FAIL_ON_UPSTREAM=1` for `check-distro.sh` or `bare.sh` to fail on upstream
issues as well, as the weekly and manual full reports do.

### Live tests

Tests that talk to YouTube Music, YouTube, LRCLIB, Unison or GitHub are `#[ignore]`d, so CI never
runs them. Run them by hand with `--ignored`, and with `FEATHERPLAY_HOME` set to a dev home
of your own:

```
FEATHERPLAY_HOME=<your dev home> cargo test -p featherplay-streams --test it -- live:: --ignored --nocapture
FEATHERPLAY_COOKIES_FILE=<file with a Cookie header> cargo test -p featherplay-ytm --test it -- --ignored
```

The `ytm` tests need a signed-in session: `FEATHERPLAY_COOKIES_FILE` names a file holding a
`Cookie` header copied from a signed-in browser. Debug builds of the app read the same
variable before Credential Manager. Use it to run a dev build signed in: a dev build that
signs in through its window writes the same Credential Manager entries as your installed
featherplay, whatever `FEATHERPLAY_HOME` says. A few of these tests write and undo (a like,
then back; a playlist made and then deleted), so use a second Google account, never your
main one, and don't run them in a loop. The `live_record_*` tests save raw responses for new
fixtures into `FEATHERPLAY_RECORD_DIR` and skip, saying so, when it isn't set.

The ignored tests that start WebView2 or the installed browsers for the sign-in (no Google
page, no account) run weekly and by hand in `.github/workflows/windows-live.yml` on Windows,
and in the Linux desktop rig (`scripts/rig/desktop/live.sh`). By hand:

```
FEATHERPLAY_HOME=<a test home> cargo nextest run -p featherplay-platform --lib --run-ignored only --no-capture -E 'test(/^windows::webview::tests::live_/) | test(this_pc) | test(live_browser)'
FEATHERPLAY_HOME=<a test home> cargo nextest run -p featherplay --run-ignored only --no-capture -E 'test(live_browsers)'
```

On a PC whose policy turns a browser's DevTools off, point `FEATHERPLAY_PIPE_TEST_BROWSER` at
another Chromium-based exe; the browser tests start only that one.

### Offscreen snapshots

Set [`FEATHERPLAY_HOME`](#running-a-development-copy) and run from the repository root.
Choose a PNG path in an existing scratch folder.

```
cargo run --locked -p featherplay --features probe -- --page home --size 1280x800 --settle --snap FILE.png
```

The probe supplies the demo catalogue and uses the same views as the desktop app.
See `apps/featherplay/src/probe.rs` for page names such as `album`, `queue`, `lyrics`,
`settings` and `mini-player`. Use `--theme light` or `--theme dark`, and `--scale 2` for
a high-density display. You can also request `--tree FILE.json` or `--trace FILE.jsonl`.
For a comparison with an older still image, add `--reference` to reduce motion and
turn off frosted glass. Use a page such as `--page still-lyrics` to freeze playback
independently. Leave `--reference` off when testing animations or transparency.
Frames of a `--script` run as fast as they can. Add `--realtime` when a movement waits
for something read on another thread, such as a page that is opened again.
To see several moments side by side, pass `--film FILE.png "still-mini-player 440x260 1.5;
hover mini-play; shot 0 6 12"` on its own. `probe/film.rs` lists what such a line can do.
Run `cargo run --locked -p featherplay` to switch back to the native player. Both
configurations write a binary named `featherplay`.

For UI changes, attach before and after images in both themes. Compare 1100×760,
1568×980 and 2560×1440. Check the minimum window size (480×600) too, especially
with Up next open. Take sizes, type and colours from `ui/tokens.rs`, `ui/look.rs` and
`ui/size.rs` instead of writing new numbers in a view. Music pages share
`stage::Column` and use `Class::lead` or `Class::title_lead` for the first row.
For colour changes, check light and dark palettes on Home and in Settings, then
skip a song with Now playing open and watch the page and player bar change together.
Check the visualizer in the bar and in full screen (`F11` in Now playing). Verify
window placement, tray interaction, system integration and GPU rendering in the
native build.

### The gallery of parts

The gallery shows every shared part of the new design (`ui/parts/`) and every named
transition (`ui/motion.rs`) without the rest of the player. It is part of the probe, never
of the player people get. One command draws all of it in both themes, at twice the size,
with a pointer or the keyboard on the parts that show it. A transition becomes a strip of
frames, there and back. Name entries to draw only those:

```
cargo run --locked -p featherplay --features probe -- --gallery FOLDER
cargo run --locked -p featherplay --features probe -- --gallery FOLDER seek move-pop
```

`--page gallery` and `--page gallery/seek` show the same on a page, for `--snap` and `--tree`.

To add a part, write it in `ui/parts/` with values from `ui/tokens.rs`, `ui/look.rs` and
`ui/size.rs`, and take its words from the caller. Then add an entry to `ENTRIES` in
`probe/gallery/parts.rs` with one specimen for each state it can have. A transition gets its
entry in `probe/gallery/moves.rs`. One test walks all entries and needs no change for a new one:
it checks focus, name and role, size, contrast in every theme, and that a movement can be held,
slowed, turned round and left out. Write another test only for what a part decides itself,
such as the keys of a slider.

```
cargo nextest run -p featherplay --features probe -E 'test(/^probe::gallery::/)'
```

In a test, `Reel` in `probe/gallery/tests.rs` mounts one entry and steps its clock.

Recorded fixtures must be scrubbed before they're committed: no account name, email, channel
ID or personal playlist titles.

## Moving to a new Rust

`rust-toolchain.toml` names one Rust version, so a new stable release (every six weeks)
changes nothing until someone moves to it, and new Clippy lints or Cargo changes can't break
CI in the middle of other work. Moving is its own small change, never part of a release:

1. Set `channel` in `rust-toolchain.toml` to the new version, and fix what its Clippy and
   rustfmt ask for in the same branch.
2. Run the checks of `RELEASING.md` step 2 on it: fmt, clippy, the tests and the doctests,
   and the release ceilings (`--profile ceilings`) on an idle Windows machine. In WSL or on
   Linux, `scripts/linux-check.sh` and the tests with `--profile ci`.
3. Push the branch and run CI on it by hand (Actions > CI > Run workflow, or
   `gh workflow run ci.yml --ref <branch>`): a manual run has every job, the ARM64 one and
   the three Linux rigs included.
4. Run a release dry run on the branch (`gh workflow run release.yml --ref <branch>`). It
   runs the whole x64 suite and builds every release file, failing an exe over 49 MB or a
   Linux binary over 50 MB; compare the sizes in its log with the last release's, and look
   into a jump of more than a few hundred KB before merging.
5. Merge it as `build: Rust X.Y.Z`, when no release is being prepared.

## Budgets

featherplay exists to be light, so these limits hold for every change:

- The release workflow enforces 49 MB for `featherplay.exe` and 50 MB for the Linux
  binary on both architectures.
- Paused, stopped, minimised or hidden, the player should use at most 0.012 % of the
  machine's CPU. Avoid timers or animations that keep an idle window awake.
- While playing, the limits are 0.2 % CPU and 150 MiB of private memory. A minimised
  player must stay within 80 MiB.

Measure CPU and private memory in the native player. An offscreen run leaves out window
presentation and real audio output.

## The website

The site is Astro, in `site/`, built with pnpm:

```
cd site
pnpm install
pnpm dev        # a local server with reload
pnpm build      # into dist/
pnpm unit       # Vitest
pnpm test       # Playwright, against a fresh build
pnpm budget     # page weight, after a build
```

`.github/workflows/site.yml` runs the same build, unit tests, budget and browser tests,
the last in 17 parts at once. Its last check compares them with the full list, so a new spec
is never left out.

## Commits

[Conventional Commits](https://www.conventionalcommits.org/), as in the history: `feat`,
`fix`, `docs`, `test`, `style`, `build`, `ci`, `chore`, with a scope when it helps, such as
`fix(ui): ...` or `feat(site): ...`. Say what changed for someone using featherplay, in
plain words.

## Translations

featherplay ships in English and Português (Brasil). Every string it shows, in the window and from the Rust side
(toasts, errors, the tray menu), is in one gettext catalogue, so a language is one `.po`
file. Part of the Portuguese is machine translated, so corrections from people who speak it
are very welcome.

The files are in `apps/featherplay/po/`:

- `featherplay.pot`, the template: every string in English. Don't edit it by hand.
- `<lang>/LC_MESSAGES/featherplay.po`, one per language. The folder name is the language's
  BCP 47 tag: `de`, `fr`, `pt-BR`, `zh-Hant`.
- `qps-ploc/`, a test language that shows every string in brackets (`[Home]`), for spotting
  strings that aren't translated or don't fit. It's generated, and only debug builds have it.

Adding a language is adding its `.po` file: the build bundles every
`po/<lang>/LC_MESSAGES/featherplay.po` it finds, into the window's strings and the Rust
side's alike, with nothing to register. To start one:

1. Copy `featherplay.pot` to `apps/featherplay/po/<lang>/LC_MESSAGES/featherplay.po`, or let
   your tool make it (Poedit: File > New from POT/PO File; GNU gettext: `msginit`).
2. In its header, set `Language`, the `Plural-Forms` line for your language, and
   `X-Language-Name`, the language's name in itself, as Settings lists it
   (`"X-Language-Name: Deutsch\n"`).
3. Translate the strings. Keep the placeholders: `{}` takes the values in order, `{0}` and
   `{1}` by position (you may reorder them), and `{n}` is a plural's count. A `msgctxt` tells
   apart two meanings of the same English word. Leave product names as they are
   (featherplay, Last.fm, ListenBrainz, Discord, YouTube Music).

featherplay picks the language by itself at start-up: the first of the system's languages
it has (Windows' display languages in their order; on Linux `LANGUAGE`, then `LC_ALL`,
`LC_MESSAGES` or `LANG`), by its full tag, a shorter form of it (`pt-BR` finds `pt`) or its
language alone (`pt` finds `pt-BR`), but never in another script (`zh-TW` and `zh-Hant`
don't take `zh-Hans`, nor `zh`, which is Simplified) or the other Portuguese standard
(`pt-PT`, `pt-AO` and Portugal's other regions don't take `pt-BR` or `pt`, which is
Brazilian), and English otherwise, or when English comes first.
The Language row in Settings offers System, English and the bundled languages.
A message already on screen may keep its old text until it appears again.

For a single run, set `FEATHERPLAY_LANGUAGE` to a bundled language tag or `en`. In a
debug build, `qps-ploc` selects the bracketed test language. For example, in Bash with
`FEATHERPLAY_HOME` set, check the Settings page without opening a window.

```
FEATHERPLAY_LANGUAGE=qps-ploc cargo run --locked -p featherplay --features probe -- --page settings --size 1280x800 --settle --snap FILE.png
```

Then open a pull request with the `.po` file. Partial translations are fine: an untranslated
string shows in English.

Use `s.tr("Play")` for a literal in a view, `tr!(…)` for interpolation and
`trn!("…" | "…" % n)` for plurals. If a table passes a label indirectly to
`s.tr(label)`, mark the literal where it's defined, for example `/* tr */ "Play"`.

```
bash apps/featherplay/po/update.sh
bash apps/featherplay/po/update.sh --check
```

The first command extracts Rust strings with Perl, regenerates the template and test
language, and merges each translation with GNU gettext's `msgmerge` when installed.
Otherwise update each translation from the template in your translation tool. CI runs the
second one on Linux: it fails on changed, new or missing texts, not on code that moved.
`--check` compares the two generated files with the sources without writing them.
It also lists missing Brazilian Portuguese translations as a reminder. Partial translations pass.
