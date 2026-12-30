//! About and the performance harness share the same controller run, stamp
//! and installer. Only the controller decides which downloads can be used.
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, UNIX_EPOCH};

use rune::El;

use super::State;
use super::form::{Form, Row};
#[cfg(feature = "perf-harness")]
use super::table::Tab;
#[cfg(feature = "perf-harness")]
use crate::Page;
use featherplay_controller::{
    controller::UiEvent,
    log, task,
    updates::{
        self, Banner, CheckError, Kind, Notice, Remote, Running, Stamp, Status, Trigger,
        install::{self, OpenError, Package, Ready},
    },
};
use featherplay_core::{tr, trn};
use featherplay_store::Paths;

#[derive(Default)]
pub(super) struct Update {
    started: bool,
    playing: bool,
    due: Option<u64>,
}

pub(crate) fn startup(s: &mut State) {
    if std::mem::replace(&mut s.preferences.update.started, true) {
        return;
    }
    // A check can enter the download phase without a controller event.
    static REDRAW: OnceLock<crate::Post> = OnceLock::new();
    let _ = REDRAW.set(s.post());
    updates::on_change(|| {
        if let Some(post) = REDRAW.get() {
            post.send(|_: &mut State| {});
        }
    });
    start(s, Trigger::Startup);
}

pub(super) fn resume(s: &mut State) {
    if s.settings.check_for_updates
        && s.preferences
            .update
            .due
            .is_some_and(|at| updates::now_unix() >= at)
    {
        start(s, Trigger::Resume);
    }
}

pub(super) fn event(s: &mut State, event: &UiEvent) {
    match event {
        UiEvent::Release(r) => updates::edit_status(|state| state.stamp.latest = Some(r.clone())),
        UiEvent::Player(p) => {
            let previous = std::mem::replace(&mut s.preferences.update.playing, p.playing);
            if p.playing && !previous {
                resume(s);
            }
        }
        UiEvent::ShowWindow => shown(s),
        _ => {}
    }
}

pub(crate) fn shown(s: &mut State) {
    resume(s);
}

fn announce(s: &mut State, found: updates::Found, trigger: Trigger) {
    let Some(release) = found.newer.clone() else {
        s.preferences.announcement = Default::default();
        return;
    };
    // A package already waiting when the app started was offered when
    // it arrived. Restore the link by Settings without asking again.
    let offer = match Notice::of(&found, trigger) {
        Some(Notice::Ready(_)) => found.downloaded,
        Some(_) => true,
        None => false,
    };
    let reading = super::announcement::told(s);
    super::announcement::offer(s, release, reading || !offer);
}

fn kind() -> Kind {
    static KIND: OnceLock<Kind> = OnceLock::new();
    *KIND.get_or_init(|| {
        let kind = Kind::detect();
        log!("updates: this copy is {kind:?}");
        updates::edit_status(|state| state.kind = kind);
        kind
    })
}

fn start(s: &mut State, trigger: Trigger) -> bool {
    if updates::status().restarting {
        return false;
    }
    let Some(running) = Running::begin(trigger == Trigger::Manual) else {
        if matches!(trigger, Trigger::Startup | Trigger::Resume) {
            s.preferences.update.due = Some(updates::now_unix() + updates::COOLDOWN);
        }
        return false;
    };
    s.preferences.update.due = None;
    let check = s.settings.check_for_updates;
    let install = s.settings.install_updates;
    let post = s.post();
    task::boxed_on(&s.transport.runtime, async move {
        let remote = Remote::github(kind());
        let found = updates::run(
            running,
            Paths::resolve().cache,
            trigger,
            check,
            install,
            remote,
        )
        .await;
        post.send(move |s: &mut State| {
            s.preferences.update.due = Some(found.next_due);
            announce(s, found, trigger);
        });
    });
    true
}

fn check(s: &mut State) -> bool {
    if !can_check(&updates::status(), updates::now_unix()) {
        return false;
    }
    start(s, Trigger::Manual)
}

fn can_check(status: &Status, now: u64) -> bool {
    !status.running
        && !status.restarting
        && status.stamp.newer(updates::CURRENT).is_none()
        && updates::may_request(
            status.stamp.checked,
            UNIX_EPOCH + Duration::from_secs(now),
            status.stamp.limited_until(),
        )
}

fn launch(cache: &Path, ready: &Ready) -> Result<(), String> {
    let path = updates::stamp_path(cache);
    let mut stamp = Stamp::load(&path);
    stamp.launched = Some(ready.version.clone());
    if let Err(e) = stamp.save(&path) {
        log!("saving the update check: {}", e.kind());
    }
    let result = install::launch(cache, ready);
    if result.is_err() {
        stamp.launched = None;
        let _ = stamp.save(&path);
    }
    result
}

enum Outcome {
    Started,
    Handed,
    /// The desktop didn't take the package; this command installs it.
    Command(Package, OpenError, String),
}

fn package_command(cache: &Path, ready: &Ready, package: Package) -> Option<String> {
    let path = std::path::absolute(ready.path(cache)?).ok()?;
    Some(install::install_command(package, &path.to_string_lossy()))
}

/// A successful handoff may have opened a viewer. About keeps the command available.
fn handed_command(status: &Status, cache: &Path) -> Option<String> {
    let Kind::Package(package) = status.kind else {
        return None;
    };
    package_command(cache, status.ready(true)?, package)
}

fn install_ready(kind: Kind, ready: Ready) -> Result<Outcome, String> {
    let cache = Paths::resolve().cache;
    if let Kind::Package(package) = kind {
        log!(
            "update: handing the package for {} to the desktop's installer",
            ready.version
        );
        match install::open_package(&cache, &ready, package) {
            Ok(()) => Ok(Outcome::Handed),
            Err(OpenError::Gone(e)) => Err(e),
            Err(e) => {
                log!("update: {e}; showing the command instead");
                let command =
                    package_command(&cache, &ready, package).ok_or_else(|| e.to_string())?;
                Ok(Outcome::Command(package, e, command))
            }
        }
    } else {
        log!("update: starting the setup for {}", ready.version);
        launch(&cache, &ready).map(|()| Outcome::Started)
    }
}

pub(super) fn restart(s: &mut State) -> bool {
    // Hold the single-writer guard until the UI has handled the result. A
    // second click must never start another installer or race the stamp save.
    let Some(running) = Running::begin(false) else {
        return false;
    };
    let status = updates::status();
    let Some(ready) = status.ready(s.settings.install_updates).cloned() else {
        return false;
    };
    if updates::edit_status(|state| std::mem::replace(&mut state.restarting, true)) {
        return false;
    }
    let post = s.post();
    task::boxed_on(&s.transport.runtime, async move {
        let result = task::blocking(move || install_ready(status.kind, ready))
            .await
            .unwrap_or_else(|e| Err(format!("installer task: {e}")));
        post.send(move |s: &mut State| {
            let _running = running;
            finish(s, result);
        });
    });
    true
}

fn finish(s: &mut State, result: Result<Outcome, String>) {
    match result {
        Ok(Outcome::Started) => {
            log!("update: the setup is running; quitting");
            s.quit();
        }
        Ok(Outcome::Handed) => {
            log!("update: the desktop opened the package");
            updates::edit_status(|state| {
                state.restarting = false;
                state.handed = true;
            });
        }
        Ok(Outcome::Command(package, error, command)) => {
            updates::edit_status(|state| state.restarting = false);
            super::package::show(s, package, &error, command);
        }
        Err(e) => {
            log!("update: {e}");
            updates::edit_status(|state| {
                state.restarting = false;
                state.launch_failed = true;
            });
            s.notice(s.tr("The update couldn't start"));
        }
    }
}

pub(super) fn open_release(s: &mut State, notes: bool) {
    let status = updates::status();
    let Some(release) = status.stamp.newer(updates::CURRENT) else {
        return;
    };
    let url = match (status.banner(s.settings.install_updates), notes) {
        (Banner::Unverified, _) => updates::SITE,
        (Banner::Get, false) => release.get_it(status.kind),
        _ => &release.url,
    };
    if updates::ours(url) || url == updates::SITE {
        super::services::open(s, url);
    }
}

fn checked(status: &Status, now: u64) -> String {
    if status.checking {
        return tr!("Checking for updates…").into();
    }
    match status.stamp.error {
        Some(CheckError::Limited { until }) => {
            let local = featherplay_controller::diagnostics::clock::Stamp::now();
            let wait = until.saturating_sub(now).div_ceil(60);
            let minutes = (u64::from(local.hour) * 60 + u64::from(local.minute) + wait) % (24 * 60);
            tr!(
                "GitHub is busy. Try again after {}.",
                featherplay_platform::system::clock_format().time(minutes)
            )
        }
        Some(CheckError::Offline) => tr!("Couldn't check: no connection.").into(),
        Some(CheckError::Http(code)) => tr!("Couldn't check: GitHub answered {}.", code),
        Some(CheckError::Unreadable) => tr!("Couldn't check: the answer wasn't readable.").into(),
        None if status.stamp.answered > 0 => {
            let mins = now.saturating_sub(status.stamp.answered) / 60;
            match mins {
                0 => tr!("Up to date. Checked just now.").into(),
                1..60 => trn!(
                    "Up to date. Checked {n} minute ago."
                        | "Up to date. Checked {n} minutes ago." % mins
                ),
                60..1440 => trn!(
                    "Up to date. Checked {n} hour ago."
                        | "Up to date. Checked {n} hours ago." % (mins / 60)
                ),
                _ => trn!(
                    "Up to date. Checked {n} day ago."
                        | "Up to date. Checked {n} days ago." % (mins / 1440)
                ),
            }
        }
        _ => String::new(),
    }
}

/// When "Checked … ago" next reads differently: its next minute, hour or day.
fn next_change(answered: u64, now: u64) -> u64 {
    let age = now.saturating_sub(answered);
    let step = match age / 60 {
        0..60 => 60,
        60..1440 => 3_600,
        _ => 86_400,
    };
    answered + (age / step + 1) * step
}

/// Whether this copy can fetch its own updates.
pub(super) fn downloads() -> bool {
    updates::status().kind.downloads()
}

/// What is known about a newer version, and what can be done with it.
pub(super) fn row(f: &Form<'_>) -> Row {
    let s = f.s;
    let status = updates::status();
    let Some(latest) = status.stamp.newer(updates::CURRENT) else {
        let now = updates::now_unix();
        // The player can be paused for the entire cooldown. Refresh the
        // relative time and enable the button without relying on player events.
        let stamp = &status.stamp;
        if !f.reads && stamp.answered > 0 && stamp.error.is_none() {
            let next = next_change(stamp.answered, now);
            f.cx.wake_at_unix((next * 1000) as i64);
        }
        let retry = stamp
            .checked
            .saturating_add(updates::COOLDOWN)
            .max(stamp.limited_until().unwrap_or_default());
        if !f.reads
            && retry > now
            && let Ok(ms) = i64::try_from(retry.saturating_mul(1000))
        {
            f.cx.wake_at_unix(ms);
        }
        let row = if can_check(&status, now) {
            let label = if status.stamp.error.is_some() {
                "Try again"
            } else {
                /* tr */
                "Check now"
            };
            f.press("pref-check-now", label, |s| {
                check(s);
            })
        } else {
            Row::default()
        };
        return row.text(checked(&status, now));
    };
    let banner = status.banner(s.settings.install_updates);
    let out = match banner {
        Banner::Unverified => tr!("The update to {} couldn't be verified", latest.version),
        Banner::InstallFailed => tr!("The update to {} didn't install", latest.version),
        Banner::Ready | Banner::Install => {
            tr!("featherplay {} is ready to install", latest.version)
        }
        _ => tr!("featherplay {} is out", latest.version),
    };
    let mut row = Row::new([]).text(match banner {
        Banner::Handed => f.tr("If the installer didn't open, run this command in a terminal."),
        Banner::Downloading => format!("{out}. {}", f.tr("Downloading the update…")),
        Banner::Starting => format!("{out}. {}", f.tr("Starting the update…")),
        Banner::DownloadFailed => format!("{out}. {}", f.tr("The download didn't finish.")),
        _ => out,
    });
    match banner {
        Banner::Ready | Banner::InstallFailed | Banner::Install | Banner::Handed => {
            if banner == Banner::Handed
                && let Some(line) = handed_command(&status, &Paths::resolve().cache)
            {
                row = row.under([show_command(f, &line)]);
            }
            if !status.running && !status.restarting {
                let label = match banner {
                    Banner::Ready => "Restart to update",
                    Banner::InstallFailed => "Try again",
                    _ => "Install update",
                };
                let install = f.pill("pref-restart", &f.tr(label), |s| {
                    restart(s);
                });
                row.controls.push(install);
            }
        }
        Banner::DownloadFailed if !status.running => {
            let again = f.pill("pref-retry-download", &f.tr("Try again"), |s| {
                start(s, Trigger::Retry);
            });
            row.controls.push(again);
        }
        Banner::Scoop => row = row.under([show_command(f, "scoop update featherplay")]),
        Banner::Get | Banner::CannotInstall | Banner::Unverified => {
            row.controls
                .push(f.pill("pref-release", &f.tr("Get it"), |s| open_release(s, false)));
        }
        _ => {}
    }
    if !matches!(
        banner,
        Banner::None | Banner::Unverified | Banner::Starting | Banner::CannotInstall
    ) {
        let notes = f.word("pref-release-notes", &f.tr("What's new"), |s| {
            open_release(s, true)
        });
        let gap = if row.controls.is_empty() { 0. } else { 6. };
        row.controls.insert(0, notes.role("link").mr(gap));
    }
    row
}

fn show_command(f: &Form<'_>, command: &str) -> El {
    let copied = command.to_owned();
    let copy = f.pill("pref-copy-command", &f.tr("Copy"), |_| {}).on_press(
        move |_: &mut State, tx: &mut rune::Tx| {
            tx.copy_then(copied.clone(), |s: &mut State, result, _| {
                let message = match result {
                    Ok(()) => s.tr("Copied"),
                    Err(_) => s.tr("Couldn't copy the command. Try again."),
                };
                s.notice(message);
            });
        },
    );
    super::about::command(f.look, command, Some(copy))
}

#[cfg(feature = "perf-harness")]
pub(crate) fn perf_about(s: &mut State) {
    s.navigate(Page::Settings);
    s.preferences.open = None;
    s.preferences.tab = Tab::About;
    s.preferences.search = rune::TextEdit::new(s.tr("About"));
}

#[cfg(feature = "perf-harness")]
pub(crate) fn perf_check(s: &mut State) -> bool {
    s.page == Page::Settings && s.preferences.tab == Tab::About && check(s)
}

#[cfg(feature = "perf-harness")]
pub(crate) fn perf_restart(s: &mut State) -> bool {
    s.page == Page::Settings
        && s.preferences.tab == Tab::About
        && updates::status().banner(s.settings.install_updates) == Banner::Ready
        && restart(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_without_an_installer_leads_to_its_command_on_any_page() {
        for page in [crate::Page::Home, crate::Page::Settings] {
            let bridge = crate::state::bridge().1;
            let mut s = State::new(crate::transport::Transport::stalled(), bridge).started();
            s.page = page;
            let command = install::install_command(Package::Rpm, "/tmp/featherplay.rpm");
            let outcome = Outcome::Command(Package::Rpm, OpenError::NoInstaller, command);
            finish(&mut s, Ok(outcome));
            assert!(s.asking());
            let env = rune::Env::new(true, 1.);
            let mut rt = crate::shell::app(s).headless_runtime((480., 600.), env);
            rt.frame(0.);
            assert!(rt.find("package-copy").is_some(), "{page:?}");
        }
    }

    #[test]
    fn about_keeps_the_package_command_after_the_desktop_accepts_it() {
        let cases: &[(Package, &[&str])] = &[
            (Package::Deb, &["apt"]),
            (Package::Rpm, &["dnf", "zypper"]),
            #[cfg(target_arch = "x86_64")]
            (Package::Pisi, &["pisi"]),
        ];
        for &(package, tools) in cases {
            let kind = Kind::Package(package);
            let mut status = Status {
                kind,
                handed: true,
                ..Status::default()
            };
            let version = "99.1.0";
            status.stamp.latest = Some(updates::Release {
                version: version.into(),
                url: updates::SITE.into(),
                highlight: None,
                assets: Vec::new(),
            });
            let file = kind.update_name(version, std::env::consts::ARCH).unwrap();
            status.stamp.ready = Some(Ready {
                version: version.into(),
                file: file.clone(),
                sha256: "ab".repeat(32),
                signed: true,
            });
            assert_eq!(status.banner(true), Banner::Handed);
            let expected_path = std::path::absolute(
                status
                    .stamp
                    .ready
                    .as_ref()
                    .unwrap()
                    .path(Path::new("My cache"))
                    .unwrap(),
            )
            .unwrap();
            let want = install::install_command(package, &expected_path.to_string_lossy());
            let line = handed_command(&status, Path::new("My cache")).unwrap();
            assert_eq!(line, want);
            assert!(
                tools
                    .iter()
                    .any(|tool| line.starts_with(&format!("sudo {tool} install "))),
                "unexpected command: {line}"
            );
            assert!(line.contains(&file));
            status.kind = Kind::Installed;
            assert_eq!(handed_command(&status, Path::new("My cache")), None);
        }
    }

    #[test]
    fn check_button_waits_for_the_controller_and_rate_limit() {
        let mut status = Status::default();
        status.stamp.error = Some(CheckError::Limited { until: 42 });
        assert!(!can_check(&status, 41));
        assert!(can_check(&status, 42));
        status.stamp.checked = 42;
        assert!(!can_check(&status, 42 + updates::COOLDOWN - 1));
        assert!(can_check(&status, 42 + updates::COOLDOWN));
        status.stamp.checked = 0;
        status.running = true;
        assert!(!can_check(&status, 42));
        status.running = false;
        status.restarting = true;
        assert!(!can_check(&status, 42));
        status.restarting = false;
        status.stamp.latest = Some(updates::Release {
            version: "99.1.0".into(),
            url: updates::SITE.into(),
            highlight: None,
            assets: Vec::new(),
        });
        assert!(!can_check(&status, 42));
    }

    #[test]
    fn checked_ago_wakes_when_its_words_change() {
        let mut status = Status::default();
        status.stamp.answered = 1_000_000;
        for age in [0, 59, 60, 3_599, 3_600, 7_199, 86_399, 86_400, 200_000] {
            let now = status.stamp.answered + age;
            let next = next_change(status.stamp.answered, now);
            assert!(next > now, "age {age}");
            assert_eq!(
                checked(&status, next - 1),
                checked(&status, now),
                "age {age}"
            );
            assert_ne!(checked(&status, next), checked(&status, now), "age {age}");
        }
    }
}
