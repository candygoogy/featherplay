//! Live desktop startup. Only the first instance of a home opens its log,
//! restores settings and starts the controller. Keep its guard through shutdown.

mod arguments;
mod registration;
#[cfg(windows)]
pub(crate) use registration::window_icon;

use std::time::{Duration, Instant};

use featherplay_controller::{diagnostics, log};
use featherplay_core::tr;
use featherplay_platform::{instance, session_end::Ask};
use featherplay_store::Paths;

use crate::{
    State, desktop,
    transport::{QUIT, Transport},
};
use arguments::{Launch, Mode};

const USAGE: &str = "usage: featherplay [--autostart] [--play <videoId>] [--volume <0..1>] [--start-at <secs>] [--timing] [--quick-search]
       featherplay featherplay://join/<code>
       featherplay --unregister
       featherplay --version";

pub(crate) fn run() -> Result<(), String> {
    #[cfg(windows)]
    check_uninstall()?;
    diagnostics::uptime();
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().map_err(|_| "invalid startup argument"))
        .collect::<Result<_, _>>()?;
    match arguments::parse(args).map_err(|e| format!("featherplay: {e}\n{USAGE}"))? {
        Mode::Preprocess => {
            // This child uses stdio as its protocol. The resolver prints its
            // own error, so don't append the normal startup failure message.
            if !featherplay_streams::preprocess_stdio() {
                std::process::exit(1);
            }
            Ok(())
        }
        #[allow(clippy::print_stdout, reason = "package managers read --version")]
        Mode::Version => {
            println!("featherplay {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Mode::Unregister => {
            diagnostics::start(&Paths::resolve(), false);
            let result = registration::unregister();
            diagnostics::flush();
            result
        }
        Mode::Player(launch) => {
            let _guard = match claim(launch.ask) {
                Start::Run(guard) => guard,
                Start::Exit => return Ok(()),
                Start::Unanswered => return Err(unanswered()),
            };
            #[cfg(windows)]
            check_uninstall()?;
            let paths = Paths::resolve();
            let open = paths.keep_for_user();
            diagnostics::start(&paths, true);
            for why in open {
                log!("{why}");
            }
            let result = player(launch);
            diagnostics::flush();
            result
        }
    }
}

#[cfg(windows)]
fn check_uninstall() -> Result<(), String> {
    if featherplay_platform::installer::uninstalling()
        && std::env::var_os("FEATHERPLAY_HOME").is_none_or(|home| home.is_empty())
    {
        return Err("uninstall in progress".into());
    }
    Ok(())
}

enum Start {
    Run(Option<instance::Guard>),
    /// The first one took the request.
    Exit,
    /// The guard is held, and nobody answers: the first one hangs, or another program took
    /// the guard's name.
    Unanswered,
}

/// How long a second launch waits for the first: through a whole quit, its window's end and
/// its log's last lines too.
const PATIENCE: Duration = QUIT.saturating_add(Duration::from_secs(5));

/// Says that the first one doesn't answer, in the system's own message: this run has no
/// window. The settings are the first one's to read, so the system's language it is.
fn unanswered() -> String {
    crate::i18n::Language::new(&featherplay_store::Settings::default());
    let text = tr!(
        "featherplay seems to be running already, but it isn't answering. End it and start it again, or restart your PC."
    );
    featherplay_platform::notify::alert("featherplay", text);
    text.to_owned()
}

fn claim(ask: Ask) -> Start {
    let key = instance::key(std::env::var_os("FEATHERPLAY_HOME").as_deref());
    claim_within(&key, ask, PATIENCE, || {
        instance::ask(&key, ask).unwrap_or_else(|e| {
            log!("single instance: {e}");
            false
        })
    })
}

/// A second launch may find the first still starting or saving on exit.
/// Give it time to accept the request or hand over the guard.
fn claim_within(key: &str, ask: Ask, patience: Duration, asked: impl Fn() -> bool) -> Start {
    let mut running = match instance::claim(&instance::mutex_name(key)) {
        Ok(instance::Claim::First(guard)) => return Start::Run(Some(guard)),
        Ok(instance::Claim::Running(running)) => running,
        Err(e) => {
            log!("single instance: {e}; starting anyway");
            return Start::Run(None);
        }
    };
    let deadline = Instant::now() + patience;
    loop {
        if asked() {
            let answer = match ask {
                Ask::Show => "it showed its window",
                Ask::QuickSearch => "it opened the quick search",
                Ask::Join(_) => "it looked up the room",
            };
            log!("featherplay is already running; {answer}");
            return Start::Exit;
        }
        running = match running.wait(Duration::from_millis(250)) {
            Ok(guard) => return Start::Run(Some(guard)),
            Err(running) => running,
        };
        if Instant::now() >= deadline {
            log!("featherplay is already running but didn't answer; not starting another");
            return Start::Unanswered;
        }
    }
}

fn player(launch: Launch) -> Result<(), String> {
    featherplay_platform::memory::tune_allocator();
    #[cfg(target_os = "linux")]
    {
        crate::linux_startup::check()?;
        rune::set_app_id(featherplay_platform::APP_ID);
        registration::app_icon();
        // Report missing scripts and the desktop's matching font packages.
        featherplay_platform::fonts::fallback_families();
    }
    let (wake, waker) = crate::state::bridge();
    let desktop = desktop::listen(wake.clone());
    registration::startup();

    let quiet = launch.autostart && launch.ask == Ask::Show && launch.options.play.is_none();
    let window = Transport::start(launch.options, wake)?;
    window.transport.end_last();
    rune::fast_exit(crate::transport::last);
    let startup = window.transport.startup.clone();
    let mut state = State::new(window, waker);
    state.desktop = desktop;
    #[cfg(feature = "perf-harness")]
    let perf_error = {
        // State drains posts after the controller's initial events, so the
        // script cannot issue actions against an uninitialized catalog.
        let (send, error) = std::sync::mpsc::channel();
        state.post().send(move |s| {
            if let Err(message) = crate::perf::start(s) {
                let _ = send.send(message);
                s.quit();
            }
        });
        error
    };

    let settings = state.settings.clone();
    let tray = quiet && settings.start_in_tray;
    // Never let Rune reparse process arguments, including external links.
    #[cfg(windows)]
    let install = crate::chrome::installer(&state);
    #[cfg(windows)]
    let release = desktop::release_window(&mut state);
    let mut app = crate::shell::app(state).args([]);
    app = app.on_focus(|s, focused, tx| {
        s.desktop.focused = focused;
        tx.live_only();
    });
    #[cfg(windows)]
    {
        app = app.on_window_released(release).on_window(move |w| {
            registration::window_icon(w);
            install(w);
            crate::renderer::opened(w);
        });
    }
    if quiet {
        app = app.open_inactive();
    }
    if tray {
        // Wayland defers creation of a hidden window. Keep it visible until
        // on_ready starts the tray, otherwise nothing can reopen it.
        app.window_options.visible = cfg!(target_os = "linux")
            && ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
                .iter()
                .any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty()));
    }
    let handle = app.handle();
    app = app.on_ready(move |window| {
        let window = window.clone();
        let overlays = handle.clone();
        handle.update(move |s, _| {
            // Rune calls on_ready for each native creation, including
            // Wayland reveals and Windows transparency changes.
            if s.desktop.window.replace(window).is_some() {
                #[cfg(windows)]
                desktop::window_replaced(s);
                return;
            }
            desktop::setup(s);
            let lyrics = overlays.clone();
            let attach = move |s: &mut State| crate::lyrics::attach_first(s, lyrics);
            if tray {
                attach(s);
            } else {
                crate::renderer::once_drawn(s, attach);
            }
            crate::mini::attach(s, overlays.clone());
            crate::quick::attach(s, overlays.clone());
            if tray {
                desktop::start_in_tray(s, overlays);
            } else if !quiet {
                desktop::request(s, launch.ask);
            }
        });
    });

    let mut timing = launch.timing;
    if timing || cfg!(feature = "perf-harness") {
        app = app.on_frame_drawn(move |_| {
            #[cfg(feature = "perf-harness")]
            crate::perf::painted();
            #[allow(
                clippy::print_stderr,
                reason = "--timing reports the first drawn frame"
            )]
            if std::mem::take(&mut timing) {
                eprintln!("first_frame_ms={}", diagnostics::uptime().as_millis());
            }
        });
    }
    let app = crate::placement::configure(app, &settings);
    crate::renderer::run(crate::appearance::configure(app, &settings))?;
    #[cfg(feature = "perf-harness")]
    if let Ok(error) = perf_error.try_recv() {
        return Err(error);
    }
    startup.check()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// A guard held by one that never answers ends in a word about it, not in silence, and
    /// one let go during the wait starts.
    #[test]
    fn a_first_one_that_does_not_answer_is_said() {
        assert!(PATIENCE > QUIT);
        let key = format!("featherplay-test-unanswered-{}", std::process::id());
        let (held, holding) = mpsc::channel();
        let (let_go, wait) = mpsc::channel::<()>();
        let name = instance::mutex_name(&key);
        let first = std::thread::spawn(move || {
            let guard = instance::claim(&name).expect("the guard");
            assert!(matches!(guard, instance::Claim::First(_)));
            held.send(()).unwrap();
            let _ = wait.recv();
        });
        holding.recv().unwrap();
        let start = |patience, answers| claim_within(&key, Ask::Show, patience, move || answers);
        let short = Duration::from_millis(300);
        assert!(matches!(start(short, false), Start::Unanswered));
        assert!(matches!(start(short, true), Start::Exit));
        let_go.send(()).unwrap();
        assert!(matches!(
            start(Duration::from_secs(30), false),
            Start::Run(Some(_))
        ));
        first.join().unwrap();
    }
}
