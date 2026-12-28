#[cfg(any(windows, target_os = "linux"))]
use super::install::tests::{BY_MAIN, SETUP, SIGNED_SUMS, serve};
use super::*;

/// `releases/latest` for 9.0.0, its files on the project's releases, as GitHub gives;
/// `signed`: with `SHA256SUMS.txt.minisig`. Windows and Linux: macOS has no release file to
/// update to yet.
#[cfg(any(windows, target_os = "linux"))]
fn reply(signed: bool) -> Vec<u8> {
    let file = |name: &str| {
        format!(
            r#"{{"name":"{name}","browser_download_url":"{}v9.0.0/{name}"}}"#,
            install::DOWNLOADS
        )
    };
    // The setup or AppImage for the OS and machine the tests run on, as the updater picks it.
    let setup = install::update_name(std::env::consts::OS, "9.0.0", std::env::consts::ARCH)
        .expect("x64 or ARM64");
    let mut files = vec![file(&setup), file("SHA256SUMS.txt")];
    if signed {
        files.push(file("SHA256SUMS.txt.minisig"));
    }
    format!(
        r#"{{"tag_name":"v9.0.0","html_url":"{PAGES}releases/tag/v9.0.0","assets":[{}]}}"#,
        files.join(",")
    )
    .into_bytes()
}

/// GitHub's reply (`signed` or not) and 9.0.0's files, signed with the test main key.
#[cfg(any(windows, target_os = "linux"))]
fn github(signed: bool) -> String {
    let setup = format!(
        "/{}",
        install::update_name(std::env::consts::OS, "9.0.0", std::env::consts::ARCH)
            .expect("x64 or ARM64")
    );
    serve(move |path| match path {
        "/latest" => (200, reply(signed)),
        "/SHA256SUMS.txt" => (200, SIGNED_SUMS.to_vec()),
        "/SHA256SUMS.txt.minisig" => (200, BY_MAIN.to_vec()),
        p if p == setup => (200, SETUP.to_vec()),
        _ => (404, Vec::new()),
    })
}

#[cfg(any(windows, target_os = "linux"))]
#[tokio::test]
async fn a_manual_check_on_the_installed_copy_downloads_the_setup() {
    let cache = crate::test_home("updates-manual-run");
    let base = github(true);

    // "Check for updates" off: the click asks all the same.
    let running = Running::begin(true).expect("no run going");
    let remote = Remote::local(&base, Kind::Installed);
    let found = run(
        running,
        cache.to_path_buf(),
        Trigger::Manual,
        false,
        true,
        remote,
    )
    .await;

    assert_eq!(
        found.newer.as_ref().map(|r| r.version.as_str()),
        Some("9.0.0")
    );
    let ready = found.ready.expect("the setup downloaded and checked");
    assert!(ready.verified(&cache));
    assert_eq!(found.announce, None, "a click is answered in About");
    let stamp = Stamp::load(&stamp_path(&cache));
    assert_eq!(stamp.ready, Some(ready));
    assert_eq!(
        stamp.announced.as_deref(),
        Some("9.0.0"),
        "nor toasted later"
    );
    assert!(!status().running);
    std::fs::remove_dir_all(&cache).unwrap();
}

/// The AppImage's update, from the check to the file in place: the release's AppImage is
/// downloaded and checked against the signed checksums, then put in place of the one this
/// copy "runs from", keeping its name and its executable bit. Starting it is
/// `installer::start_setup`'s (the platform crate's tests).
#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_appimage_is_replaced_by_the_signed_release() {
    use std::os::unix::fs::PermissionsExt;

    let cache = crate::test_home("updates-appimage-run");
    let base = github(true);
    let image = cache.join("Apps").join("featherplay.AppImage");
    std::fs::create_dir_all(image.parent().unwrap()).unwrap();
    std::fs::write(&image, b"the running version").unwrap();
    std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o755)).unwrap();

    let running = Running::begin(true).expect("no run going");
    let remote = Remote::local(&base, Kind::Installed);
    let found = run(
        running,
        cache.to_path_buf(),
        Trigger::Manual,
        false,
        true,
        remote,
    )
    .await;
    let ready = found.ready.expect("the AppImage downloaded and checked");
    assert_eq!(
        ready.file,
        format!("featherplay-{}.AppImage", std::env::consts::ARCH)
    );

    // Even matching bytes and a signed hash cannot turn a package into an AppImage.
    let mut package = ready.clone();
    package.file = Kind::Package(install::Package::Deb)
        .update_name(&ready.version, std::env::consts::ARCH)
        .unwrap();
    std::fs::write(package.path(&cache).unwrap(), SETUP).unwrap();
    assert!(install::replace_appimage(&cache, &package, &image).is_err());
    assert_eq!(std::fs::read(&image).unwrap(), b"the running version");

    install::replace_appimage(&cache, &ready, &image).unwrap();

    assert_eq!(std::fs::read(&image).unwrap(), SETUP);
    let mode = std::fs::metadata(&image).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);
    let left: Vec<_> = std::fs::read_dir(image.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, ["featherplay.AppImage"], "nothing beside it");

    // A download changed since it was checked replaces nothing.
    std::fs::write(ready.path(&cache).unwrap(), b"tampered").unwrap();
    std::fs::write(&image, b"the running version").unwrap();
    let err = install::replace_appimage(&cache, &ready, &image).unwrap_err();
    assert!(err.contains("no longer matches"), "{err}");
    assert_eq!(std::fs::read(&image).unwrap(), b"the running version");
    std::fs::remove_dir_all(&cache).unwrap();
}

#[cfg(any(windows, target_os = "linux"))]
#[tokio::test]
async fn an_unsigned_release_is_refused_for_good_and_said() {
    let cache = crate::test_home("updates-unsigned-run");
    let base = github(false);

    let running = Running::begin(true).expect("no run going");
    let remote = Remote::local(&base, Kind::Installed);
    let found = run(
        running,
        cache.to_path_buf(),
        Trigger::Startup,
        true,
        true,
        remote,
    )
    .await;

    assert_eq!(found.ready, None, "never installed unsigned");
    assert!(found.unverified);
    assert!(!cache.join("updates").exists(), "nothing downloaded");
    let stamp = Stamp::load(&stamp_path(&cache));
    assert!(stamp.unverified(CURRENT));
    assert_eq!(stamp.to_fetch(CURRENT, SystemTime::now(), true), None);
    let about = Status {
        stamp,
        kind: Kind::Installed,
        ..Status::default()
    };
    assert_eq!(about.banner(true), Banner::Unverified);
    assert_eq!(
        Notice::of(&found, Trigger::Startup),
        Some(Notice::Unverified("9.0.0".into()))
    );
    std::fs::remove_dir_all(&cache).unwrap();
}

#[test]
fn a_second_run_while_one_is_running_does_nothing() {
    let first = Running::begin(true).expect("no run going");
    assert!(Running::begin(true).is_none(), "one run at a time");
    assert!(status().checking);
    drop(first);
    assert!(!status().checking);
    assert!(Running::begin(true).is_some(), "free again once it ended");
}

fn found() -> Stamp {
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let mut stamp = Stamp::default();
    let release = Release {
        version: "9.0.0".into(),
        url: format!("{PAGES}releases/tag/v9.0.0"),
        highlight: None,
        assets: Vec::new(),
    };
    stamp.record(Ok(Some(release)), at);
    stamp
}

fn downloaded(kind: Kind) -> Stamp {
    let mut stamp = found();
    stamp.ready = Some(Ready {
        version: "9.0.0".into(),
        file: kind
            .update_name("9.0.0", std::env::consts::ARCH)
            .unwrap_or_default(),
        sha256: "ab".repeat(32),
        signed: true,
    });
    stamp
}

#[test]
fn a_pending_update_belongs_only_to_its_kind_of_install() {
    let kinds = [
        Kind::Installed,
        Kind::Package(install::Package::Deb),
        Kind::Package(install::Package::Rpm),
        Kind::Package(install::Package::Pisi),
    ];
    for origin in kinds {
        let stamp = downloaded(origin);
        if stamp.ready.as_ref().unwrap().file.is_empty() {
            continue;
        }
        for kind in kinds {
            let status = Status {
                kind,
                stamp: stamp.clone(),
                ..Status::default()
            };
            assert_eq!(
                status.ready(true).is_some(),
                origin == kind,
                "{origin:?} to {kind:?}"
            );
        }
    }
}

/// About's banner, one row per state: the stamp a check for 9.0.0 left, what this copy is,
/// and what is going on, with "Download updates automatically" on.
#[test]
fn the_banner_says_where_the_update_is() {
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let setup = || downloaded(Kind::Installed);
    let deb = || downloaded(Kind::Package(install::Package::Deb));
    let installed = |stamp: Stamp| Status {
        stamp,
        kind: Kind::Installed,
        ..Status::default()
    };
    let cases = [
        ("nothing newer", installed(Stamp::default()), Banner::None),
        (
            "a portable copy",
            Status {
                stamp: found(),
                ..Status::default()
            },
            Banner::Get,
        ),
        (
            "downloading",
            Status {
                downloading: true,
                ..installed(found())
            },
            Banner::Downloading,
        ),
        ("downloaded", installed(setup()), Banner::Ready),
        (
            "a failed download",
            installed({
                let mut s = found();
                s.fetch_tried("9.0.0", Kind::Installed, at, false);
                s
            }),
            Banner::DownloadFailed,
        ),
        (
            "a setup that wouldn't start",
            Status {
                launch_failed: true,
                ..installed(setup())
            },
            Banner::CannotInstall,
        ),
        (
            "started, and this version still runs",
            installed({
                let mut s = setup();
                s.launched = Some("9.0.0".into());
                s
            }),
            Banner::InstallFailed,
        ),
        (
            "scoop's copy",
            Status {
                stamp: found(),
                kind: Kind::Scoop,
                ..Status::default()
            },
            Banner::Scoop,
        ),
        (
            "restart clicked",
            Status {
                restarting: true,
                ..installed(setup())
            },
            Banner::Starting,
        ),
        (
            "unsigned checksums",
            installed({
                let mut s = found();
                s.fetch_unverified("9.0.0", Kind::Installed, at);
                s
            }),
            Banner::Unverified,
        ),
    ];
    for (label, status, want) in cases {
        let want = if matches!(want, Banner::Ready | Banner::InstallFailed)
            && Kind::Installed
                .update_name("9.0.0", std::env::consts::ARCH)
                .is_none()
        {
            // macOS has no in-place installer.
            Banner::Get
        } else {
            want
        };
        assert_eq!(status.banner(true), want, "{label}");
    }
    // A package's copy: "Install update" once its package is there, and after the click the
    // line says the installer has it. Featherplay doesn't quit, so no "Starting…".
    let package = |stamp: Stamp| Status {
        stamp,
        kind: Kind::Package(install::Package::Deb),
        ..Status::default()
    };
    let cases = [
        ("downloaded", package(deb()), Banner::Install),
        (
            "handed to the installer",
            Status {
                handed: true,
                ..package(deb())
            },
            Banner::Handed,
        ),
        (
            "while it opens",
            Status {
                restarting: true,
                ..package(deb())
            },
            Banner::Install,
        ),
        (
            "downloading",
            Status {
                downloading: true,
                ..package(found())
            },
            Banner::Downloading,
        ),
        (
            "a refused download",
            package({
                let mut s = found();
                s.fetch_tried("9.0.0", Kind::Package(install::Package::Deb), at, true);
                s
            }),
            Banner::CannotInstall,
        ),
    ];
    for (label, status, want) in cases {
        assert_eq!(status.banner(true), want, "package: {label}");
    }
    // Automatic installs off: the package is only linked, as before.
    assert_eq!(package(deb()).banner(false), Banner::Get);
}

/// The release files of 9.0.0 with packages: `SHA256SUMS.txt` lists them (`SETUP`'s
/// sha256), signed for `featherplay v9.0.0` with its own test key
/// (`tests/fixtures/signing/packages/`, whose secret key wasn't kept).
#[cfg(any(windows, target_os = "linux"))]
mod packages {
    use super::*;
    use install::Package;

    const SUMS: &[u8] = include_bytes!("../../tests/fixtures/signing/packages/SHA256SUMS.txt");
    const SIG: &[u8] = include_bytes!("../../tests/fixtures/signing/packages/main.minisig");
    const UNKNOWN: &[u8] = include_bytes!("../../tests/fixtures/signing/unknown.minisig");

    fn package_name(package: Package) -> String {
        install::package_name(package, "9.0.0", std::env::consts::ARCH).expect("x64 or ARM64")
    }

    /// GitHub's reply listing the package and the checksums, and the files: `sig` as the
    /// checksums' signature, `body` as the package.
    fn github(package: Package, sig: &'static [u8], body: &'static [u8]) -> String {
        let name = package_name(package);
        let reply = {
            let file = |n: &str| {
                format!(
                    r#"{{"name":"{n}","browser_download_url":"{}v9.0.0/{n}"}}"#,
                    install::DOWNLOADS
                )
            };
            let files = [&name, install::SUMS, install::SUMS_SIG].map(file);
            format!(
                r#"{{"tag_name":"v9.0.0","html_url":"{PAGES}releases/tag/v9.0.0","assets":[{}]}}"#,
                files.join(",")
            )
        };
        let path = format!("/{name}");
        serve(move |p| match p {
            "/latest" => (200, reply.clone().into_bytes()),
            "/SHA256SUMS.txt" => (200, SUMS.to_vec()),
            "/SHA256SUMS.txt.minisig" => (200, sig.to_vec()),
            p if p == path => (200, body.to_vec()),
            _ => (404, Vec::new()),
        })
    }

    fn remote(base: &str, package: Package) -> Remote {
        Remote {
            keys: Keys::from_pub(&[include_str!(
                "../../tests/fixtures/signing/packages/test-packages.pub"
            )]),
            ..Remote::local(base, Kind::Package(package))
        }
    }

    async fn manual_run(cache: &std::path::Path, remote: Remote) -> Found {
        let running = Running::begin(true).expect("no run going");
        run(
            running,
            cache.to_path_buf(),
            Trigger::Manual,
            false,
            true,
            remote,
        )
        .await
    }

    #[tokio::test]
    async fn a_missing_rpm_does_not_block_the_deb_of_the_same_version() {
        let cache = crate::test_home("updates-shared-packages");
        let base = github(Package::Deb, SIG, SETUP);
        let rpm = manual_run(&cache, remote(&base, Package::Rpm)).await;
        assert!(rpm.ready.is_none());
        let stamp = Stamp::load(&stamp_path(&cache));
        assert!(stamp.fetch.as_ref().unwrap().refused);
        assert_eq!(
            stamp.fetch.as_ref().unwrap().file,
            Some(package_name(Package::Rpm))
        );
        assert!(stamp.to_fetch(CURRENT, SystemTime::now(), true).is_none());
        let deb = manual_run(&cache, remote(&base, Package::Deb)).await;
        assert_eq!(deb.ready.unwrap().file, package_name(Package::Deb));
    }

    /// A package's copy downloads the newer package of its own kind and architecture,
    /// checked against the signed checksums, and offers "Install update"; the next start of
    /// the newer version deletes it.
    #[tokio::test]
    async fn a_package_copy_downloads_its_package_and_offers_to_install_it() {
        for package in [
            Package::Deb,
            Package::Rpm,
            #[cfg(target_arch = "x86_64")]
            Package::Pisi,
        ] {
            let cache = crate::test_home(&format!("updates-package-{package:?}"));
            let base = github(package, SIG, SETUP);

            let found = manual_run(&cache, remote(&base, package)).await;

            let ready = found
                .ready
                .clone()
                .expect("the package downloaded and checked");
            assert_eq!(ready.file, package_name(package), "{package:?}");
            assert!(ready.verified(&cache));
            let about = Status {
                stamp: Stamp::load(&stamp_path(&cache)),
                kind: Kind::Package(package),
                ..Status::default()
            };
            assert_eq!(about.banner(true), Banner::Install, "{package:?}");
            assert_eq!(about.ready(true), Some(&ready));
            assert_eq!(
                Notice::of(&found, Trigger::Startup),
                Some(Notice::Ready("9.0.0".into()))
            );

            // The update installed: this version is 9.0.0's (as the stamp's latest is no
            // longer newer), and the run removes the package.
            let path = ready.path(&cache).unwrap();
            let mut stamp = Stamp::load(&stamp_path(&cache));
            if let Some(r) = stamp.latest.as_mut() {
                r.version = CURRENT.into();
            }
            stamp.save(&stamp_path(&cache)).unwrap();
            let found = manual_run(&cache, remote("http://127.0.0.1:9", package)).await;
            assert_eq!(found.ready, None);
            assert!(!path.exists(), "{package:?}: removed once installed");
            assert_eq!(Stamp::load(&stamp_path(&cache)).ready, None);
            std::fs::remove_dir_all(&cache).unwrap();
        }
    }

    /// Checksums signed with an unknown key, or a package that doesn't match them: nothing
    /// to install, nothing left in the folder.
    #[tokio::test]
    async fn a_bad_signature_or_sha256_never_offers_the_package() {
        let cases: [(&str, &'static [u8], &'static [u8]); 2] = [
            ("unknown key", UNKNOWN, SETUP),
            ("sha256 mismatch", SIG, b"another package"),
        ];
        for (label, sig, body) in cases {
            let cache = crate::test_home("updates-package-refused");
            let base = github(Package::Deb, sig, body);

            let found = manual_run(&cache, remote(&base, Package::Deb)).await;

            assert_eq!(found.ready, None, "{label}");
            let about = Status {
                stamp: Stamp::load(&stamp_path(&cache)),
                kind: Kind::Package(Package::Deb),
                ..Status::default()
            };
            assert!(about.ready(true).is_none(), "{label}");
            assert!(
                matches!(
                    about.banner(true),
                    Banner::Unverified | Banner::CannotInstall
                ),
                "{label}: {:?}",
                about.banner(true)
            );
            let left: Vec<_> = std::fs::read_dir(cache.join("updates"))
                .map(|d| d.flatten().map(|e| e.file_name()).collect())
                .unwrap_or_default();
            assert!(left.is_empty(), "{label}: left behind {left:?}");
            std::fs::remove_dir_all(&cache).unwrap();
        }
    }
}
