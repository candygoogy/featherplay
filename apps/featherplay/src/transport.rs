//! The controller future stays on its own thread. The window drains events on wake.
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use featherplay_controller::catalog::Catalog;
#[cfg(not(feature = "probe"))]
use featherplay_controller::controller::Options;
use featherplay_controller::controller::{Action, Controller, UiEvent, UiLink};
use featherplay_integrations::UiCommand;
use featherplay_store::{Paths, Settings};
use tokio::runtime::{Builder, Handle};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use crate::Wake;

#[cfg(feature = "probe")]
mod offline;

/// The longest a quit waits for the controller's last saves and goodbyes.
pub(crate) const QUIT: Duration = Duration::from_secs(12);

/// Move the window's initial settings into State as soon as the worker is launched.
pub(crate) struct WindowStart {
    pub transport: Transport,
    pub settings: Settings,
    pub language: crate::i18n::Language,
}

pub(crate) struct Transport {
    pub actions: UnboundedSender<Action>,
    #[cfg(all(test, feature = "probe"))]
    controller_actions: UnboundedSender<Action>,
    pub commands: UnboundedSender<UiCommand>,
    pub events: mpsc::Receiver<UiEvent>,
    pub catalog: Catalog,
    pub runtime: Handle,
    pub startup: Startup,
    shutdown: Arc<Shutdown>,
}

type Running = (oneshot::Sender<()>, mpsc::Receiver<()>);

/// Ends the controller once, whoever asks first.
struct Shutdown {
    startup: Startup,
    actions: UnboundedSender<Action>,
    running: Mutex<Option<Running>>,
}

/// What `last` ends: Rune gives it no state.
#[cfg(any(all(test, windows), not(feature = "probe")))]
static LAST: Mutex<Option<Arc<Shutdown>>> = Mutex::new(None);

/// The last step of a quit, with the windows gone. Rune then ends the process without
/// running a destructor. Unlike `App::on_quit` it never runs for a Windows shutdown that
/// is called off, after which the player goes on.
#[cfg(any(all(test, windows), not(feature = "probe")))]
pub(crate) fn last() {
    let shutdown = LAST.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(Err(error)) = shutdown.as_ref().map(|s| s.stop()) {
        featherplay_controller::log!("{error}");
    }
    // A controller that fell over ended before the window's own last saves.
    if !featherplay_controller::task::finish_writes(Duration::from_secs(3)) {
        featherplay_controller::log!("quit: saves still running; not waiting longer");
    }
    // Rune would end it with success, and `main` never hears of this.
    #[cfg(not(feature = "probe"))]
    if let Some(Err(error)) = shutdown.map(|s| s.startup.check()) {
        crate::failed(&error);
        rune::exit_deadline(Duration::from_secs(2));
        std::process::exit(1);
    }
    featherplay_controller::diagnostics::flush();
}

// Ready, cancellation and the watchdog compete for one decision. A driver
// returning after shutdown or timeout must never start playback or save a session.
#[derive(Clone, Default)]
pub(crate) struct Startup(Arc<OnceLock<Outcome>>);

enum Outcome {
    Ready {
        proxy: String,
        use_saved_proxy_auth: bool,
    },
    Failed(String),
    Cancelled,
}

impl Startup {
    fn ready(&self, settings: &Settings) -> bool {
        self.0
            .set(Outcome::Ready {
                proxy: settings.proxy.clone(),
                use_saved_proxy_auth: settings.use_saved_proxy_auth,
            })
            .is_ok()
    }

    fn fail(&self, message: String, wake: &Wake) {
        if self.0.set(Outcome::Failed(message)).is_ok() {
            wake();
        }
    }

    #[cfg(not(feature = "probe"))]
    pub fn check(&self) -> Result<(), String> {
        match self.0.get() {
            Some(Outcome::Failed(message)) => Err(message.clone()),
            _ => Ok(()),
        }
    }
}

impl Transport {
    #[cfg(not(feature = "probe"))]
    pub fn start(options: Options, wake: Wake) -> Result<WindowStart, String> {
        // Only local preferences are needed to create and place the window.
        let paths = Paths::resolve();
        let mut settings = Settings::load(&paths);
        if cfg!(target_os = "linux") && !Settings::saved(&paths) {
            settings.theme = featherplay_store::ThemeMode::System;
        }
        // A legacy proxy may still contain credentials. Only the worker
        // needs it until the migration has run.
        let proxy = std::mem::take(&mut settings.proxy);
        let window = settings.clone();
        settings.proxy = proxy;
        Self::launch(window, wake.clone(), wake, move |link| {
            Controller::apply_startup_proxy(&mut settings, &paths);
            #[cfg(feature = "perf-harness")]
            let options = crate::perf::prepare(&link.catalog, options)?;
            Ok((Controller::start(options, link, Some(settings)), ()))
        })
    }

    #[cfg(feature = "probe")]
    pub fn offline(
        wake: Wake,
        set: featherplay_controller::fixtures::FixtureSet,
    ) -> Result<WindowStart, String> {
        // Headless callers need the local catalog and the test controller's
        // settings immediately. Keep startup signals separate from event wakes.
        let (ready, wait) = mpsc::channel();
        let notify = Arc::new(move || {
            let _ = ready.send(());
        });
        let settings = offline::settings();
        let window = Self::launch(settings.clone(), wake, notify, move |link| {
            offline::prepare(link, set, settings)
        })?;
        wait.recv_timeout(Duration::from_secs(45))
            .map_err(|e| format!("Could not start offline controller: {e}"))?;
        match window.transport.startup.0.get() {
            Some(Outcome::Ready { .. }) => Ok(window),
            Some(Outcome::Failed(error)) => Err(error.clone()),
            _ => Err("Offline startup cancelled".into()),
        }
    }

    /// One whose controller never starts, for the windows' own tests.
    #[cfg(all(test, not(feature = "probe")))]
    pub fn stalled() -> WindowStart {
        let quiet: Wake = Arc::new(|| {});
        let never = |link| Ok((std::future::pending(), link));
        Self::launch(Settings::default(), quiet.clone(), quiet, never).unwrap()
    }

    pub fn startup(&self) -> Option<Result<(), &str>> {
        match self.startup.0.get()? {
            Outcome::Ready { .. } => Some(Ok(())),
            Outcome::Failed(error) => Some(Err(error)),
            Outcome::Cancelled => None,
        }
    }

    /// The worker may have migrated legacy credentials to the OS keyring.
    /// Preserve any UI-only changes (including the probe's theme override).
    pub fn sync_proxy(&self, settings: &mut Settings) {
        if let Some(Outcome::Ready {
            proxy,
            use_saved_proxy_auth,
        }) = self.startup.0.get()
        {
            settings.proxy.clone_from(proxy);
            settings.use_saved_proxy_auth = *use_saved_proxy_auth;
        }
    }

    fn launch<F, G>(
        settings: Settings,
        wake: Wake,
        notify: Wake,
        prepare: impl FnOnce(UiLink) -> Result<(F, G), String> + Send + 'static,
    ) -> Result<WindowStart, String>
    where
        F: Future<Output = Result<Controller, String>>,
    {
        // The worker can send translated messages before the window opens.
        let language = crate::i18n::Language::new(&settings);
        let workers = thread::available_parallelism().map_or(4, |n| n.get().min(4));
        let rt = Builder::new_multi_thread()
            .worker_threads(workers)
            .thread_name("featherplay-tokio")
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let runtime = rt.handle().clone();
        let catalog = Catalog::new(runtime.clone()).map_err(|e| e.to_string())?;
        let (cancel, cancelled) = oneshot::channel();
        let (finished, done) = mpsc::channel();
        let (actions, input) = unbounded_channel();
        let (commands, controls) = unbounded_channel();
        let (output, events) = mpsc::channel();
        let startup = Startup::default();
        let status = startup.clone();
        let on_exit = WakeOnExit {
            wake: wake.clone(),
            status: status.clone(),
            notify: notify.clone(),
        };
        let link = UiLink {
            commands: controls,
            controls: commands.downgrade(),
            actions: input,
            events: Box::new(move |event| {
                if output.send(event).is_ok() {
                    wake();
                }
            }),
            catalog: catalog.clone(),
        };
        thread::Builder::new()
            .name("featherplay-controller".into())
            .spawn(move || {
                let exit = on_exit;
                // A timer on another worker can still wake the window if the
                // controller is blocked in native device or keyring code.
                let watchdog = rt.spawn({
                    let status = status.clone();
                    let notify = notify.clone();
                    async move {
                        tokio::time::sleep(Duration::from_secs(40)).await;
                        status.fail("Controller startup timed out".into(), &notify);
                    }
                });
                // Keep the probe's temporary home alive through runtime shutdown.
                let mut guard = None;
                let result = rt.block_on(async {
                    let controller = tokio::select! {
                        biased;
                        _ = cancelled => return Ok(()),
                        result = async {
                            let (start, keep) = prepare(link)?;
                            guard = Some(keep);
                            start.await
                        } => result?,
                    };
                    watchdog.abort();
                    if status.ready(controller.settings()) {
                        notify();
                        controller.run().await;
                    }
                    Ok::<_, String>(())
                });
                if let Err(error) = result {
                    status.fail(error, &notify);
                }
                #[cfg(not(feature = "probe"))]
                featherplay_platform::session_end::saved();
                rt.shutdown_timeout(Duration::from_secs(2));
                drop(guard);
                drop(exit);
                let _ = finished.send(());
            })
            .map_err(|e| e.to_string())?;
        let shutdown = Arc::new(Shutdown {
            startup: startup.clone(),
            actions: actions.clone(),
            running: Mutex::new(Some((cancel, done))),
        });
        let transport = Self {
            #[cfg(all(test, feature = "probe"))]
            controller_actions: actions.clone(),
            actions,
            commands,
            events,
            catalog,
            runtime,
            startup,
            shutdown,
        };
        Ok(WindowStart {
            transport,
            settings,
            language,
        })
    }

    /// Intercept UI commands without intercepting shutdown on assertion failure.
    #[cfg(any(test, feature = "probe"))]
    pub(crate) fn capture_actions(&mut self) -> tokio::sync::mpsc::UnboundedReceiver<Action> {
        let (send, received) = unbounded_channel();
        self.actions = send;
        received
    }

    /// Takes over what the controller says as well: its own news can come late, over what a
    /// test tells in its place. Keep the sender, or the window closes.
    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn scripted(
        &mut self,
    ) -> (
        tokio::sync::mpsc::UnboundedReceiver<Action>,
        mpsc::Sender<UiEvent>,
    ) {
        let (send, events) = mpsc::channel();
        self.events = events;
        (self.capture_actions(), send)
    }

    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn restore_actions(&mut self) {
        self.actions.clone_from(&self.controller_actions);
    }

    /// Has `last` end this one.
    #[cfg(any(all(test, windows), not(feature = "probe")))]
    pub fn end_last(&self) {
        *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(self.shutdown.clone());
    }

    pub fn stop(&self) -> Result<(), &'static str> {
        self.shutdown.stop()
    }
}

impl Shutdown {
    fn stop(&self) -> Result<(), &'static str> {
        let running = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some((cancel, done)) = running else {
            return Ok(());
        };
        let _ = self.startup.0.set(Outcome::Cancelled);
        let _ = cancel.send(());
        let timeout = if matches!(self.startup.0.get(), Some(Outcome::Ready { .. })) {
            // Keep the command channel open so Quit follows pending settings on actions.
            let _ = self.actions.send(Action::Quit);
            QUIT
        } else {
            Duration::from_secs(3)
        };
        done.recv_timeout(timeout).map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => "Controller shutdown timed out",
            mpsc::RecvTimeoutError::Disconnected => "Controller thread panicked",
        })
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            featherplay_controller::log!("{error}");
        }
    }
}

// Ctrl+C, a desktop Quit and a panic all disconnect events. Wake a sleeping window
// after the sender has gone so it can observe that disconnection.
struct WakeOnExit {
    wake: Wake,
    status: Startup,
    notify: Wake,
}

impl Drop for WakeOnExit {
    fn drop(&mut self) {
        if thread::panicking() {
            self.status
                .fail("Controller thread panicked".into(), &self.notify);
        }
        (self.wake)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(feature = "probe"))]
    fn startup_syncs_only_the_effective_proxy() {
        let WindowStart {
            transport,
            mut settings,
            ..
        } = Transport::stalled();
        settings.start_in_tray = true;
        let worker = Settings {
            proxy: "http://127.0.0.1:8080".into(),
            use_saved_proxy_auth: false,
            ..Settings::default()
        };
        assert!(transport.startup.ready(&worker));
        transport.sync_proxy(&mut settings);
        assert_eq!(settings.proxy, worker.proxy);
        assert!(!settings.use_saved_proxy_auth);
        assert!(settings.start_in_tray);
    }

    #[test]
    fn window_gets_settings_before_startup_and_is_woken_on_failure() {
        let (release, stalled) = oneshot::channel();
        let (send, notified) = mpsc::channel();
        let settings = Settings {
            start_in_tray: true,
            ..Default::default()
        };
        let window = Transport::launch(
            settings,
            Arc::new(|| {}),
            Arc::new(move || send.send(()).unwrap()),
            move |link| {
                (link.events)(UiEvent::Account { signed_in: true });
                Ok((
                    async move {
                        stalled.await.unwrap();
                        Err("audio unavailable".into())
                    },
                    (),
                ))
            },
        )
        .unwrap();
        assert!(window.settings.start_in_tray);
        let transport = window.transport;
        assert_eq!(transport.startup(), None);
        release.send(()).unwrap();
        notified.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(transport.startup(), Some(Err("audio unavailable")));
        transport.stop().unwrap();
        #[cfg(not(feature = "probe"))]
        assert_eq!(transport.startup.check().unwrap_err(), "audio unavailable");
    }

    #[test]
    fn shutdown_cancels_pending_startup_without_waiting_for_the_deadline() {
        let (send, entered) = mpsc::channel();
        let transport = Transport::launch(
            Settings::default(),
            Arc::new(|| {}),
            Arc::new(|| {}),
            move |link| {
                Ok((
                    async move {
                        send.send(()).unwrap();
                        std::future::pending().await
                    },
                    link,
                ))
            },
        )
        .unwrap()
        .transport;
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        transport.stop().unwrap();
        transport.stop().unwrap();
        assert!(transport.actions.is_closed());
        assert!(matches!(
            transport.startup.0.get(),
            Some(Outcome::Cancelled)
        ));
    }
}
