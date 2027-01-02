//! Run one renderer request at the end of a UI turn. Rune owns every
//! background job and wakes the loop on completion. No timers when idle.

use std::cell::Cell;
#[cfg(windows)]
use std::time::{Duration, Instant};

#[cfg(windows)]
use featherplay_platform::window;
use featherplay_store::Renderer;
use rune::{AppHandle, CpuFirst, RenderTier, WindowBackdrop};
#[cfg(target_os = "linux")]
use rune_host::window::linux::handover::{GpuJob, SurfaceMode};
#[cfg(windows)]
use rune_host::window::win32::handover::{GpuJob, SurfaceMode};
use rune_host::window::{WakeEvent, Windows, host::Host};
use rune_window::event_loop::ActiveEventLoop;
#[cfg(windows)]
use rune_window::{raw_window_handle::HasWindowHandle, window::WindowId};

use super::State;
#[cfg(windows)]
use super::loss::wake_by;

thread_local! {
    // The Settings handler and the event loop run on the same thread.
    static REQUEST: Cell<Option<Renderer>> = const { Cell::new(None) };
    /// Whether the desktop is to draw the title bar.
    #[cfg(target_os = "linux")]
    static TITLE_BAR: Cell<Option<bool>> = const { Cell::new(None) };
    /// Whether Rune draws the title bar where the desktop is asked for one.
    #[cfg(target_os = "linux")]
    static STANDS_IN: Cell<bool> = const { Cell::new(false) };
    #[cfg(windows)]
    static MATERIAL: Cell<Option<WindowBackdrop>> = const { Cell::new(None) };
    /// Only until the first CPU to hardware handover, or a change of mind.
    #[cfg(windows)]
    static OPENING: Cell<Option<WindowBackdrop>> = const { Cell::new(None) };
    /// What was over the window that opens again.
    #[cfg(windows)]
    static ABOVE: Cell<Option<window::Handle>> = const { Cell::new(None) };
    /// The window that was replaced, as long as it stays (`end_overlap`).
    #[cfg(windows)]
    static REPLACED: Cell<Option<rune_host::window::surface::Win>> = const { Cell::new(None) };
    /// Until when at most. None once the new one's first picture is on screen.
    #[cfg(windows)]
    static UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// How long a replaced window waits for the first picture of the new one.
#[cfg(windows)]
const OVERLAP: Duration = Duration::from_secs(2);

pub(super) fn request(choice: Renderer) {
    #[cfg(windows)]
    OPENING.set(None);
    REQUEST.set(Some(choice));
}

#[cfg(target_os = "linux")]
pub(super) fn request_title_bar(system: bool) {
    TITLE_BAR.set(Some(system));
}

/// Before the first window is made.
#[cfg(target_os = "linux")]
pub(super) fn know_desktop(events: &ActiveEventLoop) {
    STANDS_IN.set(rune_host::window::titlebar::linux::choose(events, None));
}

/// Rune puts a frame around the page only with a title bar of its own. Without
/// one it stays here, or the page would be another one after the title bar
/// changed, back at its top and without the focus.
#[cfg(target_os = "linux")]
pub(super) fn keep_frame(page: rune::El, cx: &rune::Cx<State>) -> rune::El {
    use rune::DecorationMode::Server;
    use rune_host::window::titlebar::{linux, resize_edges_frame};

    let edges = cx.decoration_mode() == Server && linux::no_grab_compositor();
    if cx.chrome_insets().height > 0. || STANDS_IN.get() || edges {
        return page;
    }
    resize_edges_frame(page, linux::Sides::NONE, 1., false)
}

/// Rune asks for its own frame or the desktop's only as it makes a window. Here
/// the open one takes the other, and any later one is made with it.
#[cfg(target_os = "linux")]
pub(super) fn apply_title_bar(events: &ActiveEventLoop, windows: &mut Windows) {
    use rune_host::window::{chrome::sync_chrome_core, titlebar::linux::choose};

    let Some(system) = TITLE_BAR.take() else {
        return;
    };
    let Some(host) = primary(windows) else {
        return;
    };
    host.in_turn(|host| {
        host.titlebar = (!system).then(crate::chrome::title_bar);
        // Without the desktop's, Rune draws one above the page.
        let own = choose(events, host.titlebar);
        let Some(w) = &mut host.win else { return };
        if w.native.own_frame != own {
            w.native.own_frame = own;
            w.window.set_decorations(!own);
        }
        sync_chrome_core(host.app.rt_mut(), w, host.chrome, host.titlebar);
        w.request_redraw();
    });
}

#[cfg(windows)]
pub(crate) fn prepare_material(backdrop: WindowBackdrop, visible: bool, mode: CpuFirst) {
    let handover = backdrop.is_active() && visible && mode == CpuFirst::Auto;
    OPENING.set(handover.then_some(backdrop));
}

#[cfg(windows)]
pub(crate) fn keep_opening_material(next: WindowBackdrop) {
    if OPENING.get().is_some_and(|opening| opening != next) {
        OPENING.set(None);
    }
}

#[cfg(windows)]
pub(super) fn request_material(backdrop: WindowBackdrop) {
    OPENING.set(None);
    MATERIAL.set(Some(backdrop));
}

/// Forgets what was asked for, and says what that was.
#[cfg(windows)]
pub(crate) fn cancel_material() -> Option<WindowBackdrop> {
    OPENING.set(None);
    MATERIAL.take()
}

pub(super) fn primary(windows: &mut Windows) -> Option<&mut Host> {
    windows.hosts.first_mut()?.as_mut()?.as_inspect_host()
}

#[cfg(windows)]
pub(super) fn defer_window(visible: bool, mode: CpuFirst) -> bool {
    !visible && mode == CpuFirst::Only
}

/// Wayland destroys the CPU surface on hide. Rune's worker then posts
/// GpuReady(slot) without a job identifier. Do not start a second idle
/// probe on the replacement until the old wake has reached its slot.
#[cfg(any(test, target_os = "linux"))]
#[derive(Default)]
pub(super) struct WaylandWarm(Option<CpuFirst>);

#[cfg(any(test, target_os = "linux"))]
impl WaylandWarm {
    pub(super) fn pending(&self) -> bool {
        self.0.is_some()
    }

    fn hold(&mut self, policy: &mut CpuFirst) {
        self.0
            .get_or_insert_with(|| std::mem::replace(policy, CpuFirst::Only));
    }

    fn release(&mut self, policy: &mut CpuFirst) {
        if let Some(previous) = self.0.take() {
            *policy = previous;
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn observe(&mut self, windows: &mut Windows) {
        if !self.pending()
            && let Some(host) = primary(windows)
            && host.wayland
            && let Some(w) = &host.win
            && matches!(
                w.native.mode,
                SurfaceMode::Cpu {
                    job: GpuJob::Building { .. },
                    ..
                }
            )
        {
            self.hold(&mut host.cpu_first);
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn ready(&mut self, windows: &mut Windows) {
        if let Some(host) = primary(windows) {
            self.release(&mut host.cpu_first);
        }
    }
}

const OVERRIDE: &str = /* tr */ "The RUNE_CPU_FIRST environment setting overrides this choice.";
const GPU_FAILED: &str = /* tr */
    "The graphics card is unavailable. Drawing with the processor.";
const CPU_FAILED: &str = /* tr */ "This window couldn't switch to the processor.";
const WINDOW_CLOSED: &str = /* tr */ "Show the window and try switching again.";

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Switch {
    #[default]
    Idle,
    Requested(Renderer),
    Promoting,
    OpeningCpu,
}

impl Switch {
    pub(super) fn advance(
        &mut self,
        events: &ActiveEventLoop,
        windows: &mut Windows,
        handle: &AppHandle<State>,
    ) {
        if let Some(choice) = REQUEST.take() {
            *self = Self::Requested(choice);
        }
        let Some(choice) = self.choice() else { return };
        let Some(host) = primary(windows) else {
            return;
        };
        let surface = surface(host);
        let action = self.action(surface);
        let outcome = if matches!(self, Self::Requested(_))
            && !allowed(
                choice,
                CpuFirst::Only.effective(),
                CpuFirst::Auto.effective(),
            ) {
            Some(Err(OVERRIDE))
        } else {
            #[cfg(windows)]
            if matches!(action, Action::Replace | Action::Restore) {
                // A second click can supersede this request before the new window
                // has drawn. Reconcile its material with whichever choice wins.
                handle.update(|s, _| s.renderer.surface_reset = true);
            }
            host.in_turn(|host| self.step(events, host, choice, surface, action))
        };
        let Some(result) = outcome else { return };
        *self = Self::Idle;
        #[cfg(windows)]
        let overlays = handle.clone();
        handle.update(move |s, _| {
            if !s.renderer.finish(choice, result) {
                return;
            }
            let changed = result.is_ok() && s.settings.renderer != choice;
            if changed {
                super::save(s, choice);
            }
            #[cfg(windows)]
            if s.renderer.refresh_overlays(changed) {
                crate::appearance::renderer_changed(s, overlays);
            }
        });
    }

    fn choice(self) -> Option<Renderer> {
        match self {
            Self::Idle => None,
            Self::Requested(choice) => Some(choice),
            Self::Promoting => Some(Renderer::Gpu),
            Self::OpeningCpu => Some(Renderer::Software),
        }
    }

    fn step(
        &mut self,
        events: &ActiveEventLoop,
        host: &mut Host,
        choice: Renderer,
        surface: Surface,
        action: Action,
    ) -> Option<Result<(), &'static str>> {
        match action {
            Action::Wait => None,
            Action::Promote => {
                *self = Self::Promoting;
                promote(host);
                None
            }
            Action::Replace => {
                *self = Self::OpeningCpu;
                if let Err(message) = reopen_on_cpu(events, host) {
                    return Some(Err(message));
                }
                None
            }
            Action::Restore => {
                // A failed Vulkan attach on an explicit-sync Wayland compositor
                // cannot revive the retired CPU presenter on the old surface.
                Some(reopen_on_cpu(events, host).and(Err(GPU_FAILED)))
            }
            Action::UseCpu => {
                settle_cpu(host);
                Some(if choice == Renderer::Gpu {
                    Err(GPU_FAILED)
                } else {
                    Ok(())
                })
            }
            Action::UseGpu => {
                host.cpu_first = CpuFirst::Auto;
                Some(if choice == Renderer::Software {
                    Err(CPU_FAILED)
                } else if surface == Surface::SoftwareGpu {
                    Err(GPU_FAILED)
                } else {
                    Ok(())
                })
            }
        }
    }

    fn action(self, surface: Surface) -> Action {
        use Surface::*;
        match (self, surface) {
            (Self::Idle, _) | (_, Hidden | Busy) => Action::Wait,
            (Self::Requested(Renderer::Gpu), Cpu | FreshCpu) | (Self::Promoting, FreshCpu) => {
                Action::Promote
            }
            (_, Cpu | FreshCpu) => Action::UseCpu,
            (Self::Requested(Renderer::Software), _) => Action::Replace,
            (Self::Promoting, Lost | SoftwareGpu) => Action::Restore,
            (_, Lost) => Action::Wait,
            (_, Hardware | SoftwareGpu) => Action::UseGpu,
        }
    }
}

impl super::RendererSwitch {
    fn finish(&mut self, choice: Renderer, result: Result<(), &'static str>) -> bool {
        if self.pending != Some(choice) {
            return false;
        }
        self.pending = None;
        self.failure = result.err();
        if result.is_ok() && std::mem::take(&mut self.away) {
            #[cfg(windows)]
            {
                self.surface_reset = true;
            }
        }
        true
    }

    #[cfg(windows)]
    fn refresh_overlays(&mut self, changed: bool) -> bool {
        std::mem::take(&mut self.surface_reset) || changed
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Surface {
    Hidden,
    FreshCpu,
    Cpu,
    Busy,
    Hardware,
    SoftwareGpu,
    Lost,
}

pub(super) fn surface(host: &Host) -> Surface {
    // Hide-to-tray can release the native window on Wayland while a GPU
    // worker completes. Resolve the request against the surface on reveal.
    let Some(w) = host.shown_win().filter(|w| !w.minimized()) else {
        return Surface::Hidden;
    };
    match &w.native.mode {
        SurfaceMode::Cpu {
            job: GpuJob::Building { .. },
            ..
        } => Surface::Busy,
        SurfaceMode::Cpu { job, .. }
            if !w.first_frame.ready()
                && !matches!(job, GpuJob::Failed | GpuJob::SoftwareDeferred) =>
        {
            Surface::Busy
        }
        // Wayland destroys the surface on hide. Its replacement has no
        // worker to finish a previously requested promotion.
        SurfaceMode::Cpu {
            job:
                GpuJob::Waiting {
                    tries: 0,
                    retry_at: None,
                },
            ..
        } => Surface::FreshCpu,
        SurfaceMode::Cpu { .. } => Surface::Cpu,
        #[cfg(windows)]
        SurfaceMode::HandingOver { .. } | SurfaceMode::Rebinding { .. } => Surface::Busy,
        #[cfg(target_os = "linux")]
        SurfaceMode::Handing { .. } if w.surface.is_some() => Surface::Busy,
        _ if !w.surface_ok || w.surface.is_none() || host.gpu.is_none() => Surface::Lost,
        #[cfg(windows)]
        SurfaceMode::Gpu
            if !host.has_trace_frames()
                && !rune_host::window::Presented::has_shown(&w.presented) =>
        {
            Surface::Busy
        }
        _ if host.app.rt().render_tier() == Some(RenderTier::HardwareGpu) => Surface::Hardware,
        _ => Surface::SoftwareGpu,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Wait,
    Promote,
    Replace,
    Restore,
    UseCpu,
    UseGpu,
}

fn allowed(choice: Renderer, cpu: CpuFirst, gpu: CpuFirst) -> bool {
    match choice {
        Renderer::Software => cpu == CpuFirst::Only,
        Renderer::Gpu => gpu != CpuFirst::Only,
    }
}

pub(super) fn promote(host: &mut Host) {
    host.cpu_first = CpuFirst::Auto;
    if let Some(w) = &mut host.win
        && let SurfaceMode::Cpu { job, .. } = &mut w.native.mode
    {
        *job = GpuJob::Waiting {
            tries: 0,
            retry_at: None,
        };
        w.request_redraw();
    }
    host.cpu_idle();
    host.native_handle.send(WakeEvent::App);
}

pub(super) fn settle_cpu(host: &mut Host) {
    host.cpu_first = CpuFirst::Only;
    if let Some(w) = &mut host.win
        && let SurfaceMode::Cpu { job, .. } = &mut w.native.mode
    {
        if matches!(
            job,
            GpuJob::Waiting {
                retry_at: Some(_),
                ..
            }
        ) {
            *job = GpuJob::Waiting {
                tries: 0,
                retry_at: None,
            };
        }
        if host
            .app
            .rt_mut()
            .set_render_tier(Some(RenderTier::SoftwareCpu))
        {
            w.request_redraw();
        }
    }
}

fn clear_material(host: &mut Host) {
    host.clear_backdrop_runtime_state();
    host.app.rt_mut().set_transparent(false);
    host.options.transparent = false;
    host.backdrop_wants_transparent = false;
    host.window_backdrop = WindowBackdrop::None;
}

#[cfg(windows)]
fn failed_replacement(
    life: rune_host::window::Life,
    backdrop: WindowBackdrop,
    creation_error: bool,
) -> bool {
    life.hidden_at().is_some() && backdrop.is_active() && creation_error
}

#[cfg(windows)]
fn should_overlap_material(
    backdrop: WindowBackdrop,
    transparent: bool,
    has_win: bool,
    has_gpu: bool,
    supported: bool,
) -> bool {
    backdrop.is_active() && !transparent && has_win && has_gpu && supported
}

/// Rune normally waits up to a second for a still picture before drawing
/// the same frame on both renderers. For a saved material the opening is
/// still in progress. Skip only that wait, keeping Rune's input handling,
/// choice of adapter and commit of the shared frame.
#[cfg(windows)]
pub(super) fn opening_gpu_ready(windows: &mut Windows) -> bool {
    use featherplay_platform::{Feature, supports};

    if OPENING.get().is_none() {
        return false;
    }
    let Some(host) = primary(windows) else {
        return false;
    };
    let rt = host.app.rt();
    if !host.life.uncovered()
        || host.is_minimized_now()
        || rt.system_contrast().is_some()
        || rt.system_reduced_transparency()
        || !supports(Feature::Backdrop)
    {
        OPENING.set(None);
        return false;
    }
    if !rt.has_pending_input()
        && let Some(w) = &mut host.win
        && w.first_frame.ready()
        && let SurfaceMode::Cpu {
            job: GpuJob::Building { urgent, .. },
            ..
        } = &mut w.native.mode
    {
        *urgent = true;
    }
    true
}

/// Gives the window the material that was asked for, once it has a surface that can take it.
#[cfg(windows)]
pub(super) fn apply_material(
    events: &ActiveEventLoop,
    windows: &mut Windows,
    handle: &AppHandle<State>,
) {
    let opening = OPENING.get();
    let Some(backdrop) = MATERIAL.get().or(opening) else {
        return;
    };
    let Some(host) = primary(windows) else {
        return;
    };
    if opening.is_some() {
        // A failed probe, an unsupported surface or a hidden window falls
        // back to the usual view-driven request on a later live surface.
        match surface(host) {
            Surface::Busy | Surface::FreshCpu => return,
            Surface::Hardware
                if host
                    .win
                    .as_ref()
                    .is_some_and(|w| matches!(w.native.mode, SurfaceMode::Handed { .. }))
                    && host.app.rt().window_backdrop_supported(backdrop) => {}
            _ => {
                OPENING.set(None);
                return;
            }
        }
    }
    let from = std::time::Instant::now();
    let answer = host.in_turn(|host| {
        // One that has a new surface on its way takes it after that.
        if !host.options.transparent && surface(host) == Surface::Busy {
            return None;
        }
        let way = if !should_overlap_material(
            backdrop,
            host.options.transparent,
            host.win.is_some(),
            host.gpu.is_some(),
            host.app.rt().window_backdrop_supported(backdrop),
        ) {
            host.set_window_backdrop(events, backdrop);
            "at once"
        } else if see_through(host, backdrop) {
            "with a new surface"
        } else {
            recreate_for_material_overlap(events, host, backdrop);
            "with a new window"
        };
        Some((way, host.app.rt().window_backdrop() == backdrop))
    });
    let Some((way, done)) = answer else { return };
    cancel_material();
    let held = from.elapsed().as_millis();
    handle.update(move |s, tx| {
        crate::appearance::material_answered(s, opening, done);
        #[cfg(feature = "perf-harness")]
        let updated = from.elapsed().as_millis();
        tx.after_presented(move |_: &mut State, outcome, _| {
            // The window can hide or lose its surface first.
            let shown = if outcome.is_presented() {
                UNTIL.set(None);
                format!("on screen after {} ms", from.elapsed().as_millis())
            } else {
                "not shown".to_owned()
            };
            let end = if done { "" } else { ", refused" };
            featherplay_controller::log!("background {backdrop:?} {way}: {held} ms, {shown}{end}");
            #[cfg(feature = "perf-harness")]
            if backdrop.is_active() && rune::marks::spans_on() {
                let start = Instant::now() - featherplay_controller::diagnostics::uptime();
                for (name, at) in rune::marks::marks() {
                    if name.starts_with("gpu.window.") || name.starts_with("frame.first.") {
                        let ms = at.saturating_duration_since(start).as_millis();
                        featherplay_controller::log!("startup {name} at {ms} ms");
                    }
                }
                featherplay_controller::log!("background update after {updated} ms");
            }
        });
    });
}

/// Turns the open window see-through for a material. It keeps its picture until the first one
/// on the new surface is drawn. Only a window that the processor drew first can do that: the
/// card's surface lies over what GDI painted, and that is cleared here. False if this one
/// can't, and then it is as it was.
#[cfg(windows)]
fn see_through(host: &mut Host, backdrop: WindowBackdrop) -> bool {
    let Some(h) = native(&host.native_handle) else {
        return false;
    };
    if host
        .win
        .as_ref()
        .is_none_or(|w| w.native.mode.visual().is_none())
    {
        return false;
    }
    // Nothing of the first two is seen under a surface without alpha, so a step that fails
    // leaves the picture as it was.
    let ready = window::frame_inside(h, true)
        .and_then(|()| window::fill(h, None))
        .and_then(|()| host.rebind_alpha(true));
    if let Err(e) = ready {
        featherplay_controller::log!("background {backdrop:?}: {e}");
        let _ = window::frame_inside(h, false);
        return false;
    }
    host.options.transparent = true;
    host.app.rt_mut().set_transparent(true);
    host.window_backdrop = backdrop;
    host.sync_window_backdrop(false);
    let done = host.app.rt().window_backdrop() == backdrop;
    if !done {
        clear_material(host);
        host.sync_window_backdrop(false);
        let _ = window::frame_inside(h, false);
    }
    if let Some(w) = &host.win {
        w.request_redraw();
    }
    done
}

/// Replaces an opaque GPU window with a transparent Mica window while keeping
/// the old HWND visible until the new one has drawn, uncloaked and flushed.
#[cfg(windows)]
fn recreate_for_material_overlap(
    events: &ActiveEventLoop,
    host: &mut Host,
    backdrop: WindowBackdrop,
) {
    host.record_live_window_state();
    let was_minimized = host.win.as_ref().is_some_and(|w| w.is_minimized_native());
    let had_focus = !was_minimized && host.win.as_ref().is_some_and(|w| w.window.has_focus());
    let was_concealed = host.native_handle.is_concealed();
    let old_gpu_ptr = host
        .gpu
        .as_ref()
        .map(|(gpu, _)| std::sync::Arc::as_ptr(gpu).addr());

    if let Some(w) = host.win.as_mut() {
        w.wait_present_worker();
        w.first_frame.hide();
        w.window.set_ime_allowed(false);
        w.apply_pointer_lock_core(host.app.rt_mut(), false);
        w.reset_cursor_core(host.app.rt());
    }
    host.notify_window_released();
    host.on_resize_sync_event(rune_host::window::win32::resize_sync::Event::Destroy);
    if let Some(w) = host.win.as_mut() {
        let native = &mut w.native;
        native
            .native_views
            .clear_under_visuals(native.mode.handover());
        native.under_alpha.reset();
    }
    host.menus.detach_window();
    host.app.rt_mut().set_has_native_menubar(false);

    let old_win = host.win.take();
    host.teardown_native_window_keeping_gpu(true);

    host.window_backdrop = backdrop;
    host.options.transparent = true;
    host.backdrop_wants_transparent = false;
    host.recreating_for_transparency = true;
    let result = host.try_create(events, None, had_focus);
    host.recreating_for_transparency = false;
    host.finish_create(result);

    if let Some(old) = old_win {
        if was_minimized || was_concealed {
            leave(old, Some(host));
        } else {
            // Its last picture stays until the new window has one.
            REPLACED.set(Some(old));
            UNTIL.set(Some(Instant::now() + OVERLAP));
        }
    }

    let new_gpu_ptr = host
        .gpu
        .as_ref()
        .map(|(gpu, _)| std::sync::Arc::as_ptr(gpu).addr());
    if old_gpu_ptr.is_some() && new_gpu_ptr != old_gpu_ptr {
        let rt = host.app.rt_mut();
        rt.invalidate_text_atlas();
        rt.images.invalidate();
    }

    if let Some(w) = &host.win {
        if was_minimized {
            w.window.set_minimized(true);
        }
        if was_concealed && !host.native_handle.set_concealed(true) {
            log::warn!("could not restore concealed state after material swap");
        }
    } else {
        host.clear_backdrop_runtime_state();
    }
    host.publish();
}

/// A replaced window stays only while the new one is on its way to the screen. One that is
/// minimised, hidden or closed isn't, and one whose picture doesn't come has `OVERLAP`.
/// After each turn.
#[cfg(windows)]
pub(super) fn end_overlap(events: &ActiveEventLoop, windows: &mut Windows) {
    let Some(old) = REPLACED.take() else { return };
    let host = primary(windows);
    let comes = host.as_ref().is_some_and(|h| surface(h) != Surface::Hidden);
    match UNTIL.get() {
        Some(until) if comes && Instant::now() < until => {
            wake_by(events, until);
            REPLACED.set(Some(old));
        }
        _ => leave(old, host.as_deref()),
    }
}

/// The window that a request to close `id` is for: a replaced one is no longer Rune's.
#[cfg(windows)]
pub(super) fn closing(windows: &mut Windows, id: WindowId) -> WindowId {
    let old = REPLACED.take();
    let replaced = old.as_ref().is_some_and(|old| old.window.id() == id);
    REPLACED.set(old);
    let new = primary(windows).and_then(|host| Some(host.win.as_ref()?.window.id()));
    new.filter(|_| replaced).unwrap_or(id)
}

/// Takes a replaced window off the screen without the desktop's own movement. What still
/// waits for it goes with it, but not a close.
#[cfg(windows)]
fn leave(old: rune_host::window::surface::Win, host: Option<&Host>) {
    let raw = old.window.window_handle().ok();
    let closes = raw
        .and_then(|raw| window::Handle::from_raw(raw.as_raw()))
        .is_some_and(window::close_waits);
    old.native
        .cloak
        .hold_without_transitions(&old.window, Instant::now(), false);
    old.hide();
    if closes && let Some(h) = host.and_then(|host| native(&host.native_handle)) {
        window::close(h);
    }
}

/// Rune releases the opaque HWND before trying a transparent one. A failed
/// replacement leaves the logical window alive with a creation error. Keep
/// Appearance.requested latched until the user changes their preference.
#[cfg(windows)]
pub(super) fn recover_material(events: &ActiveEventLoop, windows: &mut Windows) {
    let Some(host) = primary(windows) else { return };
    if host.win.is_some()
        || !host.options.transparent
        || host.gpu_loss_failed()
        || !failed_replacement(
            host.life,
            host.window_backdrop,
            host.shared.window_error().is_some() && host.native_handle.failure().is_some(),
        )
    {
        return;
    }
    host.in_turn(|host| {
        // Clear the request before retrying so a failed fallback cannot
        // repeatedly create windows. Never reopen on an ordinary tray hide.
        clear_material(host);
        host.recreating_for_transparency = true;
        // Rune resets runtime focus when the HWND goes away. The pacing
        // state retains the last native focus until a new window opens.
        let focused = host.pacing_config.focused;
        let retry_gpu = host.gpu.is_some();
        if !retry_gpu {
            rune_host::window::cpu_takes_atlases_back(host.app.rt_mut());
        }
        let mut result = host.try_create(events, None, focused);
        if result.is_err() && retry_gpu && !host.gpu_loss_failed() {
            host.release_live_gpu();
            rune_host::window::cpu_takes_atlases_back(host.app.rt_mut());
            host.cpu_first = CpuFirst::Only;
            result = host.try_create(events, None, focused);
        }
        host.recreating_for_transparency = false;
        host.finish_create(result);
        host.publish();
        if let Some(w) = &host.win {
            w.request_redraw();
            host.native_handle.send(WakeEvent::App);
        }
    });
}

#[cfg(windows)]
fn native(w: &rune::WindowHandle) -> Option<window::Handle> {
    w.with_raw_handle(|raw| window::Handle::from_raw(raw.as_raw()))
        .ok()?
}

/// For each native window, before it shows.
#[cfg(windows)]
pub(crate) fn opened(w: &rune::WindowHandle) {
    let Some(h) = native(w) else { return };
    if let Err(e) = window::animate_opening(h) {
        featherplay_controller::log!("opening: {e}");
    }
    if let Some(above) = ABOVE.get() {
        let _ = window::show_under(h, above);
    }
}

/// A GPU-owned Wayland surface can never accept a CPU buffer on explicit-sync
/// compositors. A transparent Win32 window also lacks a GDI backing store.
/// Reuse Rune's transparency-replacement lifecycle, preserving the runtime,
/// logical WindowHandle, keyboard focus, scroll and restored bounds.
pub(super) fn reopen_on_cpu(events: &ActiveEventLoop, host: &mut Host) -> Result<(), &'static str> {
    let Some(w) = host.shown_win() else {
        return Err(WINDOW_CLOSED);
    };
    let minimized = w.is_minimized_native();
    let focused = !minimized && w.window.has_focus();
    let concealed = host.native_handle.is_concealed();
    #[cfg(windows)]
    ABOVE.set(native(&host.native_handle).and_then(window::above));
    host.record_live_window_state();
    // What still waits for the old window goes with it, but not a close.
    #[cfg(windows)]
    let closes = native(&host.native_handle).is_some_and(window::close_waits);
    host.teardown_native_window_keeping_gpu(true);
    host.reset_minimized_gpu();
    let done = open_on_cpu(events, host, focused);
    #[cfg(windows)]
    {
        ABOVE.set(None);
        if closes && let Some(h) = native(&host.native_handle) {
            window::close(h);
        }
    }
    if let Some(w) = &host.win {
        if minimized {
            w.window.set_minimized(true);
        }
        if concealed {
            host.native_handle.set_concealed(true);
        }
    }
    done
}

/// Open the window, which is closed, without a graphics device.
pub(super) fn open_on_cpu(
    events: &ActiveEventLoop,
    host: &mut Host,
    focused: bool,
) -> Result<(), &'static str> {
    #[cfg(windows)]
    cancel_material();
    let previous = (
        host.options.transparent,
        host.window_backdrop,
        host.cpu_first,
    );
    host.release_live_gpu();
    rune_host::window::cpu_takes_atlases_back(host.app.rt_mut());
    clear_material(host);
    host.cpu_first = CpuFirst::Only;
    host.recreating_for_transparency = true;
    // Once more if that fails: without a card, the way below ends on the
    // system's software adapter, which can crash.
    let mut created = (host.try_create(events, None, focused))
        .or_else(|_| host.try_create(events, None, focused));
    if let Err(error) = &created {
        log::warn!("Processor window unavailable: {error}");
        // finish_create on an error would run on_close. Reopen directly
        // on the GPU so Auto doesn't repeat a failed CPU allocation.
        host.options.transparent = previous.0;
        host.window_backdrop = previous.1;
        host.cpu_first = CpuFirst::Off;
        created = host.try_create(events, None, focused);
        host.cpu_first = previous.2;
    }
    host.recreating_for_transparency = false;
    host.finish_create(created);
    host.publish();
    let Some(w) = host.win.as_ref() else {
        return Err(CPU_FAILED);
    };
    w.request_redraw();
    host.native_handle.send(WakeEvent::App);
    if !matches!(w.native.mode, SurfaceMode::Cpu { .. }) || host.cpu_first != CpuFirst::Only {
        host.cpu_first = previous.2;
        return Err(CPU_FAILED);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_reveal_waits_for_the_previous_slots_worker_to_wake() {
        let mut policy = CpuFirst::Auto;
        let mut warm = WaylandWarm::default();
        warm.hold(&mut policy);
        warm.hold(&mut policy);
        assert!(warm.pending());
        assert!(!policy.gpu_owed(true));
        warm.release(&mut policy);
        assert!(!warm.pending());
        assert_eq!(policy, CpuFirst::Auto);
        assert!(policy.gpu_owed(true));
    }

    #[cfg(windows)]
    #[test]
    fn only_a_visible_cpu_handover_keeps_the_saved_material() {
        use WindowBackdrop::{Mica, MicaAlt};

        for backdrop in [Mica, MicaAlt] {
            for (visible, mode) in [
                (false, CpuFirst::Auto),
                (true, CpuFirst::Only),
                (true, CpuFirst::Off),
            ] {
                prepare_material(backdrop, visible, mode);
                assert_eq!(OPENING.get(), None);
            }
            prepare_material(backdrop, true, CpuFirst::Auto);
            keep_opening_material(backdrop);
            assert_eq!(OPENING.get(), Some(backdrop));
            assert_eq!(MATERIAL.get(), None, "the CPU picture stays opaque");
            keep_opening_material(WindowBackdrop::None);
            assert_eq!(OPENING.get(), None);
        }
        prepare_material(WindowBackdrop::None, true, CpuFirst::Auto);
        assert_eq!(OPENING.get(), None);
        prepare_material(Mica, true, CpuFirst::Auto);
        request_material(MicaAlt);
        assert_eq!(OPENING.get(), None);
        assert_eq!(cancel_material(), Some(MicaAlt));
    }

    #[cfg(windows)]
    #[test]
    fn overlap_material_only_replaces_live_supported_opaque_gpu_windows() {
        assert!(should_overlap_material(
            WindowBackdrop::Mica,
            false,
            true,
            true,
            true
        ));
        assert!(should_overlap_material(
            WindowBackdrop::MicaAlt,
            false,
            true,
            true,
            true
        ));
        for (backdrop, transparent, has_win, has_gpu, supported) in [
            (WindowBackdrop::None, false, true, true, true),
            (WindowBackdrop::Mica, true, true, true, true),
            (WindowBackdrop::Mica, false, false, true, true),
            (WindowBackdrop::Mica, false, true, false, true),
            (WindowBackdrop::Mica, false, true, true, false),
        ] {
            assert!(!should_overlap_material(
                backdrop,
                transparent,
                has_win,
                has_gpu,
                supported
            ));
        }

        request_material(WindowBackdrop::Mica);
        assert_eq!(MATERIAL.get(), Some(WindowBackdrop::Mica));
        assert_eq!(cancel_material(), Some(WindowBackdrop::Mica));
        assert_eq!(MATERIAL.get(), None);
    }

    #[cfg(windows)]
    #[test]
    fn material_failure_recovers_once_but_hiding_to_tray_stays_hidden() {
        let mut life = rune_host::window::Life::default();
        let mica = WindowBackdrop::Mica;
        assert!(!failed_replacement(life, mica, true));
        life.show();
        life.hide(|| 1);
        assert!(!failed_replacement(life, mica, false));
        assert!(!life.fail_create(false, true));
        assert!(failed_replacement(life, mica, true));
        assert!(!failed_replacement(life, WindowBackdrop::None, true));
        life.finish();
        assert!(!failed_replacement(life, mica, true));
    }

    #[cfg(windows)]
    #[test]
    fn hidden_processor_launch_waits_for_reveal_before_creating_a_surface() {
        assert!(defer_window(false, CpuFirst::Only));
        assert!(!defer_window(true, CpuFirst::Only));
        assert!(!defer_window(false, CpuFirst::Auto));
        assert!(!defer_window(false, CpuFirst::Off));
    }

    #[cfg(windows)]
    #[test]
    fn superseded_surface_reset_reapplies_material_even_when_the_saved_choice_stays() {
        for result in [Ok(()), Err(GPU_FAILED)] {
            let mut request = super::super::RendererSwitch {
                surface_reset: true,
                pending: Some(Renderer::Gpu),
                ..Default::default()
            };
            assert!(!request.finish(Renderer::Software, Ok(())));
            assert!(request.finish(Renderer::Gpu, result));
            assert_eq!(request.failure(), result.err());
            assert!(request.refresh_overlays(false));
            assert!(!request.refresh_overlays(false));
        }
    }

    #[test]
    #[ignore = "requires a working DX12 or Vulkan device, offscreen only"]
    fn text_and_art_survive_repeated_gpu_and_cpu_frames() {
        use rune::{Color, Cx, El, Env, Pixels, RendererKind, Runtime, col, el, text};
        use rune_host::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer, cpu_boot};
        use rune_host::window::{cpu_takes_atlases_back, rebuild_renderer_core};

        fn view(art: &Pixels, _: &mut Cx<Pixels>) -> El {
            col()
                .size(160., 80.)
                .fill(Color::BLACK)
                .child(el().size(24., 24.).pixels(art))
                .child(text("featherplay").color(Color::WHITE))
        }

        let art = Pixels::new();
        art.set(24, 24, [220, 30, 20, 255].repeat(24 * 24));
        let mut rt = Runtime::new(art, view, (160., 80.), Env::new(true, 1.));
        let size = (160, 80);
        for _ in 0..2 {
            {
                let gpu = Gpu::headless();
                let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
                let target = Offscreen::new(&gpu.device, size.0, size.1);
                rebuild_renderer_core(&gpu.device, &mut renderer, OFFSCREEN_FORMAT, rt.core_mut());
                rt.set_renderer_kind(RendererKind::Gpu);
                rt.frame(0.);
                renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
                let rgba = target.read(&gpu.device);
                assert!(
                    rgba.as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[0] > 170 && p[2] < 80),
                    "GPU cover"
                );
                assert!(
                    rgba.as_chunks::<4>().0.iter().any(|p| p[1] > 100),
                    "GPU text"
                );
                assert_eq!(rt.images.cpu_bytes(), 0);
            }
            rt.core_mut().invalidate_text_atlas();
            rt.images.set_gpu_device_key(None);
            cpu_takes_atlases_back(rt.core_mut());
            rt.set_renderer_kind(RendererKind::Cpu);
            rt.frame(0.);
            cpu_boot::fill_masks(&mut rt.text.atlas, 1);
            let core = rt.core();
            let scene = cpu_boot::Scene::new(
                &core.instances,
                &core.text.atlas,
                &core.images,
                size,
                core.clear_color(),
            )
            .srgb_blend(core.srgb_blend())
            .spatial_nodes(core.spatial_nodes());
            let mut bgra = vec![0; 160 * 80 * 4];
            cpu_boot::paint(&scene, &mut cpu_boot::Target::new(&mut bgra, 160, 80), 1)
                .expect("paint CPU frame");
            assert!(
                bgra.as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[2] > 170 && p[0] < 80),
                "CPU cover"
            );
            assert!(
                bgra.as_chunks::<4>().0.iter().any(|p| p[1] > 100),
                "CPU text"
            );
        }
    }

    #[test]
    fn each_switch_waits_for_a_live_presenter_and_fails_back_once() {
        use Surface::*;
        let to_cpu = Switch::Requested(Renderer::Software);
        let to_gpu = Switch::Requested(Renderer::Gpu);
        assert_eq!(to_gpu.action(Cpu), Action::Promote);
        assert_eq!(Switch::Promoting.action(Hidden), Action::Wait);
        assert_eq!(Switch::Promoting.action(FreshCpu), Action::Promote);
        assert_eq!(Switch::OpeningCpu.action(Hidden), Action::Wait);
        assert_eq!(Switch::OpeningCpu.action(FreshCpu), Action::UseCpu);
        assert_eq!(Switch::Promoting.action(Busy), Action::Wait);
        assert_eq!(Switch::Promoting.action(Hardware), Action::UseGpu);
        assert_eq!(to_cpu.action(Busy), Action::Wait);
        assert_eq!(to_cpu.action(Hardware), Action::Replace);
        assert_eq!(Switch::OpeningCpu.action(Busy), Action::Wait);
        assert_eq!(Switch::OpeningCpu.action(Cpu), Action::UseCpu);
        // A failed first frame (or GPU-only content) must not repeatedly reopen.
        assert_eq!(Switch::OpeningCpu.action(Hardware), Action::UseGpu);
        assert_eq!(Switch::Promoting.action(Lost), Action::Restore);
        assert_eq!(Switch::Promoting.action(SoftwareGpu), Action::Restore);
        assert_eq!(Switch::Promoting.action(Cpu), Action::UseCpu);
        assert_eq!(Switch::Idle.action(Cpu), Action::Wait);
    }

    #[test]
    fn environment_override_wins_before_detaching_the_window() {
        for (setting, gpu, cpu) in [
            (None, true, true),
            (Some("only"), false, true),
            (Some("gpu"), true, false),
            (Some("off"), true, false),
        ] {
            let supported = |choice| {
                allowed(
                    choice,
                    CpuFirst::Only.resolve(setting),
                    CpuFirst::Auto.resolve(setting),
                )
            };
            assert_eq!(supported(Renderer::Gpu), gpu);
            assert_eq!(supported(Renderer::Software), cpu);
        }
    }
}
