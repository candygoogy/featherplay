//! The install location from the uninstall key, and starting the setup outside the job.

use std::io;
use std::path::PathBuf;
use std::process::Command;

use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::core::HSTRING;

mod cleanup;
mod repair;
pub use cleanup::{UninstallError, close_installed, uninstall};
pub use repair::{registered_elsewhere, repair};

const STAGE: &str = "F2D85B2D-D1BB-4404-AA87-B6D35D0F5283.new";
const PAYLOAD: [&str; 4] = [
    "featherplay.exe",
    "featherplay-cleanup.exe",
    "LICENSE.txt",
    "THIRD_PARTY.txt",
];

/// Inno holds this until the installed files have gone. Open a handle without
/// creating a mutex that another launch might mistake for the uninstaller.
pub fn uninstalling() -> bool {
    mutex_exists(r"Local\featherplay-uninstall")
}

fn mutex_exists(name: &str) -> bool {
    let name = HSTRING::from(name);
    // SAFETY: name is live and a successful open gives us one handle to close.
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) {
            Ok(handle) => {
                let _ = windows::Win32::Foundation::CloseHandle(handle);
                true
            }
            Err(_) => false,
        }
    }
}

/// The installer's uninstall key under HKCU: Inno Setup names it after the AppId in
/// `featherplay.iss`, plus `_is1`.
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{F2D85B2D-D1BB-4404-AA87-B6D35D0F5283}_is1";
/// `CREATE_BREAKAWAY_FROM_JOB`: the setup must outlive featherplay even if a job object
/// (a terminal, a launcher) would end featherplay's children with it.
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// The installer's `InstallLocation`, if featherplay is installed for this user. Inno
/// writes it with a trailing backslash.
pub fn install_location() -> Option<PathBuf> {
    crate::identity::read_hkcu_string(UNINSTALL_KEY, "InstallLocation")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
}

/// Starts the setup `command()` makes so that it outlives this process, out of any job
/// this process is in. A job that doesn't allow breaking away refuses that: then it's
/// started plainly.
pub fn start_setup(command: impl Fn() -> Command) -> io::Result<()> {
    use std::os::windows::process::CommandExt;

    command()
        .creation_flags(CREATE_BREAKAWAY_FROM_JOB)
        .spawn()
        .or_else(|_| command().spawn())
        .map(drop)
}
