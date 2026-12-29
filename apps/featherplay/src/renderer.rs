//! A renderer preference is saved only after the native host has changed painters.

use featherplay_controller::controller::Change;
use featherplay_store::Renderer;

use crate::{State, preferences};

#[cfg(all(windows, any(test, not(feature = "probe"))))]
pub(crate) mod covered;
#[cfg(all(not(feature = "probe"), any(windows, target_os = "linux")))]
mod desktop;
#[cfg(all(windows, not(feature = "probe")))]
mod early;
#[cfg(all(not(feature = "probe"), any(windows, target_os = "linux")))]
mod loss;
#[cfg(all(not(feature = "probe"), any(windows, target_os = "linux")))]
mod switch;
#[cfg(all(not(feature = "probe"), any(windows, target_os = "linux")))]
mod tray;
#[cfg(all(test, windows, not(feature = "probe")))]
pub(crate) use switch::cancel_material;
#[cfg(all(windows, not(feature = "probe")))]
pub(crate) use switch::{keep_opening_material, opened, prepare_material};

/// How the main window is drawn, or was before its graphics went.
#[cfg(not(feature = "probe"))]
#[derive(Clone, Copy)]
pub(crate) struct Drawn {
    pub(crate) by: &'static str,
    /// What holds a graphics device.
    pub(crate) card: &'static str,
}

#[cfg(not(feature = "probe"))]
thread_local! {
    /// As the event loop last went to wait.
    static DRAWN: std::cell::Cell<Drawn> = const {
        std::cell::Cell::new(Drawn { by: "not known", card: "not known" })
    };
    /// The chip that the last device was made on.
    static CHIP: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

#[cfg(not(feature = "probe"))]
pub(crate) fn drawn() -> Drawn {
    DRAWN.get()
}

#[cfg(not(feature = "probe"))]
pub(crate) fn chip() -> String {
    CHIP.with_borrow(String::clone)
}

#[cfg(all(not(feature = "probe"), any(windows, target_os = "linux")))]
type Then = Box<dyn FnOnce(&mut State) + Send>;

#[cfg(all(not(feature = "probe"), any(windows, target_os = "linux")))]
thread_local! {
    static FIRST: std::cell::Cell<Option<(std::time::Instant, Then)>> =
        const { std::cell::Cell::new(None) };
}

/// Runs `then` when the main window has its graphics device or can't have one. A
/// small window that opens before would make a device of its own and keep it.
#[cfg(not(feature = "probe"))]
pub(crate) fn once_drawn(s: &mut State, then: impl FnOnce(&mut State) + Send + 'static) {
    #[cfg(any(windows, target_os = "linux"))]
    if s.settings.renderer == Renderer::Gpu {
        FIRST.set(Some((std::time::Instant::now(), Box::new(then))));
        return;
    }
    then(s);
}

#[derive(Default)]
pub(crate) struct RendererSwitch {
    pending: Option<Renderer>,
    failure: Option<&'static str>,
    #[cfg(all(test, feature = "probe"))]
    pub(crate) hold: bool,
    /// The graphics card was lost and the processor draws, whatever is chosen.
    #[cfg(not(feature = "probe"))]
    away: bool,
    #[cfg(all(windows, not(feature = "probe")))]
    surface_reset: bool,
}

impl RendererSwitch {
    pub(crate) fn pending(&self) -> Option<Renderer> {
        self.pending
    }

    pub(crate) fn failure(&self) -> Option<&'static str> {
        self.failure
    }

    #[cfg(not(feature = "probe"))]
    pub(crate) fn away(&self) -> bool {
        self.away
    }
}

pub(crate) fn request(s: &mut State, choice: Renderer) {
    if s.renderer.pending == Some(choice) {
        return;
    }
    s.renderer.failure = None;
    #[cfg(all(test, feature = "probe"))]
    if s.renderer.hold {
        s.renderer.pending = Some(choice);
        return;
    }
    #[cfg(all(not(feature = "probe"), any(windows, target_os = "linux")))]
    {
        s.renderer.pending = Some(choice);
        switch::request(choice);
        loss::chosen();
        s.wake()();
    }
    #[cfg(any(feature = "probe", not(any(windows, target_os = "linux"))))]
    save(s, choice);
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn answer(s: &mut State, result: Result<(), &'static str>) {
    let choice = s.renderer.pending.take().unwrap();
    s.renderer.failure = result.err();
    if result.is_ok() {
        save(s, choice);
    }
}

fn save(s: &mut State, choice: Renderer) {
    if s.settings.renderer != choice && !preferences::save(s, Change::Renderer(choice)) {
        s.renderer.failure = Some(/* tr */ "Couldn't save your choice. Try again.");
    }
}

/// The title bar of the open window follows the setting.
#[cfg(all(target_os = "linux", not(feature = "probe")))]
pub(crate) fn request_title_bar(s: &State) {
    switch::request_title_bar(s.settings.system_title_bar);
    s.wake()();
}

#[cfg(all(target_os = "linux", not(feature = "probe")))]
pub(crate) fn keep_frame(page: rune::El, cx: &rune::Cx<State>) -> rune::El {
    switch::keep_frame(page, cx)
}

#[cfg(all(windows, not(feature = "probe")))]
pub(crate) fn request_material(backdrop: rune::WindowBackdrop) {
    switch::request_material(backdrop);
}

/// The second try for a lost card waits while Quick search is open.
#[cfg(not(feature = "probe"))]
pub(crate) fn quick_closed() {
    #[cfg(any(windows, target_os = "linux"))]
    loss::quick_closed();
}

/// A small window could not be shown. It gets a second try.
#[cfg(not(feature = "probe"))]
pub(crate) fn refused(s: &mut State, handle: &rune::AppHandle<State>) {
    #[cfg(any(windows, target_os = "linux"))]
    {
        let _ = (s, handle);
        loss::refused();
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        crate::appearance::release_overlays(s, false);
        crate::appearance::restore_overlays(s, handle, false);
    }
}

#[cfg(not(feature = "probe"))]
pub(crate) fn run(app: rune::App<State>) -> Result<(), String> {
    #[cfg(any(windows, target_os = "linux"))]
    return desktop::run(app);
    #[cfg(not(any(windows, target_os = "linux")))]
    app.try_run()
}
