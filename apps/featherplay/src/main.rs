#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod account;
mod album_actions;
mod appearance;
mod art;
mod browse;
mod carry;
mod chrome;
mod controls;
mod desktop;
mod folders;
mod frosted;
#[cfg(all(test, feature = "probe", target_os = "linux"))]
mod glyph_fallback;
mod home;
mod i18n;
mod imports;
mod keep_awake;
#[cfg(not(feature = "probe"))]
mod launch;
#[cfg(all(target_os = "linux", not(feature = "probe")))]
mod linux_startup;
mod lyrics;
mod menus;
mod messages;
mod mini;
#[cfg(all(feature = "perf-harness", not(feature = "probe")))]
mod perf;
#[cfg(not(feature = "probe"))]
mod placement;
mod playing;
mod playlists;
mod preferences;
mod prepare;
#[cfg(feature = "probe")]
mod probe;
mod queue;
mod quick;
mod radio;
mod renderer;
mod rooms;
mod scene;
mod search;
mod shell;
mod song;
mod stage;
mod state;
mod stats;
mod transport;
mod ui;
mod undo;
#[cfg(not(feature = "probe"))]
mod unseen;
mod wheel;

#[cfg(not(feature = "probe"))]
use state::Post;
use state::{Page, State, Wake};

fn main() -> std::process::ExitCode {
    // First of all: what loads a library later mustn't look beside the exe either.
    #[cfg(windows)]
    featherplay_platform::process::load_from_system_only();
    #[cfg(all(target_os = "linux", not(feature = "probe")))]
    linux_startup::name_authority_file();
    #[cfg(feature = "probe")]
    let result = probe::run();
    #[cfg(not(feature = "probe"))]
    let result = launch::run();
    if let Err(message) = result {
        failed(&message);
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[allow(
    clippy::print_stderr,
    reason = "Report startup failures to the invoking shell"
)]
fn failed(message: &str) {
    log::error!("{message}");
    featherplay_controller::diagnostics::flush();
    eprintln!("{message}");
}

#[cfg(all(test, windows, target_env = "msvc"))]
mod tests {
    /// The exe tells Windows to look for its libraries in System32 alone, not beside it: the
    /// load flags in its header (`build.rs`).
    #[test]
    fn libraries_beside_the_exe_are_not_looked_for() {
        let exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let u16_at = |at: usize| u16::from_le_bytes(exe[at..at + 2].try_into().unwrap());
        let u32_at = |at: usize| u32::from_le_bytes(exe[at..at + 4].try_into().unwrap()) as usize;
        let pe = u32_at(0x3c);
        let optional = pe + 24;
        assert_eq!(u16_at(optional), 0x20b, "a 64-bit exe");
        if cfg!(unoptimized_debug) {
            let reserve = u32_at(optional + 72);
            assert!(
                reserve >= 4 << 20,
                "shared windows need stack space in unoptimized debug builds"
            );
        }
        // The eleventh data directory is the load configuration, by its address in memory.
        let config = u32_at(optional + 112 + 10 * 8);
        let sections = optional + usize::from(u16_at(pe + 20));
        let at = (0..usize::from(u16_at(pe + 6)))
            .map(|n| sections + n * 40)
            .find_map(|s| {
                let from = u32_at(s + 12);
                (from..from + u32_at(s + 16))
                    .contains(&config)
                    .then(|| config - from + u32_at(s + 20))
            })
            .expect("a load configuration");
        // DependentLoadFlags: LOAD_LIBRARY_SEARCH_SYSTEM32.
        assert_eq!(u16_at(at + 78), 0x800);
    }
}
