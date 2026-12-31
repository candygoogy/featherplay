//! Native callbacks only enqueue work. The UI thread runs the window's
//! actions, and the controller processes media keys on its own channel.
use std::sync::{Weak, atomic::Ordering};
use std::time::Duration;

use featherplay_integrations::{NowPlaying, UiCommand, tray_tooltip};
#[cfg(not(target_os = "linux"))]
use featherplay_platform::tray::MenuState;
#[cfg(not(target_os = "linux"))]
use featherplay_platform::{Feature, media_controls::MediaControls, supports};
use featherplay_platform::{
    media_controls::{MediaEvent, MediaState},
    tray::Tray,
};

use super::{Dispatch, Request, available};

fn tray(ui: Weak<Dispatch>) -> Option<Tray> {
    let tip = tray_tooltip(None, Duration::ZERO);
    let tray = available(Tray::new(&tip, move |event| {
        if let Some(ui) = ui.upgrade() {
            // Capture the target before the queued callback can be overtaken
            // by a new track or an account switch.
            ui.send(Request::Tray(event, ui.target.load(Ordering::Relaxed)));
        }
    }))?;
    #[cfg(any(windows, target_os = "macos"))]
    {
        use tray_icon::menu::MenuEvent;
        let chosen = tray.menu_events();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            chosen(event.id().as_ref());
        }));
    }
    Some(tray)
}

fn media_handler(ui: Weak<Dispatch>) -> impl Fn(MediaEvent) + Send + 'static {
    move |event| {
        let Some(ui) = ui.upgrade() else { return };
        match UiCommand::from(event) {
            UiCommand::Quit => {
                ui.send(Request::Quit);
            }
            command => {
                let _ = ui.commands.send(command);
            }
        }
    }
}

fn media_state(now: Option<&NowPlaying>) -> MediaState {
    now.map_or_else(
        || MediaState::from(&NowPlaying::default()),
        MediaState::from,
    )
}

#[cfg(windows)]
pub(super) type Bindings = std::rc::Rc<std::cell::RefCell<WindowControls>>;

#[cfg(not(target_os = "linux"))]
#[cfg_attr(test, derive(Default))]
pub(super) struct Native {
    #[cfg(windows)]
    controls: Bindings,
    #[cfg(not(windows))]
    controls: std::cell::RefCell<WindowControls>,
    // Drop the controls first if the app exits before its first reveal.
    tray: Option<Tray>,
}

#[cfg(not(target_os = "linux"))]
#[derive(Default)]
pub(super) struct WindowControls {
    media: Option<MediaControls>,
    buttons: Option<featherplay_platform::taskbar::TaskbarButtons>,
}

#[cfg(not(target_os = "linux"))]
impl Native {
    pub(super) fn new(
        window: &rune::WindowHandle,
        ui: Weak<Dispatch>,
        #[cfg(windows)] controls: Bindings,
    ) -> Self {
        let native = Self {
            tray: tray(ui.clone()),
            #[cfg(windows)]
            controls,
            #[cfg(not(windows))]
            controls: Default::default(),
        };
        // A hidden Processor launch has no main HWND until first reveal.
        // Keep media keys working on the tray's own window in the meantime.
        #[cfg(windows)]
        if window.native_window().is_none() {
            if let Some(tray) = &native.tray {
                let media = available(tray.attach_media_controls(media_handler(ui)));
                native.controls.borrow_mut().media = media;
            }
            return native;
        }
        native.attach(window, ui);
        native
    }

    pub(super) fn attach(&self, window: &rune::WindowHandle, ui: Weak<Dispatch>) {
        use featherplay_platform::{taskbar::TaskbarButtons, window::Handle};
        // Disable any tray session before enabling the main window's session.
        self.controls.take();
        let mut controls = WindowControls::default();
        available(window.with_raw_handle(|raw| {
            let Some(handle) = Handle::from_raw(raw.as_raw()) else {
                return;
            };
            if supports(Feature::TaskbarButtons) {
                let target = ui.clone();
                controls.buttons = available(TaskbarButtons::attach(handle, move |button| {
                    if let Some(ui) = target.upgrade() {
                        let _ = ui.commands.send(button.into());
                    }
                }));
            }
            controls.media = available(MediaControls::attach(handle, media_handler(ui)));
        }));
        self.controls.replace(controls);
    }

    pub(super) fn has_tray(&self) -> bool {
        self.tray.is_some() && supports(Feature::Tray)
    }

    pub(super) fn update(
        &mut self,
        menu: &MenuState,
        now: Option<&NowPlaying>,
        player_changed: bool,
    ) {
        if let Some(tray) = &self.tray {
            tray.set_menu(menu);
            tray.set_tooltip(&tray_tooltip(
                now,
                now.map_or(Duration::ZERO, |np| np.position),
            ));
        }
        let mut controls = self.controls.borrow_mut();
        if let Some(media) = &mut controls.media {
            if player_changed {
                media.update(media_state(now));
            }
            #[cfg(windows)]
            media.set_skip_enabled(menu.can_previous(), menu.can_next());
        }
        if let Some(buttons) = &controls.buttons {
            buttons.set_playing(menu.playing, menu.can_previous(), menu.can_next());
        }
    }

    pub(super) fn hover(&self, now: Option<&NowPlaying>, at: Duration) {
        if let Some(tray) = &self.tray {
            tray.set_tooltip(&tray_tooltip(now, at));
        }
    }

    pub(super) fn refresh_icon(&self) {
        if let Some(tray) = &self.tray {
            tray.refresh_icon();
        }
    }
}

#[cfg(target_os = "linux")]
mod bus;
#[cfg(target_os = "linux")]
pub(super) use bus::Native;
