//! Automatic updates for the installed copy: the newer release's setup is downloaded in the
//! background into `{cache}/updates/`, checked against the release's `SHA256SUMS.txt`, and
//! offered as "Restart to update". Clicking it starts the setup silently and quits; the
//! setup closes what's left of featherplay, installs over it and starts the new version
//! (`packaging/windows/featherplay.iss`: `Relaunch`).
//!
//! Only the per-user install does this. It is told apart from a portable exe by the
//! installer's own uninstall key: the running exe must be the `featherplay.exe` in the
//! folder that key's `InstallLocation` names. A portable copy, or a dev build, is only told
//! about a newer release, as before.
//!
//! On Linux the AppImage takes the setup's place: the release's
//! `featherplay-<arch>.AppImage` is downloaded and checked the same way, and "Restart to
//! update" puts it in place of the AppImage this copy runs from (a new file beside it,
//! flushed, renamed over it) and starts it once featherplay has quit. Only a copy that runs
//! from an AppImage it may replace does this; one from the .tar.gz is only told about a
//! newer release.
//!
//! A copy the .deb, .rpm or .pisi installed (`package`) can't replace itself, and featherplay never
//! asks for root: the newer package of the same kind and architecture (`package_name`) is
//! downloaded and checked the same way, then "Install update" hands it to the desktop's
//! installer (`open_package`: GNOME Software, Discover, …), which replaces featherplay; the
//! next start is the new version. With no installer for packages, or one that won't open
//! it, the app shows the command that installs it (`install_command`).
//!
//! Downloads come only from the project's release files on GitHub (`DOWNLOADS`), over
//! HTTPS, following redirects only to GitHub's asset hosts. `SHA256SUMS.txt` must carry a
//! minisign signature (`SHA256SUMS.txt.minisig`) by one of the two keys built into
//! featherplay (`Keys::release`), made for that version (`verify_sums`). The maintainer
//! signs it on their own PC, so someone who can only upload release files can't make
//! copies install anything. A release with no signature, a bad one, or one for another
//! version is never downloaded, and never installed unsigned instead. A setup whose sha256
//! doesn't match is deleted and the release is only announced.

use std::borrow::Cow;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use super::{Asset, Release};

/// Where every update download starts: the project's own release files.
pub const DOWNLOADS: &str = "https://github.com/candygoogy/featherplay/releases/download/";
/// The checksum file each release carries (`.github/workflows/release.yml`): `sha256sum`
/// lines for the exes, the setups, the AppImages, the Linux archives and THIRD_PARTY.md.
pub const SUMS: &str = "SHA256SUMS.txt";
/// `SUMS`'s minisign signature, made and uploaded by hand (`packaging/sign-release.sh`).
pub const SUMS_SIG: &str = "SHA256SUMS.txt.minisig";
/// What the signature's trusted comment says, the version after it: `featherplay v0.2.0`.
/// The comment is signed too, so an old release's files can't pass for a newer one's.
const SIGNED_FOR: &str = "featherplay v";
/// The public keys that sign releases: the main one, and the backup kept apart in case the
/// main one is lost. Either one's signature is enough. They stay in the app's folder
/// (`apps/featherplay/keys/`), where the signing scripts and RELEASING.md look for them.
const RELEASE_KEYS: [&str; 2] = [
    include_str!("../../../../apps/featherplay/keys/update.pub"),
    include_str!("../../../../apps/featherplay/keys/update-backup.pub"),
];
/// How the setup is started: no wizard, no message boxes, no reboot, and `/RELAUNCH`, which
/// the setup script reads to close featherplay first and start it again afterwards.
pub const SETUP_ARGS: [&str; 4] = [
    "/VERYSILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/RELAUNCH",
];
/// The folder in the cache that holds the downloaded setup and the setup's log.
const DIR: &str = "updates";
const SETUP_PREFIX: &str = "featherplay-setup-";
/// Far more than any setup (11 MB for 0.1.0) or checksum file; a larger reply is refused.
const MAX_SETUP: u64 = 256 * 1024 * 1024;
const MAX_SUMS: u64 = 64 * 1024;
/// A minisign signature is about 300 bytes.
const MAX_SIG: u64 = 4 * 1024;
/// A download that can't connect, or stops sending, for this long fails.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// GitHub sends release downloads on to a host under this domain
/// (`release-assets.githubusercontent.com` in Nov 2026).
const ASSET_DOMAIN: &str = ".githubusercontent.com";

/// The AppImage's file name on `arch`, the same for every release: the file a user keeps is
/// replaced in place, under its own name.
const APPIMAGE_PREFIX: &str = "featherplay-";
const APPIMAGE_SUFFIX: &str = ".AppImage";

/// The setup's file name for this `version` on `arch` (`std::env::consts::ARCH`):
/// `featherplay-setup-0.2.0.exe` on x64, `featherplay-setup-0.2.0-arm64.exe` on ARM64. No
/// setup for other architectures, or for a version that isn't digits and dots.
pub fn setup_name(version: &str, arch: &str) -> Option<String> {
    let suffix = match arch {
        "x86_64" => "",
        "aarch64" => "-arm64",
        _ => return None,
    };
    plain_version(version).then(|| format!("{SETUP_PREFIX}{version}{suffix}.exe"))
}

/// The AppImage's file name on `arch`: `featherplay-x86_64.AppImage`,
/// `featherplay-aarch64.AppImage` (packaging/linux/build-linux.sh). None for other
/// architectures, or for a version that isn't digits and dots.
pub fn appimage_name(version: &str, arch: &str) -> Option<String> {
    let known = matches!(arch, "x86_64" | "aarch64");
    (known && plain_version(version)).then(|| format!("{APPIMAGE_PREFIX}{arch}{APPIMAGE_SUFFIX}"))
}

/// The file that updates this copy, for `version` on `os` and `arch`
/// (`std::env::consts::OS` and `ARCH`): Windows' setup, or Linux's AppImage.
pub fn update_name(os: &str, version: &str, arch: &str) -> Option<String> {
    match os {
        "windows" => setup_name(version, arch),
        "linux" => appimage_name(version, arch),
        _ => None,
    }
}

fn plain_version(version: &str) -> bool {
    !version.is_empty()
        && version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && !version.starts_with('.')
        && !version.contains("..")
}

/// Whether `file` is named like a setup, an AppImage (`update_name`) or a package
/// (`package_name`), and nothing else: no path, no other characters.
fn update_file(file: &str) -> bool {
    let named = (file.starts_with(SETUP_PREFIX) && file.ends_with(".exe"))
        || (file.starts_with(APPIMAGE_PREFIX) && file.ends_with(APPIMAGE_SUFFIX))
        || (file.starts_with("featherplay_") && file.ends_with(".deb"))
        || (file.starts_with("featherplay-") && file.ends_with(".rpm"))
        || (file.starts_with("featherplay-") && file.ends_with(".x86_64.pisi"));
    named
        && !file.contains("..")
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
}

/// The sha256 (lower-case hex) `SHA256SUMS.txt` gives for `file`. Lines are `sha256sum`'s:
/// `<hex>  <name>`, or `<hex> *<name>` in binary mode. None if the file isn't listed, or is
/// listed with two different hashes.
pub fn parse_sums(text: &str, file: &str) -> Option<String> {
    let mut found: Option<String> = None;
    for line in text.lines() {
        let Some((hash, rest)) = line.trim_end().split_once(' ') else {
            continue;
        };
        let name = rest.strip_prefix([' ', '*']).unwrap_or(rest);
        if name != file || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let hash = hash.to_ascii_lowercase();
        match &found {
            Some(seen) if *seen != hash => return None,
            _ => found = Some(hash),
        }
    }
    found
}

/// Whether `exe` is the installed copy: `featherplay.exe` directly in `install_location`
/// (the uninstall key's `InstallLocation`, which Inno writes with a trailing backslash).
/// Compared without case, as Windows paths are.
pub fn is_installed(exe: &Path, install_location: &Path) -> bool {
    fn plain(p: &Path) -> String {
        let s = p.to_string_lossy().replace('/', "\\").to_lowercase();
        s.trim_end_matches('\\').to_string()
    }
    let named = exe
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("featherplay.exe"));
    let location = plain(install_location);
    named && !location.is_empty() && exe.parent().is_some_and(|dir| plain(dir) == location)
}

/// Whether this process is the installed copy (`is_installed`, read from the registry).
#[cfg(windows)]
pub fn installed() -> bool {
    let Some(location) = featherplay_platform::installer::install_location() else {
        return false;
    };
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    // The same form for both (`\\?\`, long names), when the paths exist.
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    is_installed(&canonical(&exe), &canonical(&location))
}

/// Whether this process updates in place: it runs from an AppImage it may replace
/// (`installer::appimage`). A copy from the .tar.gz or a distribution's package doesn't.
#[cfg(target_os = "linux")]
pub fn installed() -> bool {
    featherplay_platform::installer::appimage().is_some()
}

/// Whether this process updates in place: never on macOS yet, so a newer release is shown
/// with its page, as for a portable copy.
#[cfg(target_os = "macos")]
pub fn installed() -> bool {
    false
}

/// A package of featherplay that the system's package manager installed
/// (packaging/linux/). Its copy can't replace itself: the newer package is
/// downloaded and handed to the desktop's installer (`open_package`), or, with automatic
/// installs off, "Get it" downloads it in the browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Package {
    Deb,
    Rpm,
    Pisi,
}

/// The release package for this version and architecture. Pisi Linux has only an
/// x86_64 image. Never substitute another format or architecture.
pub fn package_name(package: Package, version: &str, arch: &str) -> Option<String> {
    let deb_arch = match arch {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        _ => return None,
    };
    if !plain_version(version) {
        return None;
    }
    Some(match package {
        Package::Deb => format!("featherplay_{version}_{deb_arch}.deb"),
        Package::Rpm => format!("featherplay-{version}.{arch}.rpm"),
        Package::Pisi if arch == "x86_64" => format!("featherplay-{version}.{arch}.pisi"),
        Package::Pisi => return None,
    })
}

/// The package `exe` came with: a `featherplay` beside which, at
/// `<prefix>/share/featherplay/package`, the package left its format (`deb`, `rpm` or `pisi`, for
/// `<prefix>/bin/featherplay`). None for any other copy, the AppImage's included, and for a
/// marker that says anything else.
pub fn package_at(exe: &Path) -> Option<Package> {
    if exe.file_name()? != "featherplay" {
        return None;
    }
    let prefix = exe.parent()?.parent()?;
    let marker = prefix.join("share").join("featherplay").join("package");
    // A line, not a file to read through: the marker is at most 5 bytes.
    let mut text = String::new();
    std::fs::File::open(marker)
        .ok()?
        .take(16)
        .read_to_string(&mut text)
        .ok()?;
    match text.trim() {
        "deb" => Some(Package::Deb),
        "rpm" => Some(Package::Rpm),
        "pisi" => Some(Package::Pisi),
        _ => None,
    }
}

/// The package this process came with (`package_at`), on Linux; never elsewhere.
pub fn package() -> Option<Package> {
    if cfg!(target_os = "linux") {
        std::env::current_exe()
            .ok()
            .and_then(|exe| package_at(&exe))
    } else {
        None
    }
}

/// The desktop MIME type, followed by its older alias where one exists.
pub fn package_mime_types(package: Package) -> &'static [&'static str] {
    match package {
        Package::Deb => &["application/vnd.debian.binary-package", "application/x-deb"],
        Package::Rpm => &["application/x-rpm", "application/x-redhat-package-manager"],
        Package::Pisi => &["application/x-pisi"],
    }
}

/// Desktop entries that open a package without installing it: archive managers, which show
/// its files. Their ids without `.desktop`, lower case, or the last part of a reverse-DNS id
/// (`org.gnome.FileRoller`).
const ARCHIVE_MANAGERS: &[&str] = &[
    "file-roller",
    "fileroller",
    "ark",
    "engrampa",
    "xarchiver",
    "squeeze",
    "lxqt-archiver",
    "xarchive",
];

/// Whether the desktop entry `id` (`org.gnome.Software.desktop`) installs a package it's
/// given: any entry but an archive manager (`ARCHIVE_MANAGERS`, PeaZip's), so an installer
/// featherplay has never heard of still counts.
pub fn installs_packages(id: &str) -> bool {
    let id = id.trim().to_ascii_lowercase();
    let id = id.strip_suffix(".desktop").unwrap_or(&id);
    if id.is_empty() || id.contains(|c: char| c.is_whitespace() || c == '/') {
        return false;
    }
    let last = id.rsplit('.').next().unwrap_or(id);
    let archiver = |name: &str| ARCHIVE_MANAGERS.contains(&name) || name.starts_with("peazip");
    !archiver(id) && !archiver(last)
}

/// The installer among the desktop's defaults for a package's MIME types
/// (`package_mime_types`, in order), if one installs packages (`installs_packages`).
pub fn pick_handler(defaults: &[String]) -> Option<&str> {
    defaults
        .iter()
        .map(|d| d.trim())
        .find(|d| installs_packages(d))
}

/// `word` as one word for a POSIX shell: as it is when it has only letters, digits and
/// `/._-+`, else in single quotes, a quote inside as `'\''`.
pub fn shell_quote(word: &str) -> Cow<'_, str> {
    let plain = !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-+".contains(&b));
    if plain {
        Cow::Borrowed(word)
    } else {
        Cow::Owned(format!("'{}'", word.replace('\'', r"'\''")))
    }
}

/// The command that installs the downloaded package at `path` by hand, for a desktop with no
/// installer for it. apt takes a file only as a path with a slash in it, so a relative one
/// starts with `./`; the path is quoted as one word (`shell_quote`).
pub fn install_command(package: Package, path: &str) -> String {
    install_command_with(package, path, |tool| {
        Path::new("/usr/bin").join(tool).exists()
    })
}

fn install_command_with(package: Package, path: &str, has: impl Fn(&str) -> bool) -> String {
    let tool = match package {
        Package::Deb => "sudo apt install",
        Package::Rpm => rpm_command(has),
        Package::Pisi => "sudo pisi install",
    };
    let path: Cow<str> = if path.starts_with('/') {
        Cow::Borrowed(path)
    } else {
        Cow::Owned(format!("./{path}"))
    };
    format!("{tool} {}", shell_quote(&path))
}

/// openSUSE has zypper. A system with both keeps dnf, as does one with neither.
fn rpm_command(has: impl Fn(&str) -> bool) -> &'static str {
    if !has("dnf") && has("zypper") {
        "sudo zypper install"
    } else {
        "sudo dnf install"
    }
}

/// Why `open_package` didn't hand the package on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The downloaded package is gone, or no longer matches its sha256.
    Gone(String),
    /// Nothing on the desktop installs packages of its kind.
    NoInstaller,
    /// The installer was there, but opening the package with it failed.
    Failed(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Gone(e) | OpenError::Failed(e) => f.write_str(e),
            OpenError::NoInstaller => f.write_str("no installer for packages on this desktop"),
        }
    }
}

/// Hands the downloaded package (checked again first) to the desktop's installer: the
/// default app for its MIME type, if that installs packages (`pick_handler`), opened with
/// `gio open` (`xdg-open` where there's no gio). Arguments only, no shell, and never root:
/// the installer asks for what it needs. featherplay keeps running.
#[cfg(target_os = "linux")]
pub fn open_package(cache: &Path, ready: &Ready, package: Package) -> Result<(), OpenError> {
    use featherplay_platform::open;

    let (path, _held) =
        checked(cache, ready, super::Kind::Package(package)).map_err(OpenError::Gone)?;
    let defaults: Vec<String> = package_mime_types(package)
        .iter()
        .filter_map(|mime| open::default_app(mime))
        .collect();
    let Some(handler) = pick_handler(&defaults) else {
        log!("update: no installer for packages (defaults: {defaults:?})");
        return Err(OpenError::NoInstaller);
    };
    log!("update: opening the package with {handler}");
    open::with_default_app(&path).map_err(OpenError::Failed)
}

/// No package is installed outside Linux: the file is checked, and the command offered, as
/// on a desktop with no installer (the app's tests).
#[cfg(not(target_os = "linux"))]
pub fn open_package(cache: &Path, ready: &Ready, package: Package) -> Result<(), OpenError> {
    checked(cache, ready, super::Kind::Package(package)).map_err(OpenError::Gone)?;
    Err(OpenError::NoInstaller)
}

/// Whether `exe` is the copy Scoop installed (`packaging/scoop/featherplay.json`): Scoop
/// keeps its apps in `…\scoop\apps\<name>\`, and updates them itself.
pub fn is_scoop(exe: &Path) -> bool {
    exe.to_string_lossy()
        .replace('/', "\\")
        .to_lowercase()
        .contains(r"\scoop\apps\featherplay\")
}

/// Whether this process is the copy Scoop installed (`is_scoop`).
pub fn scoop() -> bool {
    std::env::current_exe().is_ok_and(|exe| is_scoop(&exe))
}

/// The public keys a release's checksums must be signed with: `Keys::release` in the app,
/// test keys in tests.
pub struct Keys(Vec<minisign_verify::PublicKey>);

impl Keys {
    /// The two keys built into featherplay (`RELEASE_KEYS`).
    pub fn release() -> Keys {
        Keys::from_pub(&RELEASE_KEYS)
    }

    /// Keys from the text of minisign `.pub` files. One that doesn't read is left out, so
    /// it verifies nothing.
    pub fn from_pub(texts: &[&str]) -> Keys {
        let keys = texts
            .iter()
            .filter_map(|t| minisign_verify::PublicKey::decode(t).ok())
            .collect();
        Keys(keys)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Why a release's `SHA256SUMS.txt` isn't trusted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignatureError {
    /// The release has no `SHA256SUMS.txt.minisig`.
    Missing,
    /// The signature file isn't one.
    Unreadable,
    /// Signed with a key featherplay doesn't know.
    UnknownKey,
    /// Made with one of its keys, but not for this file (or damaged).
    Invalid,
    /// A valid signature, for another release: its trusted comment.
    WrongVersion(String),
}

impl std::fmt::Display for SignatureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SignatureError::Missing => write!(f, "the release has no {SUMS_SIG}"),
            SignatureError::Unreadable => write!(f, "{SUMS_SIG} isn't a minisign signature"),
            SignatureError::UnknownKey => {
                write!(f, "{SUMS} isn't signed with featherplay's keys")
            }
            SignatureError::Invalid => write!(f, "{SUMS}'s signature doesn't match it"),
            SignatureError::WrongVersion(comment) => {
                write!(f, "{SUMS} is signed for {comment:?}, not for this release")
            }
        }
    }
}

/// Whether `sums` (a release's `SHA256SUMS.txt`) is signed by `minisig` with one of `keys`,
/// for `version`: the signature's trusted comment must be exactly `featherplay v{version}`.
pub fn verify_sums(
    sums: &[u8],
    minisig: &str,
    version: &str,
    keys: &Keys,
) -> Result<(), SignatureError> {
    let sig =
        minisign_verify::Signature::decode(minisig).map_err(|_| SignatureError::Unreadable)?;
    // Made with one of the keys (its id matches), but not valid.
    let mut ours = false;
    for key in &keys.0 {
        // Prehashed signatures only: minisign 0.12 makes no others.
        match key.verify(sums, &sig, false) {
            Ok(()) => {
                // Read only now: until the signature checks out, the comment is anyone's.
                let comment = sig.trusted_comment();
                return match comment.strip_prefix(SIGNED_FOR) {
                    Some(v) if v == version => Ok(()),
                    _ => Err(SignatureError::WrongVersion(comment.to_string())),
                };
            }
            Err(minisign_verify::Error::UnexpectedKeyId) => {}
            Err(_) => ours = true,
        }
    }
    Err(if ours {
        SignatureError::Invalid
    } else {
        SignatureError::UnknownKey
    })
}

/// What to download for a release: its setup (or AppImage) for this OS and architecture,
/// its checksums, and their signature, if it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub version: String,
    pub setup: Asset,
    pub sums: Asset,
    pub sig: Option<Asset>,
}

/// The release's file for `os` and `arch` (`update_name`) and its `SHA256SUMS.txt`, if it
/// has both. A missing signature is still a plan: `fetch` refuses it, and says so.
pub fn plan(release: &Release, os: &str, arch: &str) -> Option<Plan> {
    plan_named(release, &update_name(os, &release.version, arch)?)
}

/// The release's file `name` (a setup, an AppImage or a package) and its checksums, if it
/// has both.
pub fn plan_named(release: &Release, name: &str) -> Option<Plan> {
    let find = |name: &str| release.assets.iter().find(|a| a.name == name).cloned();
    Some(Plan {
        version: release.version.clone(),
        setup: find(name)?,
        sums: find(SUMS)?,
        sig: find(SUMS_SIG),
    })
}

/// A downloaded setup whose sha256 matched: the version it installs, its file in
/// `{cache}/updates/`, its sha256, and whether that sha256 came from signed checksums.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ready {
    pub version: String,
    pub file: String,
    pub sha256: String,
    /// False for a setup 0.1.2 or older downloaded, checking only the sha256: it's never
    /// installed (`Stamp::pending`).
    #[serde(default)]
    pub signed: bool,
}

impl Ready {
    /// The setup's path; none if the stamp names anything but a setup in that folder.
    pub fn path(&self, cache: &Path) -> Option<PathBuf> {
        update_file(&self.file).then(|| dir(cache).join(&self.file))
    }

    /// The setup is still there, with the sha256 it was checked with.
    pub fn verified(&self, cache: &Path) -> bool {
        self.path(cache)
            .and_then(|p| sha256_file(&p).ok())
            .is_some_and(|h| h == self.sha256)
    }
}

fn dir(cache: &Path) -> PathBuf {
    cache.join(DIR)
}

/// Where downloads may come from: the project's release files (with GitHub's redirects), or
/// in tests (and the `update-test-server` feature's test server) a server on 127.0.0.1.
pub struct Origin {
    #[cfg(any(test, feature = "update-test-server"))]
    local: bool,
}

impl Origin {
    pub fn github() -> Origin {
        Origin {
            #[cfg(any(test, feature = "update-test-server"))]
            local: false,
        }
    }

    #[cfg(any(test, feature = "update-test-server"))]
    pub(crate) fn local() -> Origin {
        Origin { local: true }
    }

    /// The client for GitHub's API (`releases/latest`, the issue search): HTTPS only, or
    /// plain HTTP to the test server.
    pub fn api_client(&self, timeout: Duration) -> Result<reqwest::Client, String> {
        let builder = featherplay_proxy::client()
            .user_agent(concat!("featherplay/", env!("CARGO_PKG_VERSION")))
            .timeout(timeout);
        #[cfg(any(test, feature = "update-test-server"))]
        let builder = builder.https_only(!self.local);
        #[cfg(not(any(test, feature = "update-test-server")))]
        let builder = builder.https_only(true);
        builder.build().map_err(|e| format!("http client: {e}"))
    }

    /// A URL a download may start from.
    fn allows(&self, url: &str) -> bool {
        #[cfg(any(test, feature = "update-test-server"))]
        if self.local {
            return url.starts_with("http://127.0.0.1:");
        }
        super::under(url, DOWNLOADS)
    }

    fn client(&self) -> Result<reqwest::Client, String> {
        let builder = featherplay_proxy::client()
            .user_agent(concat!("featherplay/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT);
        #[cfg(any(test, feature = "update-test-server"))]
        if self.local {
            return builder
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| format!("http client: {e}"));
        }
        builder
            .https_only(true)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() < 5 && redirect_target(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.error("redirect away from GitHub refused")
                }
            }))
            .build()
            .map_err(|e| format!("http client: {e}"))
    }
}

/// Where GitHub may send a release download: its asset hosts, or the project's releases.
fn redirect_target(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && (url.as_str().starts_with(DOWNLOADS)
            || url.host_str().is_some_and(|h| h.ends_with(ASSET_DOMAIN)))
}

/// Why a download gave no setup: `Refused` is final for that release (a checksum that
/// doesn't match, a file the checksums don't list, a URL off the project's releases, a
/// version that isn't newer); `Unverified` too (checksums not signed for it with
/// featherplay's keys); `Failed` may work later (the network, the disk).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    Refused(String),
    Unverified(SignatureError),
    Failed(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Refused(e) | FetchError::Failed(e) => f.write_str(e),
            FetchError::Unverified(e) => write!(f, "not verified: {e}"),
        }
    }
}

/// Downloads the release's checksums and their signature, checks the signature with `keys`
/// (`verify_sums`), then downloads the setup into `{cache}/updates/` and checks its sha256.
/// Nothing is written before the signature is checked; on a mismatch, or any failure, the
/// partial file is deleted. Only a release newer than the running one is downloaded.
pub async fn fetch(
    cache: &Path,
    plan: &Plan,
    origin: &Origin,
    keys: &Keys,
) -> Result<Ready, FetchError> {
    use FetchError::{Failed, Refused, Unverified};
    if !super::is_newer(&plan.version, super::CURRENT) {
        return Err(Refused(format!(
            "{} isn't newer than {}",
            plan.version,
            super::CURRENT
        )));
    }
    let sig = plan
        .sig
        .as_ref()
        .ok_or(Unverified(SignatureError::Missing))?;
    for url in [&plan.sums.url, &sig.url, &plan.setup.url] {
        if !origin.allows(url) {
            return Err(Refused(format!("not a featherplay release file: {url}")));
        }
    }
    let http = origin.client().map_err(Failed)?;
    let sums = small_text(&http, origin, &plan.sums.url, MAX_SUMS)
        .await
        .map_err(Failed)?;
    let minisig = small_text(&http, origin, &sig.url, MAX_SIG)
        .await
        .map_err(Failed)?;
    verify_sums(sums.as_bytes(), &minisig, &plan.version, keys).map_err(Unverified)?;
    let expected = parse_sums(&sums, &plan.setup.name)
        .ok_or_else(|| Refused(format!("{SUMS} has no sha256 for {}", plan.setup.name)))?;
    let ready = Ready {
        version: plan.version.clone(),
        file: plan.setup.name.clone(),
        sha256: expected,
        signed: true,
    };
    let dest = ready
        .path(cache)
        .ok_or_else(|| Refused(format!("not a setup's name: {}", plan.setup.name)))?;
    let part = dest.with_file_name(format!("{}.part", ready.file));
    let folder = dir(cache);
    on_disk(move || std::fs::create_dir_all(folder))
        .await
        .map_err(|e| Failed(format!("creating the updates folder: {}", e.kind())))?;
    let result = async {
        let actual = download(&http, origin, &plan.setup.url, &part)
            .await
            .map_err(Failed)?;
        if actual != ready.sha256 {
            return Err(Refused(format!(
                "sha256 mismatch for {}: expected {}, got {actual}",
                ready.file, ready.sha256
            )));
        }
        let (from, to) = (part.clone(), dest.clone());
        on_disk(move || {
            let _ = std::fs::remove_file(&to);
            std::fs::rename(from, to)
        })
        .await
        .map_err(|e| Failed(format!("moving the setup into place: {}", e.kind())))
    }
    .await;
    if result.is_err() {
        let _ = on_disk(move || std::fs::remove_file(part)).await;
    }
    result.map(|()| ready)
}

/// A file operation on the blocking pool, as `tokio::fs` runs it, through the controller's
/// one compiled blocking task (`task::blocking`).
async fn on_disk(op: impl FnOnce() -> io::Result<()> + Send + 'static) -> io::Result<()> {
    crate::task::blocking(op)
        .await
        .unwrap_or_else(|_| Err(io::Error::other("background task failed")))
}

async fn get(
    http: &reqwest::Client,
    origin: &Origin,
    url: &str,
    max: u64,
) -> Result<reqwest::Response, String> {
    if !origin.allows(url) {
        return Err(format!("not a featherplay release file: {url}"));
    }
    let resp = http
        .get(url)
        .send()
        .await
        .map_err(|e| format!("request: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("HTTP {} for {url}", status.as_u16()));
    }
    if resp.content_length().is_some_and(|n| n > max) {
        return Err(format!("{url} is larger than expected"));
    }
    Ok(resp)
}

/// A small text file (the checksums, their signature), at most `max` bytes.
async fn small_text(
    http: &reqwest::Client,
    origin: &Origin,
    url: &str,
    max: u64,
) -> Result<String, String> {
    let mut resp = get(http, origin, url, max).await?;
    let mut body = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("reading {url}: {e}"))?
    {
        body.extend_from_slice(&chunk);
        if body.len() as u64 > max {
            return Err(format!("{url} is larger than expected"));
        }
    }
    String::from_utf8(body).map_err(|_| format!("{url} isn't text"))
}

/// Streams `url` into `dest`, at most `MAX_SETUP` bytes; gives the sha256 of what arrived.
async fn download(
    http: &reqwest::Client,
    origin: &Origin,
    url: &str,
    dest: &Path,
) -> Result<String, String> {
    let mut resp = get(http, origin, url, MAX_SETUP).await?;
    let mut file = tokio::fs::File::create(dest)
        .await
        .map_err(|e| format!("creating the download file: {}", e.kind()))?;
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("reading {url}: {e}"))?
    {
        done += chunk.len() as u64;
        if done > MAX_SETUP {
            return Err(format!("{url} is larger than expected"));
        }
        hasher.update(&chunk);
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("writing the download: {}", e.kind()))?;
    }
    file.flush()
        .await
        .map_err(|e| format!("writing the download: {}", e.kind()))?;
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_file(path: &Path) -> io::Result<String> {
    sha256_of(&mut open_held(path)?)
}

/// Opens a downloaded file to read it. On Windows it's shared for reading only: while the
/// handle is open, no other program can write, rename or delete the file, so what was
/// checked through it is what starts.
fn open_held(path: &Path) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        options.share_mode(FILE_SHARE_READ);
    }
    options.open(path)
}

fn sha256_of(file: &mut std::fs::File) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// Deletes the setups or AppImages (and partial downloads) in `{cache}/updates/` other than
/// `keep`'s, and setup logs older than the last attempt. Only plain files named like one.
pub fn clean(cache: &Path, keep: Option<&Ready>) {
    #[cfg(windows)]
    let latest = if plain_directory(cache) && plain_directory(&dir(cache)) {
        last_log(cache)
    } else {
        0
    };
    let Ok(entries) = std::fs::read_dir(dir(cache)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let is_file = entry.file_type().is_ok_and(|t| t.is_file());
        #[cfg(windows)]
        if is_file && setup_log_number(&name).is_some_and(|id| id < latest) {
            // An earlier setup may still hold its log. Try again on the next cleanup.
            let _ = std::fs::remove_file(entry.path());
            continue;
        }
        let ours = update_file(name.strip_suffix(".part").unwrap_or(&name));
        if !is_file || !ours || keep.is_some_and(|r| r.file == name) {
            continue;
        }
        if let Err(e) = std::fs::remove_file(entry.path()) {
            log!("removing an old update: {}", e.kind());
        }
    }
}

#[cfg(windows)]
fn plain_directory(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    path.symlink_metadata()
        .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
}

fn setup_log_number(name: &str) -> Option<u64> {
    let id = name.strip_prefix(SETUP_PREFIX)?.strip_suffix(".log")?;
    let number = id.parse::<u64>().ok()?;
    (number > 0 && number.to_string() == id).then_some(number)
}

fn last_log(cache: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir(cache)) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|entry| setup_log_number(entry.file_name().to_str()?))
        .max()
        .unwrap_or(0)
}

// Reserve a fresh log before the player quits. A lock on a previous log
// would otherwise stop Inno before it can even run the relaunch code.
#[cfg(any(windows, test))]
fn new_setup_log(cache: &Path) -> io::Result<PathBuf> {
    let mut id = last_log(cache);
    loop {
        id = id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("too many setup logs"))?;
        let path = dir(cache).join(format!("{SETUP_PREFIX}{id}.log"));
        match std::fs::File::create_new(&path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            result => return result.map(|_| path),
        }
    }
}

/// Read the last attempt, including the fixed log used by older players.
pub fn install_log_tail(cache: &Path, n: usize) -> Vec<String> {
    let path = match last_log(cache) {
        0 => dir(cache).join("install.log"),
        id => dir(cache).join(format!("{SETUP_PREFIX}{id}.log")),
    };
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..]
        .iter()
        .map(|l| l.trim_end().to_string())
        .collect()
}

/// The downloaded file's path, once it's checked again, and the handle it was checked
/// through: held until the file has started, it keeps the file as checked (`open_held`).
fn checked(
    cache: &Path,
    ready: &Ready,
    kind: super::Kind,
) -> Result<(PathBuf, std::fs::File), String> {
    if !ready.signed || !kind.accepts(ready) {
        return Err("wrong update for this installation".into());
    }
    let path = ready
        .path(cache)
        .ok_or_else(|| format!("not a setup's name: {}", ready.file))?;
    let gone = || format!("{} is gone or no longer matches its sha256", ready.file);
    let mut file = open_held(&path).map_err(|_| gone())?;
    if sha256_of(&mut file).ok().as_deref() != Some(ready.sha256.as_str()) {
        return Err(gone());
    }
    Ok((path, file))
}

/// Start the verified setup with its own log. featherplay quits right after.
#[cfg(windows)]
pub fn launch(cache: &Path, ready: &Ready) -> Result<(), String> {
    use std::process::Command;

    // Held until the setup has started.
    let (path, _held) = checked(cache, ready, super::Kind::Installed)?;
    let log = new_setup_log(cache).map_err(|e| format!("creating the setup log: {}", e.kind()))?;
    let command = || {
        let mut c = Command::new(&path);
        c.args(SETUP_ARGS).arg(format!("/LOG={}", log.display()));
        c
    };
    // Out of featherplay's job, so it outlives featherplay.
    featherplay_platform::installer::start_setup(command)
        .map_err(|e| format!("starting {}: {}", ready.file, e.kind()))
}

/// Replaces the AppImage this copy runs from with the downloaded one (`replace_appimage`),
/// then starts it once featherplay has quit, which it does right after.
#[cfg(target_os = "linux")]
pub fn launch(cache: &Path, ready: &Ready) -> Result<(), String> {
    use featherplay_platform::installer;

    let image = installer::appimage().ok_or("this copy doesn't run from an AppImage")?;
    replace_appimage(cache, ready, &image)?;
    installer::start_setup(|| installer::appimage_command(&image))
        .map_err(|e| format!("starting {}: {}", image.display(), e.kind()))
}

/// Never reached on macOS, which doesn't update in place (`installed` is false).
#[cfg(target_os = "macos")]
pub fn launch(_cache: &Path, _ready: &Ready) -> Result<(), String> {
    Err("featherplay doesn't update itself on macOS yet".into())
}

/// Puts the downloaded AppImage (checked again first) in place of `image`, all at once
/// (`installer::replace_file`): the copy's sha256 must be the one the signed checksums
/// gave, or `image` stays as it was.
#[cfg(target_os = "linux")]
pub fn replace_appimage(cache: &Path, ready: &Ready, image: &Path) -> Result<(), String> {
    // The copy is hashed again as it's made, so the handle needn't be held.
    let (path, _) = checked(cache, ready, super::Kind::Installed)?;
    featherplay_platform::installer::replace_file(image, |out| {
        let mut file = std::fs::File::open(&path)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            io::Write::write_all(out, &buf[..n])?;
        }
        if hex(&hasher.finalize()) == ready.sha256 {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the copy doesn't match its sha256",
            ))
        }
    })
    .map_err(|e| format!("replacing {}: {e}", image.display()))
}

#[cfg(test)]
pub(super) mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    /// While the checked setup's handle is held, another program can't swap the file.
    #[cfg(windows)]
    #[test]
    fn a_held_setup_cant_be_changed_renamed_or_deleted() {
        let home = crate::test_home("update-held");
        std::fs::create_dir_all(&*home).unwrap();
        let path = home.join("featherplay-setup.exe");
        std::fs::write(&path, b"setup").unwrap();
        let mut held = open_held(&path).unwrap();
        assert!(sha256_of(&mut held).is_ok());
        assert!(std::fs::write(&path, b"other").is_err());
        assert!(std::fs::rename(&path, home.join("moved.exe")).is_err());
        assert!(std::fs::remove_file(&path).is_err());
        assert!(std::fs::read(&path).is_ok(), "others still read it");
        drop(held);
        assert!(std::fs::write(&path, b"other").is_ok());
    }

    pub(crate) const SETUP: &[u8] = b"not really a setup, but bytes to check";

    /// Answers each GET with `route(path)`, one connection at a time.
    pub(crate) fn serve(route: impl Fn(&str) -> (u16, Vec<u8>) + Send + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                    loop {
                        let mut h = String::new();
                        if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                            break;
                        }
                    }
                    let (status, body) = route(&path);
                    let head = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n",
                        body.len()
                    );
                    if stream.write_all(head.as_bytes()).is_err()
                        || stream.write_all(&body).is_err()
                    {
                        break;
                    }
                }
            }
        });
        base
    }

    /// 9.0.0's `SHA256SUMS.txt` (`SETUP`'s sha256 for its x64 and ARM64 setups), signed with the test
    /// main key for `featherplay v9.0.0` (`tests/fixtures/signing/`).
    pub(crate) const SIGNED_SUMS: &[u8] =
        include_bytes!("../../tests/fixtures/signing/SHA256SUMS.txt");
    pub(crate) const BY_MAIN: &[u8] = include_bytes!("../../tests/fixtures/signing/main.minisig");
    const BY_UNKNOWN: &[u8] = include_bytes!("../../tests/fixtures/signing/unknown.minisig");

    /// The test main and backup keys, in place of featherplay's.
    pub(crate) fn test_keys() -> Keys {
        Keys::from_pub(&[
            include_str!("../../tests/fixtures/signing/test-main.pub"),
            include_str!("../../tests/fixtures/signing/test-backup.pub"),
        ])
    }

    fn plan(base: &str) -> Plan {
        let asset = |name: &str| Asset {
            name: name.into(),
            url: format!("{base}/{name}"),
        };
        Plan {
            version: "9.0.0".into(),
            setup: asset("featherplay-setup-9.0.0.exe"),
            sums: asset(SUMS),
            sig: Some(asset(SUMS_SIG)),
        }
    }

    /// The release's files, `sig` as its signature, and `setup` as its setup.
    fn release_files(sig: &'static [u8], setup: &'static [u8]) -> String {
        serve(move |path| match path {
            "/SHA256SUMS.txt" => (200, SIGNED_SUMS.to_vec()),
            "/SHA256SUMS.txt.minisig" => (200, sig.to_vec()),
            "/featherplay-setup-9.0.0.exe" => (200, setup.to_vec()),
            _ => (404, Vec::new()),
        })
    }

    #[tokio::test]
    async fn a_setup_that_matches_its_checksum_is_kept() {
        let cache = crate::test_home("updates-match");
        let base = release_files(BY_MAIN, SETUP);

        let ready = fetch(&cache, &plan(&base), &Origin::local(), &test_keys())
            .await
            .unwrap();

        assert_eq!(ready.version, "9.0.0");
        assert_eq!(ready.file, "featherplay-setup-9.0.0.exe");
        let path = ready.path(&cache).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), SETUP);
        assert!(ready.verified(&cache));
        assert!(
            !path
                .with_file_name("featherplay-setup-9.0.0.exe.part")
                .exists()
        );
        std::fs::remove_dir_all(&cache).unwrap();
    }

    /// What a refused `fetch` gives: this error, or a refusal whose text holds this.
    enum Refusal {
        Is(FetchError),
        Says(&'static str),
    }

    /// Each refusal downloads nothing: no `updates` folder is made.
    #[tokio::test]
    async fn a_refused_release_downloads_nothing() {
        let unsigned = |p: &mut Plan| p.sig = None;
        let as_is = |_: &mut Plan| {};
        let not_newer = |p: &mut Plan| {
            *p = plan("http://127.0.0.1:9");
            p.version = super::super::CURRENT.into();
        };
        // The signed checksums list the x64 and ARM64 setups, not this one.
        let unlisted = |p: &mut Plan| p.setup.name = "featherplay-setup-9.0.1.exe".into();
        type Change = fn(&mut Plan);
        let cases: [(&str, &'static [u8], Change, Refusal); 4] = [
            (
                "a release without a signature",
                BY_MAIN,
                unsigned,
                Refusal::Is(FetchError::Unverified(SignatureError::Missing)),
            ),
            (
                "checksums signed with another key",
                BY_UNKNOWN,
                as_is,
                Refusal::Is(FetchError::Unverified(SignatureError::UnknownKey)),
            ),
            (
                "a version not newer than this one",
                BY_MAIN,
                not_newer,
                Refusal::Says("isn't newer"),
            ),
            (
                "a setup missing from the checksums",
                BY_MAIN,
                unlisted,
                Refusal::Says("no sha256"),
            ),
        ];
        let cache = crate::test_home("updates-refused");
        for (label, sig, change, want) in cases {
            let base = release_files(sig, SETUP);
            let mut p = plan(&base);
            change(&mut p);

            let err = fetch(&cache, &p, &Origin::local(), &test_keys())
                .await
                .unwrap_err();

            match want {
                Refusal::Is(want) => assert_eq!(err, want, "{label}"),
                Refusal::Says(text) => assert!(
                    matches!(&err, FetchError::Refused(e) if e.contains(text)),
                    "{label}: {err}"
                ),
            }
            assert!(
                !cache.join("updates").exists(),
                "{label}: nothing downloaded"
            );
        }
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[tokio::test]
    async fn a_setup_that_does_not_match_is_deleted() {
        let cache = crate::test_home("updates-mismatch");
        let base = release_files(BY_MAIN, b"something else");

        let err = fetch(&cache, &plan(&base), &Origin::local(), &test_keys())
            .await
            .unwrap_err();

        assert!(
            matches!(&err, FetchError::Refused(e) if e.contains("sha256 mismatch")),
            "{err}"
        );
        let left: Vec<_> = std::fs::read_dir(cache.join("updates"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert!(left.is_empty(), "left behind: {left:?}");
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[tokio::test]
    async fn a_url_off_the_projects_releases_is_refused() {
        let cache = crate::test_home("updates-elsewhere");
        let mut p = plan("https://example.com/candygoogy/featherplay/releases/download/v9.0.0");
        p.sums.url = "https://example.com/SHA256SUMS.txt".into();

        let err = fetch(&cache, &p, &Origin::github(), &test_keys())
            .await
            .unwrap_err();

        assert!(
            matches!(&err, FetchError::Refused(e) if e.contains("not a featherplay release file")),
            "{err}"
        );
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn a_release_url_that_climbs_out_of_the_projects_releases_is_refused() {
        let gh = Origin::github();
        assert!(gh.allows(&format!("{DOWNLOADS}v0.2.0/SHA256SUMS.txt")));
        assert!(!gh.allows(&format!("{DOWNLOADS}../../../../someone/else/x.exe")));
        assert!(!gh.allows(&format!("{DOWNLOADS}%2e%2e/%2e%2e/%2e%2e/%2e%2e/x/y/z.exe")));
        assert!(!gh.allows(&DOWNLOADS.replace("https", "http")));
    }

    #[test]
    fn github_downloads_and_asset_hosts_are_the_only_redirects() {
        let ok = |u: &str| redirect_target(&reqwest::Url::parse(u).unwrap());
        assert!(ok(
            "https://release-assets.githubusercontent.com/github-production-release-asset/1/2"
        ));
        assert!(ok(
            "https://github.com/candygoogy/featherplay/releases/download/v0.2.0/SHA256SUMS.txt"
        ));
        assert!(!ok("http://release-assets.githubusercontent.com/x"));
        assert!(!ok(
            "https://github.com/someone/else/releases/download/v1/x.exe"
        ));
        assert!(!ok("https://githubusercontent.com.example.net/x"));
    }

    #[test]
    fn each_setup_log_is_new_and_only_the_latest_is_reported() {
        let cache = crate::test_home("setup-logs");
        let folder = dir(&cache);
        std::fs::create_dir_all(&folder).unwrap();
        let old = folder.join("install.log");
        std::fs::write(&old, "previous").unwrap();
        assert_eq!(install_log_tail(&cache, 1), ["previous"]);
        let other = folder.join("install-20261101.log");
        std::fs::write(&other, "keep").unwrap();
        let ninth = folder.join("featherplay-setup-9.log");
        std::fs::write(&ninth, "ninth").unwrap();
        #[cfg(windows)]
        let held = open_held(&ninth).unwrap();
        let tenth = new_setup_log(&cache).unwrap();
        assert_eq!(tenth, folder.join("featherplay-setup-10.log"));
        assert!(!update_file("featherplay-setup-10.log"));
        std::fs::write(&tenth, "start\nend").unwrap();
        assert_eq!(install_log_tail(&cache, 1), ["end"]);
        let latest = new_setup_log(&cache).unwrap();
        assert_eq!(latest, folder.join("featherplay-setup-11.log"));
        assert!(install_log_tail(&cache, 1).is_empty());
        let directory = folder.join("featherplay-setup-99.log");
        std::fs::create_dir(&directory).unwrap();
        clean(&cache, None);
        #[cfg(windows)]
        {
            assert!(ninth.is_file() && !tenth.exists());
            drop(held);
            clean(&cache, None);
            assert!(!ninth.exists());
        }
        #[cfg(not(windows))]
        assert!(ninth.is_file() && tenth.is_file());
        assert!(latest.is_file() && directory.is_dir());
        assert_eq!(std::fs::read(&old).unwrap(), b"previous");
        assert_eq!(std::fs::read(other).unwrap(), b"keep");
        assert_eq!(
            new_setup_log(&cache).unwrap(),
            folder.join("featherplay-setup-12.log")
        );

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;

            let shared = cache.join("shared");
            let logs = dir(&shared);
            std::fs::create_dir_all(&logs).unwrap();
            let marker = logs.join("featherplay-setup-1.log");
            std::fs::write(&marker, "other program").unwrap();
            std::fs::write(logs.join("featherplay-setup-2.log"), "new").unwrap();
            let alias = cache.join("alias");
            for (link, target) in [(alias.clone(), shared), (dir(&alias), logs)] {
                std::fs::create_dir_all(link.parent().unwrap()).unwrap();
                let status = std::process::Command::new("powershell.exe")
                    .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                    .args(["-NoProfile", "-NonInteractive", "-Command",
                        "New-Item -ItemType Junction -Path $env:TEST_LINK -Target $env:TEST_OTHER -ErrorAction Stop | Out-Null"])
                    .env("TEST_LINK", &link)
                    .env("TEST_OTHER", &target)
                    .status().unwrap();
                assert!(status.success());
                clean(&alias, None);
                assert_eq!(std::fs::read(&marker).unwrap(), b"other program");
                std::fs::remove_dir(link).unwrap();
            }
        }
    }

    #[test]
    fn old_setups_are_cleaned_and_the_ready_one_kept() {
        let cache = crate::test_home("updates-clean");
        let dir = cache.join("updates");
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "featherplay-setup-0.1.5.exe",
            "featherplay-setup-0.2.0.exe",
            "featherplay-setup-0.2.0.exe.part",
            "featherplay-x86_64.AppImage.part",
            "featherplay_0.1.9_amd64.deb",
            "featherplay-0.1.9.x86_64.rpm.part",
            "featherplay-0.1.9.x86_64.pisi",
            "install.log",
        ] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let ready = Ready {
            version: "0.2.0".into(),
            file: "featherplay-setup-0.2.0.exe".into(),
            sha256: String::new(),
            signed: true,
        };

        clean(&cache, Some(&ready));

        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["featherplay-setup-0.2.0.exe", "install.log"]);
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_cleanup_error_leaves_the_local_filename_out_of_the_log() {
        use crate::diagnostics;
        use std::os::windows::fs::OpenOptionsExt;
        let cache = crate::test_home("updates-locked");
        let dir = cache.join("updates");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("featherplay-InventedName.rpm");
        std::fs::write(&path, b"old").unwrap();
        let _held = std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(path)
            .unwrap();
        diagnostics::init(&cache).unwrap();
        clean(&cache, None);
        diagnostics::flush();
        let text = std::fs::read_to_string(&diagnostics::log_files(&cache)[0]).unwrap();
        assert!(text.contains("removing an old update"));
        assert!(!text.contains("InventedName"));
    }

    /// A package's copy is known by the marker beside its binary, and nothing else is.
    #[test]
    fn a_package_is_known_by_its_marker() {
        let root = crate::test_home("updates-package");
        let exe = root.join("usr").join("bin").join("featherplay");
        let marker = root
            .join("usr")
            .join("share")
            .join("featherplay")
            .join("package");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"").unwrap();
        assert_eq!(package_at(&exe), None, "no marker");
        let cases: [(&[u8], Option<Package>); 7] = [
            (b"deb\n", Some(Package::Deb)),
            (b"rpm\n", Some(Package::Rpm)),
            (b"rpm", Some(Package::Rpm)),
            (b"pisi\n", Some(Package::Pisi)),
            (b"tar\n", None),
            (b"", None),
            (b"deb deb deb deb deb", None),
        ];
        for (text, want) in cases {
            std::fs::write(&marker, text).unwrap();
            assert_eq!(
                package_at(&exe),
                want,
                "{:?}",
                String::from_utf8_lossy(text)
            );
        }
        std::fs::write(&marker, b"deb\n").unwrap();
        // Only a `featherplay` beside it: not a renamed copy, not another program.
        let other = exe.with_file_name("featherplay-dev");
        assert_eq!(package_at(&other), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_package_is_kept_under_its_own_name() {
        let cache = Path::new("/cache");
        for (package, arch) in [
            (Package::Deb, "x86_64"),
            (Package::Deb, "aarch64"),
            (Package::Rpm, "x86_64"),
            (Package::Rpm, "aarch64"),
            (Package::Pisi, "x86_64"),
        ] {
            let file = package_name(package, "0.11.0", arch).unwrap();
            let r = Ready {
                version: "0.11.0".into(),
                file: file.clone(),
                sha256: String::new(),
                signed: true,
            };
            assert_eq!(r.path(cache), Some(cache.join("updates").join(&file)));
        }
    }

    /// The desktop's default counts unless it's an archive manager, which would show the
    /// package's files; the first default that installs wins.
    #[test]
    fn an_installer_is_any_default_but_an_archive_manager() {
        let pick = |defaults: &[&str]| {
            let defaults: Vec<String> = defaults.iter().map(|d| d.to_string()).collect();
            pick_handler(&defaults).map(str::to_string)
        };
        assert_eq!(package_mime_types(Package::Pisi), ["application/x-pisi"]);
        for installer in [
            "org.gnome.Software.desktop",
            "gnome-software-local-file-packagekit.desktop",
            "snap-store_ubuntu-software-local-file.desktop",
            "org.kde.discover.desktop",
            "gdebi.desktop",
            "qapt-deb-installer.desktop",
            "packagemanager-helper.desktop",
            "captain.desktop",
            "some-new-installer.desktop",
        ] {
            assert_eq!(pick(&[installer]).as_deref(), Some(installer));
        }
        for archiver in [
            "org.gnome.FileRoller.desktop",
            "file-roller.desktop",
            "org.kde.ark.desktop",
            "engrampa.desktop",
            "xarchiver.desktop",
            "peazip-extract-here.desktop",
            "",
            "two words.desktop",
        ] {
            assert_eq!(pick(&[archiver]), None, "{archiver:?}");
        }
        assert_eq!(
            pick(&["org.gnome.FileRoller.desktop", "org.gnome.Software.desktop"]).as_deref(),
            Some("org.gnome.Software.desktop"),
            "the alias's installer"
        );
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn the_command_installs_the_downloaded_package_by_its_path() {
        let cases: &[(Package, &[&str], &str, &str)] = &[
            (
                Package::Deb,
                &[],
                "/home/sam/.cache/featherplay/updates/featherplay_0.11.0_amd64.deb",
                "sudo apt install /home/sam/.cache/featherplay/updates/featherplay_0.11.0_amd64.deb",
            ),
            (
                Package::Rpm,
                &["dnf"],
                "/home/sam/My cache/featherplay-0.11.0.x86_64.rpm",
                "sudo dnf install '/home/sam/My cache/featherplay-0.11.0.x86_64.rpm'",
            ),
            (
                Package::Rpm,
                &["zypper"],
                "/home/sam/My cache/featherplay-0.11.0.x86_64.rpm",
                "sudo zypper install '/home/sam/My cache/featherplay-0.11.0.x86_64.rpm'",
            ),
            (
                Package::Pisi,
                &[],
                "/home/sam/My cache/featherplay-0.13.0.x86_64.pisi",
                "sudo pisi install '/home/sam/My cache/featherplay-0.13.0.x86_64.pisi'",
            ),
            (
                Package::Deb,
                &[],
                "/home/o'neil/featherplay_0.11.0_amd64.deb",
                r"sudo apt install '/home/o'\''neil/featherplay_0.11.0_amd64.deb'",
            ),
            (
                Package::Deb,
                &[],
                "featherplay_0.11.0_amd64.deb",
                "sudo apt install ./featherplay_0.11.0_amd64.deb",
            ),
            (
                Package::Rpm,
                &["dnf"],
                "/tmp/$(reboot)/`id`;x.rpm",
                "sudo dnf install '/tmp/$(reboot)/`id`;x.rpm'",
            ),
            (
                Package::Rpm,
                &["zypper"],
                "/tmp/$(reboot)/`id`;x.rpm",
                "sudo zypper install '/tmp/$(reboot)/`id`;x.rpm'",
            ),
        ];
        for &(package, tools, path, want) in cases {
            assert_eq!(
                install_command_with(package, path, |tool| tools.contains(&tool)),
                want
            );
        }
    }

    #[test]
    fn opensuse_installs_the_rpm_with_zypper_and_others_with_dnf() {
        for (tools, want) in [
            (&["zypper"][..], "sudo zypper install"),
            (&["dnf"], "sudo dnf install"),
            (&["dnf", "zypper"], "sudo dnf install"),
            (&[], "sudo dnf install"),
        ] {
            assert_eq!(rpm_command(|tool| tools.contains(&tool)), want);
        }
    }

    /// The words a POSIX shell reads from `line`: blanks split them, single quotes hold
    /// anything but a quote, and a backslash outside them escapes the next character. None
    /// for an unclosed quote, or anything the shell would expand or treat as an operator.
    fn shell_words(line: &str) -> Option<Vec<String>> {
        let mut words = Vec::new();
        let mut word: Option<String> = None;
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            match c {
                ' ' => words.extend(word.take()),
                '\'' => {
                    let w = word.get_or_insert_with(String::new);
                    loop {
                        match chars.next()? {
                            '\'' => break,
                            c => w.push(c),
                        }
                    }
                }
                '\\' => word.get_or_insert_with(String::new).push(chars.next()?),
                c if "$`\"*?[]#~=%;&|<>(){}!\t\n".contains(c) => return None,
                c => word.get_or_insert_with(String::new).push(c),
            }
        }
        words.extend(word);
        Some(words)
    }

    proptest::proptest! {
        /// Whatever the path (spaces, quotes, `$()`, backticks, any Unicode), the command is
        /// four words to a shell, the last exactly the path (with `./` before a relative
        /// one): nothing in it runs, expands or splits.
        #[test]
        fn the_command_quotes_any_path_as_one_word(
            path in proptest::string::string_regex("[ -~é€\u{3000}-\u{30ff}\t\n]{0,40}").unwrap(),
            format in 0..4u8,
        ) {
            let (package, tools, tool): (Package, &[&str], &str) = match format {
                0 => (Package::Deb, &[], "apt"),
                1 => (Package::Rpm, &["dnf"], "dnf"),
                2 => (Package::Rpm, &["zypper"], "zypper"),
                _ => (Package::Pisi, &[], "pisi"),
            };
            let line = install_command_with(package, &path, |name| tools.contains(&name));
            let words = shell_words(&line).expect("parses as plain words");
            let want = if path.starts_with('/') { path.clone() } else { format!("./{path}") };
            proptest::prop_assert_eq!(words, vec!["sudo".to_string(), tool.into(), "install".into(), want]);
        }
    }

    #[test]
    fn a_stamp_naming_another_file_has_no_path() {
        let cache = Path::new("D:/cache");
        for file in [
            "..\\featherplay.exe",
            "featherplay-setup-0.2.0.exe\\..\\..\\x.exe",
            "featherplay-setup-0.2.0.bat",
            "other.exe",
            "featherplay-x/../../x.AppImage",
            "featherplay-x86_64 .AppImage",
            "../featherplay-x86_64.AppImage",
            "other.AppImage",
            "featherplay_0.2.0_amd64.deb/../../x.deb",
            "featherplay_0.2.0 amd64.deb",
            "other_0.2.0_amd64.deb",
            "featherplay-0.2.0.x86_64.rpm;rm",
            "featherplay-../bad.x86_64.pisi",
            "featherplay-0.2.0.aarch64.pisi",
        ] {
            let r = Ready {
                version: "0.2.0".into(),
                file: file.into(),
                sha256: String::new(),
                signed: true,
            };
            assert_eq!(r.path(cache), None, "{file}");
        }
    }
}
