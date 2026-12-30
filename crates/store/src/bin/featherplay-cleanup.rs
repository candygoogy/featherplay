//! Setup and uninstall run this even if the player is missing or damaged.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(windows, test))]
const UNINSTALL: &str = "--uninstall-cleanup";
// The preceding version's uninstall log may be paired with the next helper.
// Keep both the command and its success code stable. Never accept a generic 0.
#[cfg(any(windows, test))]
const REMOVED: u8 = 73;

fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    {
        featherplay_platform::process::load_from_system_only();
        let mut args = std::env::args_os().skip(1);
        let option = args.next();
        if args.next().is_none() {
            match option.as_ref().and_then(|s| s.to_str()) {
                Some(concat!("--close-installed=", env!("CARGO_PKG_VERSION")))
                    if featherplay_platform::installer::close_installed().is_ok() =>
                {
                    return std::process::ExitCode::SUCCESS;
                }
                Some(UNINSTALL) => {
                    use featherplay_platform::installer::UninstallError;
                    let code = match featherplay_store::secrets::uninstall_cleanup() {
                        Ok(()) => REMOVED,
                        Err(UninstallError::Refused) => 71,
                        Err(UninstallError::Partial) => 72,
                    };
                    return std::process::ExitCode::from(code);
                }
                _ => {}
            }
        }
    }
    std::process::ExitCode::FAILURE
}

#[test]
fn older_uninstallers_understand_the_reply() {
    assert_eq!((UNINSTALL, REMOVED), ("--uninstall-cleanup", 73));
    let script = include_str!("../../../../packaging/windows/featherplay.iss");
    assert!(script.contains("Code := RunHelper(Helper, '--uninstall-cleanup');"));
    assert!(script.contains("if Code <> 73 then begin"));
}
