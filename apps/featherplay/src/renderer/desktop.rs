//! Rune's desktop startup (rune-host/src/window/event_loop.rs at the Cargo pin).
//! The stock launcher owns Windows until exit. Keep the same handler here so
//! we can change a surface between turns, outside input, paint and presentation.
//! Recheck launch order and display teardown on each Rune update.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::{App, AppHandle, WindowSpec};
use rune_host::{
    app,
    overlay::runtime_hooks::shell_presenters,
    platform, quit, render,
    window::{self, WakeEvent, Windows, event_loop, shell_hooks},
};
use rune_window::{
    application::ApplicationHandler,
    event::{DeviceEvent, DeviceId, ElementState, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, KeyCode, KeyEvent, KeyLocation, NamedKey, PhysicalKey},
    window::WindowId,
};

use super::{
    State,
    loss::Loss,
    switch::{self, Switch},
    tray::{self, Tray},
};
#[cfg(windows)]
use super::{covered, early};

struct Desktop {
    windows: Windows,
    handle: AppHandle<State>,
    switch: Switch,
    loss: Loss,
    tray: Tray,
    #[cfg(windows)]
    start_tray: bool,
    #[cfg(windows)]
    pending: Option<early::Pending>,
    #[cfg(target_os = "linux")]
    warm: switch::WaylandWarm,
    menu_turn: Arc<AtomicBool>,
}

impl Desktop {
    /// `asked` when this event is to show the main window.
    fn check_graphics(&mut self, events: &ActiveEventLoop, asked: bool) {
        #[cfg(windows)]
        if !events.exiting() {
            self.tray.restore_cpu(events, &mut self.windows);
        }
        let switching = self.switch != Switch::Idle;
        self.loss
            .check(events, &mut self.windows, &self.handle, switching);
        if !events.exiting() && self.tray.restored(&mut self.windows) {
            // A shown window can wait until its first frame to poll. Ask for
            // covers here, once restored, while the device is being made.
            self.handle.update(|s, _| crate::art::wake(s));
            self.windows.user_event(events, WakeEvent::App(0));
        }
        if !events.exiting() && !tray::before(&mut self.windows, asked) {
            self.loss
                .renew(events, &mut self.windows, &self.handle, true);
        }
    }
}

impl ApplicationHandler<WakeEvent> for Desktop {
    fn new_events(&mut self, events: &ActiveEventLoop, cause: StartCause) {
        self.check_graphics(events, false);
        self.windows.new_events(events, cause);
    }

    fn resumed(&mut self, events: &ActiveEventLoop) {
        #[cfg(target_os = "linux")]
        switch::know_desktop(events);
        self.windows.resumed(events);
        #[cfg(windows)]
        if std::mem::take(&mut self.start_tray)
            && let Some(host) = switch::primary(&mut self.windows)
            && host.win.is_none()
        {
            // Start the tray with the logical handle. The next on_ready
            // rebinds media controls and attaches the taskbar buttons.
            host.hooks.run_ready(&host.native_handle);
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, event: WakeEvent) {
        #[cfg(target_os = "linux")]
        if matches!(event, WakeEvent::GpuReady(0)) {
            self.warm.ready(&mut self.windows);
        }
        if matches!(event, WakeEvent::Turn) {
            self.menu_turn.store(false, Ordering::Release);
        }
        let asked = self.tray.opening(&event);
        self.check_graphics(events, asked);
        #[cfg(windows)]
        let opening = matches!(event, WakeEvent::GpuReady(0))
            && self.switch == Switch::Idle
            && !events.exiting()
            && switch::opening_gpu_ready(&mut self.windows);
        self.windows.user_event(events, event);
        #[cfg(windows)]
        if opening && !events.exiting() {
            // Rune may just have committed the shared picture. Change
            // surfaces before the first redraw that only the GPU paints.
            switch::apply_material(events, &mut self.windows, &self.handle);
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        #[cfg(windows)]
        if matches!(event, WindowEvent::RedrawRequested)
            && early::prepare(&mut self.pending, &mut self.windows, id)
        {
            return;
        }
        #[cfg(target_os = "linux")]
        let mut event = event;
        #[cfg(target_os = "linux")]
        if let WindowEvent::MouseWheel { delta, source, .. } = &mut event {
            use rune_window::platform::wayland::ActiveEventLoopExtWayland;
            if events.is_wayland() {
                wayland_scroll(delta, *source);
            }
        }
        #[cfg(windows)]
        let id = if closes(&event) {
            switch::closing(&mut self.windows, id)
        } else {
            id
        };
        if !closes(&event) {
            self.check_graphics(events, false);
        }
        if closes(&event) && self.small(id) {
            // Rune drops it for these. They leave as they do for Escape.
            for state in [ElementState::Pressed, ElementState::Released] {
                self.windows.window_event(events, id, escape(state));
            }
            return;
        }
        #[cfg(windows)]
        let had = matches!(event, WindowEvent::RedrawRequested)
            .then(|| covered::before(&mut self.windows, id))
            .flatten();
        #[cfg(windows)]
        let jump = matches!(event, WindowEvent::Resized(size)
            if early::finish(&mut self.pending, &mut self.windows, id, size)
                || covered::jumps(&mut self.windows, id, size));
        self.windows.window_event(events, id, event);
        #[cfg(windows)]
        if let Some(had) = had {
            covered::after(&mut self.windows, &had);
        } else if jump && !events.exiting() {
            covered::resize(&mut self.windows, events);
        }
    }

    fn device_event(&mut self, events: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        self.windows.device_event(events, id, event);
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        self.check_graphics(events, false);
        if !events.exiting() {
            #[cfg(target_os = "linux")]
            switch::apply_title_bar(events, &mut self.windows);
            #[cfg(target_os = "linux")]
            let waiting = self.warm.pending();
            #[cfg(windows)]
            let waiting = false;
            if !waiting {
                self.switch.advance(events, &mut self.windows, &self.handle);
                #[cfg(target_os = "linux")]
                if self.switch == Switch::Promoting {
                    // This turn can already have a hide queued for Rune.
                    self.warm.observe(&mut self.windows);
                }
            }
        }
        self.windows.about_to_wait(events);
        if !events.exiting() {
            #[cfg(windows)]
            if self.switch == Switch::Idle {
                switch::apply_material(events, &mut self.windows, &self.handle);
            }
            #[cfg(windows)]
            switch::recover_material(events, &mut self.windows);
            #[cfg(target_os = "linux")]
            self.warm.observe(&mut self.windows);
            self.loss.wait(events);
            self.tray.wait(events, &mut self.windows, &self.handle);
        }
        #[cfg(windows)]
        switch::end_overlap(events, &mut self.windows);
    }

    fn exiting(&mut self, events: &ActiveEventLoop) {
        self.windows.exiting(events);
    }
}

impl Desktop {
    /// Whether this is Mini, Quick search or the desktop lyrics.
    fn small(&self, id: WindowId) -> bool {
        let mut hosts = self.windows.hosts.iter().flatten();
        hosts.any(|host| host.owns(id) && host.key().is_none())
    }
}

fn escape(state: ElementState) -> WindowEvent {
    let key = Key::Named(NamedKey::Escape);
    WindowEvent::KeyboardInput {
        device_id: DeviceId::dummy(),
        event: KeyEvent {
            physical_key: PhysicalKey::Code(KeyCode::Escape),
            logical_key: key.clone(),
            text: None,
            location: KeyLocation::Standard,
            state,
            repeat: false,
            text_with_all_modifiers: None,
            key_without_modifiers: key,
        },
        is_synthetic: false,
    }
}

/// A check can put a new window in the place of the one that is to close, and
/// Rune knows windows by their number. So this goes first.
fn closes(event: &WindowEvent) -> bool {
    matches!(event, WindowEvent::CloseRequested)
}

// rune-window's Wayland translate_axis_frame applies a 120/10 gain only
// to finger and continuous axes. That suits a wheel, but is far too fast for
// a touchpad. Scroll 2.5 points for each unit the compositor sends instead,
// as GTK 4 does (MAGIC_SCROLL_FACTOR in gtkscrolledwindow.c). The host still
// handles DPI, zoom and Shift.
#[cfg(any(target_os = "linux", test))]
fn wayland_scroll(
    delta: &mut rune_window::event::MouseScrollDelta,
    source: rune_window::event::MouseScrollSource,
) {
    use rune_window::event::{MouseScrollDelta, MouseScrollSource};
    if let (MouseScrollDelta::PixelDelta(point), MouseScrollSource::Touchpad) = (delta, source) {
        point.x *= 2.5 / 12.;
        point.y *= 2.5 / 12.;
    }
}

fn open(app: App<State>, events: &EventLoop<WakeEvent>) -> Desktop {
    #[cfg(windows)]
    let (app, start_tray) = {
        let mut app = crate::chrome::preserve_outer_height(app);
        // Rune always makes a GPU for a hidden Win32 window. Defer its
        // creation entirely until reveal, retaining normal close behavior.
        let defer = switch::defer_window(app.window_options.visible, app.cpu_first.effective());
        if defer {
            app.open = false;
            // The first open is now a user request. A tray fallback still
            // calls show(), which never takes focus.
            app.open_inactive = false;
        }
        (app, defer)
    };
    let key = app.primary_window_key().to_owned();
    let handle = app.handle();
    let proxy = events.create_proxy();
    let menu_turn = Arc::new(AtomicBool::new(false));
    let pending = menu_turn.clone();
    let turns = proxy.clone();
    shell_presenters::popup_menu_start(Arc::new(move || {
        if !pending.swap(true, Ordering::AcqRel) && turns.send_event(WakeEvent::Turn).is_err() {
            pending.store(false, Ordering::Release);
        }
    }));
    let windows = Windows {
        factory: Some(Box::new(move |_| {
            vec![WindowSpec::from_app(key, app).into()]
        })),
        args: app::Args::defaults(),
        proxy,
        hosts: Vec::new(),
        gpu: Default::default(),
        retired_gpus: Default::default(),
        any_shown: false,
        startup_error: None,
        wayland_wake: Default::default(),
        on_display_close: Vec::new(),
        display_watch: Default::default(),
        active_space_watch: Default::default(),
        power_watch: Default::default(),
        clipboard_watch: Default::default(),
        memory_pressure: Default::default(),
        network_watch: Default::default(),
        clock_watch: Default::default(),
        session_lock: Default::default(),
        focus_order: Default::default(),
        free_overlay_slots: Vec::new(),
        quit_cleanup: quit::cleanup::CleanupDriver::for_process(),
        #[cfg(target_os = "linux")]
        display_error: None,
        #[cfg(target_os = "linux")]
        deferred_flash_quit: Default::default(),
        #[cfg(debug_assertions)]
        dev_state: None,
    };
    Desktop {
        windows,
        handle,
        switch: Switch::default(),
        loss: Loss::new(),
        tray: Tray::default(),
        #[cfg(windows)]
        start_tray,
        #[cfg(windows)]
        pending: None,
        #[cfg(target_os = "linux")]
        warm: Default::default(),
        menu_turn,
    }
}

pub(super) fn run(app: App<State>) -> Result<(), String> {
    #[cfg(windows)]
    platform::win32::segmenter::install();
    let config = event_loop::LaunchConfig::for_app(&app);
    rune::handoff::enter_if_not_yet();
    render::reopen_prewarm();
    quit::relaunch::wait_for_previous();
    shell_hooks::handoff_drain_prev_pid_asn();
    window::displays::reset();
    window::display_queue::reset_closed();
    window::tooling_hooks::launch_run_starts();
    platform::ready_signal::run_starts();
    if config.prewarm {
        render::prewarm_gpu_for(config.cpu_first);
    }
    let fonts = config.fonts;
    let _ = std::thread::Builder::new()
        .name("rune-font-prewarm".into())
        .spawn(move || rune_host::text::fonts::face_weights::warm_fonts(fonts));
    #[cfg(target_os = "linux")]
    platform::portal_appearance::begin();
    let events = EventLoop::<WakeEvent>::with_user_event()
        .build()
        .inspect_err(|_| {
            let _ = render::shutdown_prewarm();
        })
        .map_err(event_loop::event_loop_error)?;
    events.set_control_flow(ControlFlow::Wait);
    #[cfg(windows)]
    {
        // SAFETY: this reads the calling thread's ID with no preconditions.
        let id = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        let _ = std::thread::Builder::new()
            .name("rune-keyboard-layout".into())
            .spawn(move || rune_window::platform::windows::warm_keyboard_layout(id));
    }
    #[cfg(target_os = "linux")]
    let display_owner = Display::hold(&events);

    let mut desktop = open(app, &events);
    shell_hooks::incoming_prepare();
    app::service::prepare(&config.service_messages);
    shell_hooks::instance_start_dbus(config.single_instance_dbus);
    #[cfg(target_os = "linux")]
    let display = wayland_display(&events);
    #[cfg(target_os = "linux")]
    let guard = event_loop::DisplayCloseGuard::new(display, |ptr| {
        platform::wayland::teardown::mark_display_dead(ptr);
        if std::thread::panicking() {
            platform::wayland::teardown::shutdown_globals();
        }
    });
    let wake = desktop.windows.proxy.clone();
    let pointer = shell_hooks::desktop_pointer_enter_running(
        {
            #[cfg(target_os = "linux")]
            {
                display.is_some()
            }
            #[cfg(windows)]
            {
                false
            }
        },
        Arc::new(move || wake.send_event(WakeEvent::DesktopPointer).is_ok()),
    );
    let watchdog = config
        .stall_watchdog
        .and_then(rune_host::watchdog::StallWatchdog::start);
    let result = events.run_app(&mut desktop);
    drop(watchdog);
    drop(pointer);
    #[cfg(target_os = "linux")]
    let display_error = {
        drop(guard);
        desktop.windows.session_lock.forget_wayland();
        platform::wayland::teardown::shutdown_globals();
        shell_presenters::drag_out_shutdown_x11();
        desktop.windows.display_error.take()
    };
    #[cfg(windows)]
    let display_error: Option<String> = None;
    window::tooling_hooks::flush_interaction();
    let warm = render::shutdown_prewarm();
    app::service::shutdown();
    shell_presenters::clipboard_shutdown();
    platform::ready_signal::clear();
    let startup_error = desktop.windows.startup_error.take();
    #[cfg(target_os = "linux")]
    let disconnected = display.is_some()
        && (display_error.is_some() || result.is_err())
        && !desktop.windows.hosts.is_empty();
    let result = event_loop::finish_run(result, display_error.as_deref(), startup_error, None);
    let pixel_mismatch = render::loop_pixel_check_failed();
    if let event_loop::ExitAction::EndProcess { code, message } = event_loop::exit_action(
        warm,
        false,
        result.as_ref().err().map(String::as_str),
        pixel_mismatch,
    ) {
        log::error!("{message}");
        std::mem::forget(desktop);
        quit::end_process_with_code(code);
    }
    #[cfg(target_os = "linux")]
    {
        if disconnected {
            // Wayland is gone. Its remaining objects cannot be destroyed.
            std::mem::forget(desktop);
        } else {
            drop(desktop);
        }
        drop(display_owner);
    }
    #[cfg(windows)]
    drop(desktop);
    if pixel_mismatch {
        std::process::exit(3);
    }
    result
}

#[cfg(target_os = "linux")]
struct Display;

#[cfg(target_os = "linux")]
impl Display {
    // All Wayland surfaces and the host must drop before the owned display.
    fn hold(events: &EventLoop<WakeEvent>) -> Self {
        use rune_window::platform::wayland::EventLoopExtWayland;
        platform::text_scale::set_linux_display(events.is_wayland());
        render::set_linux_display_handle(Some(events.owned_display_handle()));
        Self
    }
}

#[cfg(target_os = "linux")]
impl Drop for Display {
    fn drop(&mut self) {
        render::set_linux_display_handle(None);
    }
}

#[cfg(target_os = "linux")]
fn wayland_display(events: &EventLoop<WakeEvent>) -> Option<usize> {
    use rune_window::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    let RawDisplayHandle::Wayland(handle) = events.display_handle().ok()?.as_raw() else {
        return None;
    };
    let ptr = handle.display.as_ptr().addr();
    let _ = platform::wayland::teardown::mark_display_live(ptr);
    platform::wayland::popup::wire::register_display_thread(ptr);
    Some(ptr)
}

#[test]
fn wayland_scrolls_a_touchpad_as_gtk_does_and_leaves_other_devices() {
    use rune_window::dpi::PhysicalPosition;
    use rune_window::event::{MouseScrollDelta::*, MouseScrollSource::*};

    // The compositor sent (2.5, -4) at 150% scaling.
    let pixels = PixelDelta(PhysicalPosition::new(45., -72.));
    let lines = LineDelta(0.25, -1.);
    for (mut delta, source, expected) in [
        (
            pixels,
            Touchpad,
            PixelDelta(PhysicalPosition::new(9.375, -15.)),
        ),
        (pixels, Wheel, pixels),
        (pixels, Unknown, pixels),
        (lines, Wheel, lines),
        (lines, Touchpad, lines),
    ] {
        wayland_scroll(&mut delta, source);
        assert_eq!(delta, expected, "{source:?}");
    }
}
