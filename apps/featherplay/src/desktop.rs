//! Native integrations belong to the live window. The probe has no native
//! registrations, even when it runs the same startup and shutdown callbacks.
#[cfg(not(feature = "probe"))]
mod live;
#[cfg(not(feature = "probe"))]
pub(crate) use live::*;

#[cfg(feature = "probe")]
pub(crate) use probe::*;

/// Whether the system gave us a key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Got {
    Yes,
    /// Another app has it.
    Taken,
    No,
}

#[cfg(feature = "probe")]
mod probe {
    use super::Got;
    use crate::State;
    use featherplay_controller::controller::{Change, UiEvent};

    pub(crate) struct Desktop {
        pub(crate) window: Option<rune::WindowHandle>,
        pub(crate) hidden: bool,
        pub(crate) focused: bool,
        pub(crate) has_tray: bool,
    }

    impl Default for Desktop {
        fn default() -> Self {
            Self {
                window: None,
                hidden: false,
                focused: false,
                has_tray: true,
            }
        }
    }

    /// The probe's other apps have the keys it was told of, and the system keeps
    /// F12 for itself.
    fn got(s: &State, key: &str) -> Got {
        if s.preferences.taken.iter().any(|taken| taken == key) {
            Got::Taken
        } else if key.ends_with("+F12") {
            Got::No
        } else {
            Got::Yes
        }
    }

    pub(crate) fn apply_shortcut(s: &mut State, change: &Change) -> Got {
        match change {
            // One that stays as it is may be another app's.
            Change::Hotkeys(Some(new)) => {
                let old = s.settings.hotkeys.as_ref();
                [
                    (&new.play_pause, old.map(|k| &k.play_pause)),
                    (&new.next, old.map(|k| &k.next)),
                    (&new.previous, old.map(|k| &k.previous)),
                ]
                .into_iter()
                .filter(|(key, old)| *old != Some(*key))
                .map(|(key, _)| got(s, key))
                .find(|got| *got != Got::Yes)
                .unwrap_or(Got::Yes)
            }
            Change::QuickSearch(true) => got(s, crate::preferences::quick_key(&s.settings)),
            Change::QuickSearchKey(key) => got(s, key),
            _ => Got::Yes,
        }
    }

    pub(crate) fn heard(s: &State) -> [Got; 4] {
        let keys = s.settings.hotkeys.as_ref();
        let [play, next, previous] = keys.map_or([Got::Yes; 3], |keys| {
            [&keys.play_pause, &keys.next, &keys.previous].map(|key| got(s, key))
        });
        let quick = if s.settings.quick_search {
            got(s, crate::preferences::quick_key(&s.settings))
        } else {
            Got::Yes
        };
        [play, next, previous, quick]
    }

    pub(crate) fn hush(_: &mut State, _: bool) {}
    pub(crate) fn event(_: &mut State, _: &UiEvent) {}
    pub(crate) fn poll(_: &mut State, _: &mut rune::Tx) -> bool {
        false
    }
    pub(crate) fn can_hide(s: &State) -> bool {
        s.desktop.has_tray
    }
    pub(crate) fn to_tray(s: &mut State) -> bool {
        if !can_hide(s) {
            return false;
        }
        s.desktop.hidden = true;
        true
    }
    pub(crate) fn stop(s: &mut State) {
        s.desktop.window = None;
    }
}
