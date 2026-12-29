//! Global hotkeys: the three of `settings.hotkeys` (`Hotkeys`, e.g. `"Ctrl+Alt+Space"`) and
//! the quick search's one (`QuickKey`). Each key is registered on its own: one that another
//! app holds drops none of the others.
//!
//! `global-hotkey` takes one event handler for the whole process, once: the first set stays.
//! So it's installed here once, and it looks each press up in `ROUTES`, which the registered
//! keys add themselves to and leave when they're dropped.

use std::sync::{Arc, Mutex, Once, PoisonError};

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::{Sender, UiCommand};

/// What a registered key's press runs, on the thread that registered it (its window's).
type Route = Arc<dyn Fn() + Send + Sync>;

/// The registered keys' ids and what their presses run.
static ROUTES: Mutex<Vec<(u32, Route)>> = Mutex::new(Vec::new());
static HANDLER: Once = Once::new();

/// Installs the one event handler, the first time a key is routed.
fn route(id: u32, on_press: Route) {
    HANDLER.call_once(|| {
        GlobalHotKeyEvent::set_event_handler(Some(|ev: GlobalHotKeyEvent| {
            if ev.state() != HotKeyState::Pressed {
                return;
            }
            // Cloned out first: what it runs may register or drop keys.
            let found = ROUTES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .find(|(id, _)| *id == ev.id())
                .map(|(_, r)| r.clone());
            if let Some(run) = found {
                run();
            }
        }));
    });
    ROUTES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((id, on_press));
}

fn unroute(id: u32) {
    ROUTES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|(seen, _)| *seen != id);
}

/// Parses `"Ctrl+Alt+Space"`-style text. A key without a modifier is refused: as a global
/// hotkey it would swallow that key in every other app.
pub fn parse_hotkey(s: &str) -> Result<HotKey, String> {
    let key: HotKey = s.trim().parse().map_err(|e| format!("hotkey {s:?}: {e}"))?;
    if key.mods.is_empty() {
        return Err(format!(
            "hotkey {s:?} needs a modifier (Ctrl, Alt, Shift or Super)"
        ));
    }
    Ok(key)
}

/// Whether two hotkey texts name the same keys, however each is spelled ("ctrl+alt+k" and
/// "Ctrl+Alt+KeyK"). Text that doesn't parse is the same as nothing.
pub fn same_hotkey(a: &str, b: &str) -> bool {
    match (parse_hotkey(a), parse_hotkey(b)) {
        (Ok(a), Ok(b)) => a.id() == b.id(),
        _ => false,
    }
}

/// Where the keys are registered: the system, or a test's stand-in.
trait System {
    fn take(&self, key: HotKey, cmd: UiCommand) -> Result<(), KeyError>;
    fn release(&self, key: HotKey);
}

struct Native {
    manager: GlobalHotKeyManager,
    tx: Sender<UiCommand>,
}

impl System for Native {
    fn take(&self, key: HotKey, cmd: UiCommand) -> Result<(), KeyError> {
        self.manager
            .register(key)
            .map_err(|e| KeyError::refused(key, &e))?;
        let tx = self.tx.clone();
        route(
            key.id(),
            Arc::new(move || {
                let _ = tx.send(cmd);
            }),
        );
        Ok(())
    }

    fn release(&self, key: HotKey) {
        unroute(key.id());
        let _ = self.manager.unregister(key);
    }
}

const COMMANDS: [UiCommand; 3] = [UiCommand::PlayPause, UiCommand::Next, UiCommand::Previous];

struct Set<S: System> {
    system: S,
    held: [Option<HotKey>; 3],
    /// Those that another app holds.
    taken: [bool; 3],
}

fn texts(cfg: &featherplay_store::Hotkeys) -> [&str; 3] {
    [&cfg.play_pause, &cfg.next, &cfg.previous]
}

impl<S: System> Set<S> {
    fn new(system: S) -> Self {
        Set {
            system,
            held: [None; 3],
            taken: [false; 3],
        }
    }

    fn heard(&self) -> [bool; 3] {
        self.held.map(|key| key.is_some())
    }

    fn release(&mut self, i: usize) {
        if let Some(key) = self.held[i].take() {
            self.system.release(key);
        }
    }

    /// Registers those of `cfg` that aren't yet, and lets go of what it doesn't name. The
    /// error says which couldn't be, and why; the rest are heard all the same.
    fn hear(&mut self, cfg: &featherplay_store::Hotkeys) -> Result<(), String> {
        let wanted = texts(cfg).map(parse_hotkey);
        // First, so a key can move from one to another.
        for (i, key) in wanted.iter().enumerate() {
            if self.held[i].map(|k| k.id()) != key.as_ref().ok().map(HotKey::id) {
                self.release(i);
            }
        }
        let mut missed = Vec::new();
        for (i, key) in wanted.into_iter().enumerate() {
            self.taken[i] = false;
            if self.held[i].is_some() {
                continue;
            }
            let key = key.map_err(KeyError::Invalid);
            match key.and_then(|key| self.system.take(key, COMMANDS[i]).map(|()| key)) {
                Ok(key) => self.held[i] = Some(key),
                Err(e) => {
                    self.taken[i] = e.taken();
                    missed.push(e.to_string());
                }
            }
        }
        if missed.is_empty() {
            Ok(())
        } else {
            Err(missed.join("; "))
        }
    }

    /// From the keys of `old` (none: they were off) to those of `new`. An error when one that
    /// changed is refused: then `old`'s are back, or with none of those, the free ones stay. One
    /// that didn't change may be refused without holding this up.
    fn change(
        &mut self,
        old: Option<&featherplay_store::Hotkeys>,
        new: &featherplay_store::Hotkeys,
    ) -> Result<(), KeyError> {
        let missed = self.hear(new);
        let changed = |i: usize| {
            old.is_none_or(|old| {
                let (old, new) = (texts(old)[i], texts(new)[i]);
                old != new && !same_hotkey(old, new)
            })
        };
        if (0..3).all(|i| self.held[i].is_some() || !changed(i)) {
            return Ok(());
        }
        let taken = (0..3).any(|i| self.taken[i] && changed(i));
        if let Some(old) = old {
            let _ = self.hear(old);
        }
        missed.map_err(|why| {
            if taken {
                KeyError::Taken(why)
            } else {
                KeyError::Failed(why)
            }
        })
    }
}

impl<S: System> Drop for Set<S> {
    fn drop(&mut self) {
        for i in 0..3 {
            self.release(i);
        }
    }
}

/// The playback hotkeys. The ones that could be registered stay so until this is dropped.
/// Create it on the UI thread: the hotkey window belongs to the thread that creates it.
pub struct Hotkeys(Set<Native>);

impl Hotkeys {
    /// None are registered yet.
    pub fn new(tx: Sender<UiCommand>) -> Result<Self, String> {
        let manager = GlobalHotKeyManager::new().map_err(|e| format!("hotkey manager: {e}"))?;
        Ok(Hotkeys(Set::new(Native { manager, tx })))
    }

    /// Registers those of `cfg` that aren't yet. The error names the ones that couldn't be;
    /// the others work.
    pub fn hear(&mut self, cfg: &featherplay_store::Hotkeys) -> Result<(), String> {
        self.0.hear(cfg)
    }

    /// Moves from `old` (`None`: they were off) to `new`. An error when a key that changed is
    /// refused: `old`'s are back then. The keys that didn't change stay registered throughout.
    pub fn change(
        &mut self,
        old: Option<&featherplay_store::Hotkeys>,
        new: &featherplay_store::Hotkeys,
    ) -> Result<(), KeyError> {
        self.0.change(old, new)
    }

    /// Which of play or pause, next and previous are registered.
    pub fn heard(&self) -> [bool; 3] {
        self.0.heard()
    }

    /// Which of them another app holds.
    pub fn taken(&self) -> [bool; 3] {
        self.0.taken
    }
}

/// Why a key couldn't be registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    /// The text isn't a key with a modifier (`parse_hotkey`).
    Invalid(String),
    /// Another app holds it.
    Taken(String),
    /// The system wouldn't register it, for another reason.
    Failed(String),
}

impl KeyError {
    fn refused(key: HotKey, e: &global_hotkey::Error) -> Self {
        let why = format!("registering {key}: {e}");
        match e {
            global_hotkey::Error::AlreadyRegistered(_) => Self::Taken(why),
            _ => Self::Failed(why),
        }
    }

    pub fn taken(&self) -> bool {
        matches!(self, Self::Taken(_))
    }
}

impl std::fmt::Display for KeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Invalid(why) | Self::Taken(why) | Self::Failed(why)) = self;
        f.write_str(why)
    }
}

/// One hotkey of its own (the quick search's), registered until this is dropped. Create it
/// on the UI thread, as `Hotkeys`.
pub struct QuickKey {
    manager: GlobalHotKeyManager,
    key: HotKey,
}

impl QuickKey {
    /// Registers `text`; each press runs `on_press` on this thread.
    pub fn register(
        text: &str,
        on_press: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, KeyError> {
        let key = parse_hotkey(text).map_err(KeyError::Invalid)?;
        let manager = GlobalHotKeyManager::new()
            .map_err(|e| KeyError::Failed(format!("hotkey manager: {e}")))?;
        manager
            .register(key)
            .map_err(|e| KeyError::refused(key, &e))?;
        route(key.id(), Arc::new(on_press));
        Ok(QuickKey { manager, key })
    }
}

impl Drop for QuickKey {
    fn drop(&mut self) {
        unroute(self.key.id());
        let _ = self.manager.unregister(self.key);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A system where other apps hold some keys.
    #[derive(Default)]
    struct Desk {
        others: Vec<u32>,
        /// Keys the system itself keeps from everyone.
        never: Vec<u32>,
        ours: RefCell<Vec<u32>>,
        /// Every key let go of, in order.
        released: RefCell<Vec<u32>>,
    }

    impl System for Desk {
        fn take(&self, key: HotKey, _: UiCommand) -> Result<(), KeyError> {
            let mut ours = self.ours.borrow_mut();
            let refused = if self.never.contains(&key.id()) {
                global_hotkey::Error::FailedToRegister("no such key".into())
            } else if self.others.contains(&key.id()) || ours.contains(&key.id()) {
                global_hotkey::Error::AlreadyRegistered(key)
            } else {
                ours.push(key.id());
                return Ok(());
            };
            Err(KeyError::refused(key, &refused))
        }

        fn release(&self, key: HotKey) {
            self.ours.borrow_mut().retain(|id| *id != key.id());
            self.released.borrow_mut().push(key.id());
        }
    }

    fn keys(all: [&str; 3]) -> featherplay_store::Hotkeys {
        let [play_pause, next, previous] = all.map(|k| format!("Ctrl+Alt+{k}"));
        featherplay_store::Hotkeys {
            play_pause,
            next,
            previous,
        }
    }

    fn id(key: &str) -> u32 {
        parse_hotkey(&format!("Ctrl+Alt+{key}")).unwrap().id()
    }

    #[test]
    fn a_taken_hotkey_holds_up_none_of_the_others() {
        let mut set = Set::new(Desk {
            others: vec![id("Left"), id("Right"), id("T")],
            never: vec![id("N")],
            ..Desk::default()
        });
        let first = keys(["Space", "Right", "Left"]);
        assert!(set.change(None, &first).is_err());
        assert_eq!(set.heard(), [true, false, false]);
        assert_eq!(set.taken, [false, true, true]);

        // One is corrected while the other is still taken, then the other.
        let second = keys(["Space", "J", "Left"]);
        assert_eq!(set.change(Some(&first), &second), Ok(()));
        assert_eq!(set.heard(), [true, true, false]);
        let third = keys(["Space", "J", "U"]);
        assert_eq!(set.change(Some(&second), &third), Ok(()));
        assert_eq!(set.heard(), [true; 3]);

        // A taken one is refused, and the one it was for keeps its key.
        // Only another app's key is called that.
        for (key, taken) in [("T", true), ("N", false)] {
            let why = set.change(Some(&third), &keys(["Space", key, "U"]));
            assert_eq!(why.unwrap_err().taken(), taken, "{key}");
            assert_eq!(set.heard(), [true; 3]);
        }
        assert_eq!(set.taken, [false; 3]);
        assert!(set.system.ours.borrow().contains(&id("J")));
        // Two of them may change places.
        let swapped = keys(["Space", "U", "J"]);
        assert_eq!(set.change(Some(&third), &swapped), Ok(()));
        // The one nobody touched was there all along.
        assert!(!set.system.released.borrow().contains(&id("Space")));
        drop(set);
    }
}
