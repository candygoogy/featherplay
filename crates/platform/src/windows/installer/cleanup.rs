//! Maintenance of the registered copy. Neither mode accepts paths from the caller.

use std::fs;
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
use windows::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_Programs, FOLDERID_RoamingAppData,
};
use windows::core::HSTRING;

use crate::{autostart, identity, instance};

mod processes;

pub fn close_installed() -> Result<(), String> {
    if cfg!(any(test, debug_assertions)) || !super::mutex_exists(r"Local\featherplay-setup") {
        return Err("setup required".into());
    }
    let dir = close_location(super::install_location(), || {
        identity::known_folder(&FOLDERID_LocalAppData)
    })?;
    processes::close(&dir.join("featherplay.exe"))
}

// Setup also repairs a default installation whose Apps key was lost.
// Uninstall still requires a registered copy.
fn close_location(
    registered: Option<PathBuf>,
    local: impl FnOnce() -> Result<PathBuf, String>,
) -> Result<PathBuf, String> {
    registered.map_or_else(|| Ok(local()?.join(r"Programs\featherplay")), Ok)
}

pub enum UninstallError {
    Refused,
    Partial,
}

pub fn uninstall(clear_secrets: impl FnOnce() -> Result<(), String>) -> Result<(), UninstallError> {
    let mut failure = UninstallError::Refused;
    try_uninstall(clear_secrets, &mut failure).map_err(|_| failure)
}

fn try_uninstall(
    clear_secrets: impl FnOnce() -> Result<(), String>,
    failure: &mut UninstallError,
) -> Result<(), String> {
    if cfg!(any(test, debug_assertions))
        || std::env::var_os("FEATHERPLAY_HOME").is_some_and(|home| !home.is_empty())
        || !super::uninstalling()
    {
        return Err("uninstaller required".into());
    }
    let dir = super::install_location().ok_or("no installed copy")?;
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    if !installed(&dir, &current)? {
        return Err("not the installed copy".into());
    }
    let program = Program::new(&dir)?;
    // Use Windows known folders, not inherited APPDATA or LOCALAPPDATA.
    let settings = identity::known_folder(&FOLDERID_RoamingAppData)?.join("featherplay");
    let cache = identity::known_folder(&FOLDERID_LocalAppData)?.join("featherplay");
    let player = dir.join("featherplay.exe");
    processes::close(&player)?;

    // A portable copy using the default home may still own the profile.
    let instance::Claim::First(_guard) =
        instance::claim(&instance::mutex_name(&instance::key(None)))?
    else {
        return Err("profile in use".into());
    };
    let sidecars = cache.join("sidecars");
    if !redirected(&cache) && !redirected(&sidecars) {
        processes::stop_helpers(&sidecars)?;
    }
    let startup = autostart::Autostart::for_user()?;
    let disable = startup
        .command()
        .is_none_or(|cmd| !other_startup(&cmd, &player));
    let shortcut = identity::known_folder(&FOLDERID_Programs)?.join(identity::SHORTCUT_FILE);
    check_removable(&shortcut)?;
    for name in super::PAYLOAD {
        check_removable(&dir.join(name))?;
    }
    let stage = dir.join(super::STAGE);
    check_removable(&stage)?;
    for folder in [&settings, &cache] {
        profile(folder, &program, Pass::Check)?;
    }

    // Inno logs an undeletable player as a warning and still removes Apps.
    // Fail while the uninstall log can still be retried.
    *failure = UninstallError::Partial;
    for path in [&stage, &player] {
        remove_file(path)?;
    }
    for folder in [&cache, &settings] {
        profile(folder, &program, Pass::Remove)?;
    }
    for folder in [&cache, &settings] {
        profile(folder, &program, Pass::Verify)?;
    }
    if disable {
        startup.disable()?;
    }
    for key in [
        identity::registry_key(),
        format!(
            r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\{}",
            identity::AUMID
        ),
    ] {
        // SAFETY: HKCU is predefined and the exact app key lives through the call.
        let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) };
        if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
            return Err(status.to_hresult().message().to_string());
        }
    }
    clear_secrets()
}

fn other_startup(command: &str, player: &Path) -> bool {
    // Our Run command always quotes the executable. Extra arguments don't
    // make an installed or missing player a separate portable copy.
    let Some((path, _)) = command
        .trim_start()
        .strip_prefix('"')
        .and_then(|s| s.split_once('"'))
    else {
        return false;
    };
    let path = Path::new(path);
    path.is_absolute() && path.is_file() && path.canonicalize().ok() != player.canonicalize().ok()
}

fn regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|attr| {
        attr.is_file() && attr.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
    })
}

// Request DELETE access without marking the file for deletion. This works
// for our own running image but fails on a handle denying delete sharing.
fn check_removable(path: &Path) -> Result<(), String> {
    for attempt in 0..=20 {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Ok(attr) if attr.is_dir() || regular_file(path) => {
                if fs::OpenOptions::new()
                    .access_mode(0x10000) // DELETE
                    .custom_flags(0x02000000) // FILE_FLAG_BACKUP_SEMANTICS for directories
                    .open(path)
                    .is_ok()
                {
                    return Ok(());
                }
            }
            _ => break,
        }
        if attempt < 20 {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    Err(format!("cannot remove {}", path.display()))
}

fn remove_file(path: &Path) -> Result<(), String> {
    for attempt in 0..=10 {
        let _ = fs::remove_file(path);
        if matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound) {
            return Ok(());
        }
        if attempt < 10 {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    Err(format!("cannot remove {}", path.display()))
}

fn installed(dir: &Path, exe: &Path) -> Result<bool, String> {
    let helper = dir.join("featherplay-cleanup.exe");
    if !dir.is_absolute() || !regular_file(&helper) || !regular_file(exe) {
        return Ok(false);
    }
    Ok(exe.canonicalize().map_err(|e| e.to_string())?
        == helper.canonicalize().map_err(|e| e.to_string())?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Check,
    Remove,
    Verify,
}

struct Program {
    registered: PathBuf,
    actual: PathBuf,
}

impl Program {
    fn new(registered: &Path) -> Result<Self, String> {
        Ok(Self {
            registered: registered.to_owned(),
            actual: registered.canonicalize().map_err(|e| e.to_string())?,
        })
    }

    fn via(&self, path: &Path) -> bool {
        self.registered
            .ancestors()
            .any(|a| a.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
    }
}

fn program_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    if super::PAYLOAD
        .iter()
        .any(|file| file.eq_ignore_ascii_case(&name))
    {
        return name != "featherplay.exe";
    }
    let Some((stem, ext)) = name.split_once('.') else {
        return false;
    };
    matches!(ext, "dat" | "exe" | "msg")
        && stem
            .strip_prefix("unins")
            .is_some_and(|id| id.len() == 3 && id.bytes().all(|b| b.is_ascii_digit()))
}

fn redirected(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0)
}

// Never enumerate a reparse point. Keep the route to a nested installation
// for Inno, including a junction it still needs to reach the uninstall log.
fn profile(path: &Path, program: &Program, pass: Pass) -> Result<(), String> {
    let attr = match fs::symlink_metadata(path) {
        Ok(attr) => attr,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    if attr.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        if program.via(path) || pass == Pass::Check {
            return Ok(());
        }
        return match pass {
            Pass::Verify => Err(format!("link remains: {}", path.display())),
            // symlink_metadata reports a link, so is_dir() is false even
            // for a junction. The directory bit selects RemoveDirectoryW.
            _ if attr.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0 => {
                fs::remove_dir(path).map_err(|e| e.to_string())
            }
            _ => remove_file(path),
        };
    }
    if !attr.is_dir() {
        return Err(format!("expected directory: {}", path.display()));
    }
    let actual = path.canonicalize().map_err(|e| e.to_string())?;
    if !program.actual.starts_with(&actual) && !program.via(path) {
        match pass {
            Pass::Remove => return retry_remove(path),
            Pass::Verify => return Err(format!("folder remains: {}", path.display())),
            Pass::Check => check_removable(path)?,
        }
    }
    for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let child = entry.path();
        let attr = entry.metadata().map_err(|e| e.to_string())?;
        if attr.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            profile(&child, program, pass)?;
        } else if attr.is_dir() {
            if actual.join(entry.file_name()) != program.actual {
                profile(&child, program, pass)?;
            }
        } else if actual != program.actual || !program_file(&child) {
            match pass {
                Pass::Check => check_removable(&child)?,
                Pass::Remove => remove_file(&child)?,
                Pass::Verify => return Err(format!("file remains: {}", child.display())),
            }
        }
    }
    Ok(())
}

fn retry_remove(path: &Path) -> Result<(), String> {
    for attempt in 0..=10 {
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) if attempt == 10 => return Err(e.to_string()),
            Err(_) => std::thread::sleep(Duration::from_millis(500)),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_only_falls_back_to_the_default_folder_when_registration_is_missing() {
        let local = Path::new("stand-in");
        let other = local.join("custom");
        assert_eq!(
            close_location(Some(other.clone()), || panic!("already installed")).unwrap(),
            other
        );
        assert_eq!(
            close_location(None, || Ok(local.to_owned())).unwrap(),
            local.join(r"Programs\featherplay")
        );
        assert!(close_location(None, || Err("unknown folder".into())).is_err());
    }

    #[test]
    fn case_changes_and_delete_sharing_in_a_stand_in_folder() {
        let root = std::env::temp_dir().join(format!("case test {}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let dir = root.join("Mixed");
        fs::create_dir(&dir).unwrap();
        let player = dir.join("FeatherPlay.EXE");
        fs::write(&player, "test").unwrap();
        let helper = dir.join("featherplay-cleanup.exe");
        fs::write(&helper, "helper").unwrap();
        assert!(installed(&root.join("mixed"), &helper).unwrap());
        assert!(!installed(&dir, &player).unwrap());
        assert!(!other_startup(
            &format!("\"{}\" --extra", player.display()),
            &dir.join("featherplay.exe")
        ));
        assert!(other_startup(
            &format!("\"{}\" --autostart", player.display()),
            &root.join("other.exe")
        ));
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&player)
            .unwrap();
        assert!(check_removable(&player).is_err());
        drop(lock);
        check_removable(&player).unwrap();
        check_removable(&std::env::current_exe().unwrap()).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_a_real_child_is_removed_and_junction_targets_survive() {
        let root = std::env::temp_dir().join(format!("uninstall test 音楽 {}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let other = root.join("other");
        fs::create_dir(&other).unwrap();
        let marker = other.join("keep.txt");
        fs::write(&marker, "keep").unwrap();
        let junction = |link: &Path| {
            let status = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command",
                    "New-Item -ItemType Junction -Path $env:TEST_LINK -Target $env:TEST_OTHER -ErrorAction Stop | Out-Null"])
                .env("TEST_LINK", link)
                .env("TEST_OTHER", &other)
                .status().unwrap();
            assert!(status.success());
        };
        let home = root.join("stand-in");
        junction(&home);
        let through_link = Program::new(&home).unwrap();
        let outside = Program::new(&root).unwrap();
        for pass in [Pass::Check, Pass::Remove, Pass::Verify] {
            profile(&home, &through_link, pass).unwrap();
        }
        assert!(redirected(&home) && marker.is_file());
        for pass in [Pass::Check, Pass::Remove, Pass::Verify] {
            profile(&home, &outside, pass).unwrap();
        }
        assert!(!home.exists() && marker.is_file());
        fs::create_dir(&home).unwrap();
        junction(&home.join("nested"));
        for pass in [Pass::Check, Pass::Remove, Pass::Verify] {
            profile(&home, &outside, pass).unwrap();
        }
        assert!(!home.exists() && marker.is_file());
        assert!(!installed(&root, &other.join("stand-in.exe")).unwrap());
        fs::remove_file(marker).unwrap();
        fs::remove_dir(other).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn preflight_preserves_locked_data_and_excludes_the_nested_program() {
        let home = std::env::temp_dir().join(format!("nested folder {}", std::process::id()));
        let dir = home.join("apps").join("Installed");
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("unins000.dat");
        let settings = home.join("settings");
        let other = home.join("apps").join("cache");
        for file in [&log, &settings, &other] {
            fs::write(file, "stand-in").unwrap();
        }
        let mut permissions = settings.metadata().unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&settings, permissions).unwrap();
        let lock = |path| {
            fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(path)
                .unwrap()
        };
        let log_lock = lock(&log);
        let busy = lock(&settings);
        let program = Program::new(&dir).unwrap();
        assert!(profile(&home, &program, Pass::Check).is_err());
        assert!(settings.exists() && other.exists());
        drop(busy);
        profile(&home, &program, Pass::Check).unwrap();
        profile(&home, &program, Pass::Remove).unwrap();
        profile(&home, &program, Pass::Verify).unwrap();
        assert!(!settings.exists() && !other.exists());
        assert!(log.exists());
        drop(log_lock);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn program_in_the_profile_root_keeps_only_the_installer_files() {
        let home = std::env::temp_dir().join(format!("same folder {}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let program = Program::new(&home).unwrap();
        for name in [
            "unins000.dat",
            "unins000.exe",
            "LICENSE.txt",
            "featherplay-cleanup.exe",
            "unins000.fake",
            "settings",
        ] {
            fs::write(home.join(name), "stand-in").unwrap();
        }
        profile(&home, &program, Pass::Check).unwrap();
        profile(&home, &program, Pass::Remove).unwrap();
        profile(&home, &program, Pass::Verify).unwrap();
        assert_eq!(fs::read_dir(&home).unwrap().count(), 4);
        fs::write(home.join("settings"), "late").unwrap();
        assert!(profile(&home, &program, Pass::Verify).is_err());
        fs::remove_dir_all(&home).unwrap();
    }
}
