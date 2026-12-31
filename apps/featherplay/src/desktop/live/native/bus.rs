//! ksni and MPRIS can both wait for D-Bus. Keep registration, updates and
//! teardown off the window thread. Neither service needs a Wayland surface.
use std::sync::{Arc, Mutex, PoisonError, Weak, mpsc};
use std::time::Duration;

use featherplay_controller::log;
use featherplay_integrations::{NowPlaying, tray_tooltip};
use featherplay_platform::{Feature, media_controls::MediaControls, supports, tray::MenuState};

use super::{Dispatch, Request, available, media_handler, media_state, tray};

struct Snapshot {
    menu: MenuState,
    now: Option<NowPlaying>,
}

type Pending = Arc<Mutex<Option<Snapshot>>>;

pub(in super::super) struct Native {
    pending: Pending,
    signal: mpsc::SyncSender<()>,
    // None while registering. The desktop can outlive a failed registration.
    pub(in super::super) tray_registered: Option<bool>,
}

impl Native {
    pub(in super::super) fn new(_: &rune::WindowHandle, ui: Weak<Dispatch>) -> Self {
        let pending = Pending::default();
        let data = pending.clone();
        let (signal, receive) = mpsc::sync_channel(1);
        let started = std::thread::Builder::new()
            .name("featherplay-desktop".into())
            .spawn(move || {
                let icon = tray(ui.clone());
                let Some(target) = ui.upgrade() else { return };
                if !target.send(Request::TrayReady(icon.is_some())) {
                    return;
                }
                drop(target);
                let mut media = available(MediaControls::without_window(media_handler(ui)));
                let mut last = None;
                while receive.recv().is_ok() {
                    let next = data.lock().unwrap_or_else(PoisonError::into_inner).take();
                    let Some(Snapshot { menu, now }) = next else {
                        continue;
                    };
                    if let Some(icon) = &icon {
                        icon.set_menu(&menu);
                        icon.set_tooltip(&tray_tooltip(now.as_ref(), Duration::ZERO));
                    }
                    if let Some(media) = &mut media {
                        media.set_previous_enabled(menu.can_previous());
                        if last != now {
                            media.update(media_state(now.as_ref()));
                            last = now;
                        }
                    }
                }
            });
        if let Err(e) = &started {
            log!("desktop thread: {e}");
        }
        Self {
            pending,
            signal,
            tray_registered: started.is_err().then_some(false),
        }
    }

    pub(in super::super) fn has_tray(&self) -> bool {
        self.tray_registered == Some(true) && supports(Feature::Tray)
    }

    pub(in super::super) fn update(&self, menu: &MenuState, now: Option<&NowPlaying>, _: bool) {
        // Only the latest projection matters if the desktop falls behind.
        let snapshot = Snapshot {
            menu: menu.clone(),
            now: now.cloned(),
        };
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = Some(snapshot);
        let _ = self.signal.try_send(());
    }
}
