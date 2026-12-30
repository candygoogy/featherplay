//! Finish registration if setup stopped after replacing the player. Called
//! from the existing shell registration thread, never during startup on the UI thread.

use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW,
};
use windows::core::HSTRING;

use super::{STAGE, UNINSTALL_KEY};
use crate::identity::{read_hkcu_string, write_hkcu_strings};

/// Return false if a different installed player owns the shell registration.
pub fn repair(exe: &Path) -> Result<bool, String> {
    let Some(dir) = registered_dir() else {
        return Ok(true);
    };
    let player = dir.join("featherplay.exe");
    if another_copy(exe, &player) {
        return Ok(false);
    }
    if !super::mutex_exists(r"Local\featherplay-setup") {
        remove_stage(&dir);
    }
    set_string(UNINSTALL_KEY, "DisplayVersion", env!("CARGO_PKG_VERSION"))?;
    if let Some(size) = installed_kib(&dir) {
        set_size(size)?;
    }
    for (key, name, value) in protocol(&player) {
        set_string(key, name, &value)?;
    }
    Ok(true)
}

/// A portable copy cannot unregister the installed player's shortcuts.
pub fn registered_elsewhere(exe: &Path) -> bool {
    registered_dir().is_some_and(|dir| another_copy(exe, &dir.join("featherplay.exe")))
}

fn registered_dir() -> Option<PathBuf> {
    // A stale Apps entry must not prevent a portable copy from registering.
    super::install_location()
        .filter(|dir| !matches!(dir.join("featherplay.exe").try_exists(), Ok(false)))
}

fn another_copy(exe: &Path, installed: &Path) -> bool {
    exe != installed
        && !exe
            .canonicalize()
            .is_ok_and(|actual| installed.canonicalize().is_ok_and(|p| p == actual))
}

fn remove_stage(dir: &Path) {
    let path = dir.join(STAGE);
    if fs::symlink_metadata(&path)
        .is_ok_and(|m| m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
    {
        let _ = fs::remove_file(path);
    }
}

fn protocol(player: &Path) -> [(&'static str, &'static str, String); 4] {
    let exe = player.display();
    [
        (
            r"Software\Classes\featherplay",
            "",
            "URL:featherplay link".into(),
        ),
        (
            r"Software\Classes\featherplay",
            "URL Protocol",
            String::new(),
        ),
        (
            r"Software\Classes\featherplay\DefaultIcon",
            "",
            format!(r#""{exe}",0"#),
        ),
        (
            r"Software\Classes\featherplay\shell\open\command",
            "",
            format!(r#""{exe}" "%1""#),
        ),
    ]
}

fn set_string(key: &str, name: &str, wanted: &str) -> Result<(), String> {
    if read_hkcu_string(key, name).as_deref() != Some(wanted) {
        write_hkcu_strings(key, &[(name, wanted.to_owned())])?;
    }
    Ok(())
}

// Inno records UninstallDisplaySize in KiB. An older install may not
// yet have the helper. Count only the payload that's actually present.
fn installed_kib(dir: &Path) -> Option<u32> {
    let mut bytes = 0;
    for name in super::PAYLOAD {
        match fs::metadata(dir.join(name)) {
            Ok(m) => bytes += m.len(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    u32::try_from(bytes / 1024).ok()
}

fn set_size(wanted: u32) -> Result<(), String> {
    let key = HSTRING::from(UNINSTALL_KEY);
    let name = HSTRING::from("EstimatedSize");
    let mut size = 0u32;
    let mut len = 4;
    // SAFETY: HKCU is predefined. Both buffers are live DWORDs, four bytes long.
    unsafe {
        if RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut size).cast()),
            Some(&mut len),
        ) == ERROR_SUCCESS
            && size == wanted
        {
            return Ok(());
        }
        let status = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            REG_DWORD.0,
            Some((&raw const wanted).cast()),
            4,
        );
        if status != ERROR_SUCCESS {
            return Err(status.to_hresult().message().to_string());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_copy_leaves_the_installed_registration_alone() {
        let dir = std::env::temp_dir().join(format!("owner test {}", std::process::id()));
        let installed = dir.join("featherplay.exe");
        let loose = dir.join("loose").join("featherplay.exe");
        fs::create_dir_all(loose.parent().unwrap()).unwrap();
        fs::write(&installed, "installed").unwrap();
        fs::write(&loose, "loose").unwrap();
        assert!(another_copy(&loose, &installed));
        assert!(!another_copy(&installed, &installed));
        assert!(!another_copy(&dir.join("FEATHERPLAY.exe"), &installed));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_the_registered_player_repairs_its_payload() {
        let dir = std::env::temp_dir().join(format!("repair test 音楽 {}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let player = dir.join("featherplay.exe");
        fs::write(&player, [0; 1023]).unwrap();
        fs::write(dir.join("LICENSE.txt"), "a").unwrap();
        assert_eq!(installed_kib(&dir), Some(1));
        assert_eq!(
            protocol(&player)[3].2,
            format!(r#""{}" "%1""#, player.display())
        );
        let script = include_str!("../../../../../packaging/windows/featherplay.iss");
        assert!(script.contains(&format!("#define StageName \"{STAGE}\"")));
        assert!(STAGE.len() <= "featherplay-cleanup.exe".len());
        fs::write(dir.join(STAGE), "stage").unwrap();
        let neighbours = [
            "featherplay.new",
            "msvcp140.dll",
            "vcruntime140.dll",
            "vcruntime140_1.dll",
            "msvcp140_2.dll",
            "other.new",
        ];
        for name in neighbours {
            fs::write(dir.join(name), "fixture").unwrap();
        }
        remove_stage(&dir);
        assert!(player.exists());
        assert!(!dir.join(STAGE).exists());
        for name in neighbours {
            assert_eq!(fs::read(dir.join(name)).unwrap(), b"fixture");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
