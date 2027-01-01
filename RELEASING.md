# Releasing featherplay

The steps for a release, `X.Y.Z` standing for the new version. Pushing a `vX.Y.Z` tag starts
`.github/workflows/release.yml`, which builds the files into a draft release. Nothing is
public until you publish that draft.

## 1. Bump the version

On `main`, with everything for the release merged. Before bumping the version, run the
full Linux rig by hand (`gh workflow run linux-rig-appimage.yml --ref main`, which
defaults to `scope: full`) and read its summary table. Weekly and manual full reports
fail on any upstream issue. `UPSTREAM_CHANGED` means only the updated system failed.
`UPSTREAM_MIRROR`, `UPSTREAM_SYSTEM` and `UPSTREAM_TOOLS` mean the system or its
baseline was **NOT tested**, including the bare Ubuntu check when its setup fails.
Retry outages and resolve or decide on any remaining gaps before release.

The Rust version in
`rust-toolchain.toml` stays as it is until the release is out: moving to a new Rust is its
own change, before or after (CONTRIBUTING.md, "Moving to a new Rust").

1. Set `version` under `[workspace.package]` in the root `Cargo.toml`. Every crate inherits
   it. Run `cargo build -p featherplay` once so `Cargo.lock` follows, and commit both:
   `release.yml` builds with `--locked` and fails on a stale lock file. `THIRD_PARTY.md`
   lists the workspace's own crates with that version too: regenerate it
   (`python3 packaging/third-party/generate.py`, with cargo-about installed) and commit it
   in the same commit.
2. In `CHANGELOG.md`, rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD`, put a fresh,
   empty `## [Unreleased]` above it, and update the links at the bottom:

   ```
   [Unreleased]: https://github.com/candygoogy/featherplay/compare/vX.Y.Z...HEAD
   [X.Y.Z]: https://github.com/candygoogy/featherplay/compare/vPREVIOUS...vX.Y.Z
   ```

The Linux build fills the AppStream release entry in
`packaging/linux/dev.candygoogy.featherplay.metainfo.xml` from the crate version and
the dated changelog heading. Leave the placeholders in the template. Check the
generated date, as `build-linux.sh` falls back to the commit date if the heading is missing.

The README and the website change later (step 4): they link to the release's files and show
their sizes, which only exist once the release has built them.

## 2. Run the checks

Set [`FEATHERPLAY_HOME`](CONTRIBUTING.md#running-a-development-copy) to a local,
absolute path outside the checkout. Run both app configurations on Windows x64.
The probe substitutes an offline controller setup for native startup.

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --locked -p featherplay --features probe --all-targets -- -D warnings
cargo clippy --locked -p featherplay --features perf-harness,update-test-server --all-targets -- -D warnings
cargo nextest run --locked -p featherplay
cargo nextest run --locked --workspace --features featherplay/probe
cargo test --locked --workspace --doc
bash apps/featherplay/po/update.sh --check
```

On Linux, run `scripts/linux-check.sh` and the [Linux tests](CONTRIBUTING.md#linux-tests)
under a separate session bus. Use the `ci` profile for both nextest runs there.

Run the optimised probe checks on an otherwise idle Windows x64 machine. Confirm
nextest selected the tests in `probe::ceilings`. Investigate any failure before tagging.

```
cargo nextest run --release --locked -p featherplay --features probe --profile ceilings
```

For UI or renderer changes, compare [offscreen snapshots](CONTRIBUTING.md#offscreen-snapshots)
before and after in dark and light. Check the native release build separately on Windows
and Linux. Exercise startup, playback, keyboard navigation, the tray, media controls,
minimise and restore, and a clean quit. Measure the native player's idle and playing CPU
and private memory against the [budgets](CONTRIBUTING.md#budgets). Record the platform,
renderer, window size and any checks still outstanding. Headless frames can't verify
desktop behaviour, GPU presentation or device output.

Run the four tests that need a real audio device before tagging. They check seeking,
pausing and resuming, and fallback when a device is missing. The workspace run skips
them by default. One plays a quiet tone for a moment.

```
cargo nextest run -p featherplay-audio --test it --run-ignored only -E 'test(/^engine_local::/)'
```

When build profiles, toolchains or test flags change, check the contributor builds in
[CONTRIBUTING.md](CONTRIBUTING.md#building-with-limited-memory-or-disk-space) on Windows
and Linux. Use fresh target directories. Compare peak memory across the build processes
and disk use after a normal build, workspace test compilation and a return to the normal
build. Repeat separately with `cargo build-light` and `cargo test-light --profile ci`.
Keep the release profile and size limits intact.

Commit as `chore: release X.Y.Z`, push `main`, and wait for CI to pass on that commit.
CI doesn't test the same files twice. If the pull request's run passed everything on exactly
these files in the last day, the run on `main` skips the app's tests and says in its `paths`
job which run proves them: that run counts as this commit's. The tag skips the same tests by
the same rule, but always tests Windows ARM64 and x64 Linux on Ubuntu 24.04, which CI
doesn't. Any difference, even in one file, tests all.
The manifest and lock file changes trigger the Windows debug probe ceilings. Check all
three Linux rigs in `.github/workflows/` as well.
If the release changes the site, a branch without a pull request doesn't start Site by itself:
run `gh workflow run site.yml --ref <release-branch>` and check it before tagging.

- `linux-rig.yml` drives native windows with `perf-harness`. Check the X11 and Wayland
  runs, including MPRIS, X11 tray actions, second launch, notifications, the Wayland
  app ID and clean shutdown. The separate glyph probe must pass with Noto and detect
  missing glyphs with the DejaVu-only font configuration.
- `linux-rig-sound.yml` records output from PipeWire and PulseAudio test sinks. Check
  duration, silence, dropouts and underruns.
- `linux-rig-appimage.yml` tests the release AppImage on bare Ubuntu 22.04 without
  network, D-Bus or a keyring. A window must appear within 30 seconds. Check
  `bundled` in `packaging/linux/build-linux.sh` for missing libraries. The unified `distros`
  job brings every container fully up to date (`apt-get full-upgrade`, `dnf upgrade`,
  `zypper update` or `dist-upgrade`, `pacman -Syu`, or `pisi up -dvys --ignore-safety` from the pinned base image) before
  checking first frame timing, SIGTERM, session saving and package install/removal for
  `.deb`, `.rpm` and `.pisi`. Pushes test the oldest and newest of each promised system;
  the weekly schedule adds middle releases and full aarch64 coverage and prints a combined
  summary naming every system and what changed there. When a test fails, `check-distro.sh`
  retries the same files on the untouched baseline image. Both use today's repositories,
  so a missing test tool warns on pushes and PRs without a retry. Missing runtime packages
  and broken package dependencies still block if they fail on both images.
  Check dependency names in `build-packages.sh` or `packaging/linux/pisi/pspec.xml.in` if
  installation fails on both. The test AppImages use `perf-harness,update-test-server` for
  playback and a signed local update. Verify replacement and restart into the new version.
  Record skipped playback separately.

Build the binaries for distribution with the default features. Keep `probe`,
`perf-harness` and `update-test-server` out of every release asset.

## 3. Tag

```
git tag -a vX.Y.Z -m "featherplay X.Y.Z"
git push origin vX.Y.Z
```

`release.yml` runs the tests on x64 and on ARM64 (a `windows-11-arm` runner), except those
that CI already passed on the tag's exact files (step 2), checks that
the tag matches the crate version, builds `featherplay.exe` for each with the build keys
from the repository secrets, fails if either exe is over 49 MB, builds both installers with
Inno Setup, runs the Linux tests on Ubuntu 24.04 and builds the Linux files on Ubuntu 22.04,
each for x86_64 and for aarch64 on GitHub's ARM64 runners (`packaging/linux/build-linux.sh`,
which fails if the binary is over 50 MB or needs a glibc newer than 2.35), and creates a
**draft** release. The ARM64 exe is built beside its tests; the installers, the checksums and
the draft wait until those have passed. The draft has:

- `featherplay.exe` and `featherplay.exe.sha256` (x64)
- `featherplay-setup-X.Y.Z.exe` and `featherplay-setup-X.Y.Z.exe.sha256` (x64)
- `featherplay-arm64.exe` and `featherplay-arm64.exe.sha256`
- `featherplay-setup-X.Y.Z-arm64.exe` and `featherplay-setup-X.Y.Z-arm64.exe.sha256`
- `featherplay-x86_64.AppImage` and `featherplay-x86_64.AppImage.sha256` (Linux)
- `featherplay-x86_64.tar.gz` and `featherplay-x86_64.tar.gz.sha256` (Linux)
- `featherplay-aarch64.AppImage` and `featherplay-aarch64.AppImage.sha256` (Linux, ARM64)
- `featherplay-aarch64.tar.gz` and `featherplay-aarch64.tar.gz.sha256` (Linux, ARM64)
- `featherplay_X.Y.Z_amd64.deb` and `featherplay-X.Y.Z.x86_64.rpm`, each with its `.sha256`
  (Linux packages, `packaging/linux/build-packages.sh`)
- `featherplay_X.Y.Z_arm64.deb` and `featherplay-X.Y.Z.aarch64.rpm`, each with its `.sha256`
  (Linux packages, ARM64)
- `featherplay-X.Y.Z.x86_64.pisi` and its `.sha256` (Pisi Linux, x86_64 only)
- `featherplay-x86_64.AppImage.zsync`, for AppImageUpdate (the AppImage's update information points to it)
- `featherplay-aarch64.AppImage.zsync`, the same for the ARM64 AppImage
- `SHA256SUMS.txt`, covering all thirteen, the two `.zsync` files and `THIRD_PARTY.md`, so
  the signature in step 4 covers the packages as it does the rest
- `THIRD_PARTY.md`

Its signature, `SHA256SUMS.txt.minisig`, comes from your PC in step 4.

The required `build-pisi` job runs `packaging/linux/build-pisi.sh` on the x86_64 archive.
It packs the `.pisi` offline with Python (`packaging/linux/pisi/pack.py`, no Docker or
network access, so a release cannot break if Pisi changes or a container image disappears)
and checks the package identity, dependencies, `files.xml`, permissions, `InstallTarHash`
and SHA256 of each file against the archive and the updater marker. The pinned base image
in `packaging/linux/pisi/image` is used only by the install rig (updated to today's Pisi
packages before testing, with the untouched image as the last-known-good baseline). To
move that fixed image on, pull `pisilinux/chroot:latest`, write its `RepoDigest` into
`packaging/linux/pisi/image`, and run the Pisi install rig.

The x64 names never change: 0.1.0's links, the site, the README, winget and Scoop use them.

To try the workflow before tagging, run it on a branch:
`gh workflow run release.yml --ref <branch>` (or Actions > Release > Run workflow). It does
everything up to the draft and uploads the files as the run's `release-assets` artifact
instead; it never creates a release.

If the run warns that it built without some of the secrets (the draft's notes say so too),
don't publish that build. Delete the draft, add the secrets under Settings > Secrets and
variables > Actions, and re-run the workflow.

## 4. Check the draft

The workflow writes the platform instructions and SHA256 list. Keep the checksums
and check that the instructions match this release. For Linux packages, **Install
update** opens the desktop installer. A writable AppImage offers **Restart to update**.
For a feature release, add one plain line beginning with `New: ` above the file list.
Keep the rest of that line to 80 characters. The update card shows it without Markdown.

Download the draft's files into an empty folder and check them:

```
gh release download vX.Y.Z --dir <empty folder>
cd <empty folder>
sha256sum -c SHA256SUMS.txt
```

### Install and uninstall

Before tagging, run `gh workflow run windows-installer.yml --ref <release-branch>`.
Check that **Windows installer** passed on x64 and ARM64 for the commit you plan to tag.
It builds without release keys and tests silent installs and updates with dummy data.

Check the published setup and its wizard separately on a disposable Windows VM.

1. Run `featherplay-setup-X.Y.Z.exe`. featherplay should start from the Start menu, sign in
   and play. Win+R `featherplay://join/ABCD-2345` should bring its window up (the link
   handler).
2. Uninstall it from Settings > Apps.
3. Run `powershell -File packaging/windows/check-uninstalled.ps1`. It lists everything
   featherplay keeps (the link handler's `HKCU\Software\Classes\featherplay` key too) and
   exits with 0 only when all of it is gone.

Run the portable `featherplay.exe` once too. On an ARM64 PC, if you have one, do the same
with `featherplay-setup-X.Y.Z-arm64.exe` and `featherplay-arm64.exe`; Task Manager's
Details tab should show featherplay, yt-dlp and deno as ARM64, not x64. (Over an x64
install, the yt-dlp and deno it downloaded stay, and keep running as x64.)

On Linux (WSL will do), run the AppImage once: `chmod +x featherplay-x86_64.AppImage`, then
`./featherplay-x86_64.AppImage` (add `--appimage-extract-and-run` where there's no FUSE). It
should start, play, and quit from its window. Its own binary should find the libraries it
carries: after `./featherplay-x86_64.AppImage --appimage-extract`,
`readelf -d squashfs-root/usr/bin/featherplay` shows the RUNPATH `$ORIGIN/../lib`, and
`squashfs-root/usr/lib/` holds the libraries `build-linux.sh` bundles with patchelf. Then the
package: `sudo apt install ./featherplay_X.Y.Z_amd64.deb`, `featherplay --version`, start it
from the app list (a `featherplay://` link opens it: `xdg-mime query default
x-scheme-handler/featherplay` names `dev.candygoogy.featherplay.desktop`), and `sudo apt
purge featherplay` leaves nothing in `/usr`. The `.rpm` gets no hand check: the workflow's
`distros` job installs it on Fedora, and weekly on openSUSE too (`rpm -qlp` and `rpm -qpR` show its files and dependencies). The
Pisi Linux rig runs `pisi install`, checks the window and updater marker, then runs
`pisi rm featherplay`. The aarch64 files are tested by the workflow
only (the release notes say so); there's no hand check for them.

### Sign it

Installed copies (0.2.0 and later) download an update only if the
release's `SHA256SUMS.txt` carries a minisign signature by one of the two keys built into
the app (`apps/featherplay/keys/`), made for that version; without it they only announce
the release and say it couldn't be verified.

The signature vouches for whatever the draft holds, so first compare the draft's
`SHA256SUMS.txt` with the one the workflow printed in its `package` job's log: they must be
the same. Then, on your own PC, with minisign 0.12 or later (`MINISIGN` names its exe if it
isn't on PATH):

```
FEATHERPLAY_SIGN_KEY=<path to featherplay-update.key> packaging/sign-release.sh X.Y.Z <new empty folder>
```

It checks that `vX.Y.Z` is still a draft, downloads its files into the folder, checks them
with `sha256sum -c SHA256SUMS.txt`, and signs `SHA256SUMS.txt` with that key and the trusted
comment `featherplay vX.Y.Z`. minisign asks for the key's password; the script never sees
it. It then verifies the signature with `apps/featherplay/keys/update.pub` and uploads
`SHA256SUMS.txt.minisig` to the draft. If the main key is lost, sign with the backup key
(`featherplay-update-backup.key`) and add
`FEATHERPLAY_UPDATE_KEYS=apps/featherplay/keys/update-backup.pub`. `--dry-run` signs the
files already in the folder and uploads nothing.

If the draft's files change after signing (a re-run of the workflow), sign again.

### Prepare the README and site commit

Make one commit with these changes, and push it after publishing (step 5):

- In `README.md`, update the installer link and file name and the `Get-FileHash` example.
  Keep links for readers on older interfaces pointed at their own guides. Put the
  installer and portable file sizes in **Download**, in MB of 1,048,576 bytes to two decimals.
- Keep the measured version separate from the download version. When you measure
  again, update the table heading, figures and measurement note under **How light?**,
  and `site/src/data/numbers.ts` together. Update **How light, on
  Linux** in `docs/linux.md` only with a new Linux run.
- In `site/src/data/release.ts`, set `version` and each file's size in bytes from the
  draft. Include both architectures for the AppImage and archive, and the x86_64
  sizes for the .deb, .rpm and .pisi.
- Check the measured runs and installation sizes in `site/src/data/numbers.ts`, the
  timing note in `site/src/data/notes.ts` and the figures in `site/src/pages/method.astro`.
  Update the independent expectations in `site/tests/unit/data.test.ts` and
  `site/tests/numbers.spec.ts`.

Check the site:

```
cd site
pnpm build
pnpm unit
pnpm test
pnpm budget
```

## 5. Publish

```
packaging/check-signature.sh X.Y.Z && gh release edit vX.Y.Z --draft=false --latest
```

`check-signature.sh` downloads the draft's `SHA256SUMS.txt` and `SHA256SUMS.txt.minisig`
and checks them as the app does: a valid signature by either built-in key, for
`featherplay vX.Y.Z`. If anything is missing or wrong it says NOT SIGNED and stops, and
nothing is published: sign the draft (step 4) and run it again. Never publish an unsigned
release: no installed copy would update to it.

Now push the README and site commit from step 4. If it goes out on a branch before it reaches
`main`, Site tests it through its pull request. Without one, start it by hand:
`gh workflow run site.yml --ref <branch>`.

## 6. winget and Scoop

The hashes come from the published `SHA256SUMS.txt`. winget installs the installers,
Scoop the portable exes. Neither needs the Visual C++ runtime, which the exe carries, so no
manifest names it.

winget, the three files in `packaging/winget/`:

- `PackageVersion: X.Y.Z` in all three;
- in `candygoogy.featherplay.installer.yaml`: `ReleaseDate`, and for each architecture its
  `InstallerUrl` (`.../releases/download/vX.Y.Z/featherplay-setup-X.Y.Z.exe` and
  `featherplay-setup-X.Y.Z-arm64.exe`) and `InstallerSha256` (the setup's line, upper case);
- `ReleaseNotesUrl` in the locale file.

Check them with `winget validate --manifest packaging/winget`. Don't run
`winget install --manifest` here: it would install the release over the copy on this PC. The
hashes come from the signed `SHA256SUMS.txt`, and winget-pkgs' own pipeline installs the
package in a clean machine when it checks the pull request. Then open a pull request to
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) adding them as
`manifests/c/candygoogy/featherplay/X.Y.Z/`.

Scoop, `packaging/scoop/featherplay.json`: set `version`, and the `64bit` and `arm64` `url`
and `hash` (the portable exes' lines), then open a pull request to
[ScoopInstaller/Extras](https://github.com/ScoopInstaller/Extras)
adding it as `bucket/featherplay.json`. Once Extras has it, its `checkver` and `autoupdate`
pick up later releases from `featherplay.exe.sha256`.

Commit the manifest changes here as well.

## 7. Check the site deployment

Wait for the Site workflow's deploy job on `main` after step 5. The site reads the version,
sizes and measured figures from that commit. Publishing the release alone doesn't update
them. If another site change lands during testing, check the newer Site run.

Then open https://featherplay.candygoogy.dev/: the download buttons should fetch the new
files and show their sizes.

## 8. Afterwards

Install the release on your own PC and play a few songs on a home connection. GitHub's
runners can't check playback, because YouTube asks them to prove they aren't bots.

## When playback breaks

Nothing plays songs on a schedule. Instead, `.github/workflows/ytdlp-watch.yml` reads
yt-dlp's issue tracker every day at 05:30 UTC, because YouTube breakage shows up there
within hours. A report counts when it is:

- open, and created in the last 48 hours;
- about YouTube: labelled `site:youtube`, or with "YouTube" in its title, but not a
  `[youtube:tab]`-style playlist, channel or search page;
- labelled `site-bug` or `high-priority`, and none of `duplicate`, `incomplete`,
  `question`, `cant-reproduce`, `external-issue` and the like;
- busy: labelled `high-priority`, or with 10 or more comments and reactions together.

When reports count, the workflow opens one issue here, "yt-dlp reports YouTube breakage",
labelled `canary`. The workflow comments on it when the linked reports change, and closes it once
they're all closed. That issue is for you only: the app never reads it.

The app's notice is a step you take by hand:

1. When the canary opens, or users report songs that won't play, play a few songs on a
   home connection. After a failure the app brings yt-dlp up to date by itself first.
2. If playback is broken for everyone, open an issue titled exactly `Playback broken`
   (`ISSUE_TITLE` in `crates/controller/src/updates.rs`). Say what fails and that a fix is
   on the way. With **Check automatically** on, if songs keep failing after the yt-dlp
   update and no newer featherplay is out, **Details** on the playback error links
   to that issue. Only an open issue with exactly that title, opened by the owner, a member
   or a collaborator, counts.
3. When a yt-dlp release fixes it, move the pin in `crates/streams/src/sidecars.rs` so new
   installs start on the fix (the URL and SHA256 together, as the "Sidecar pins" workflow
   says, with `ytdlp_mirror`). Move the old pins to `site/scripts/helpers-kept.json` in the
   same commit, so the site keeps the files released builds still fall back to. Check that
   Site deployed the pinned yt-dlp files under `/helpers/`, the app's second
   source. Installed copies get the fix with their daily `yt-dlp -U`. Then close
   `Playback broken`.
