//! Walks every entry of the gallery: what the keyboard and assistive
//! technology find, what can be read, and what moves and stops.

use featherplay_store::{ColourTheme, ReduceMotion, ThemeMode};
use rune::{Color, Env, Key, Runtime, tooling::HeadlessScopeGuard};

use super::{Entry, Ground, Hand, WIDE, act, entries, let_go, specimens};
use crate::probe::press;
use crate::ui::look::laid;
use crate::ui::parts::slide::silence;
use crate::{State, shell};

/// One entry, on a clock of its own: it stands still until it is told to go.
pub(crate) struct Reel {
    pub rt: Runtime<State>,
    pace: f64,
    _scope: HeadlessScopeGuard,
}

impl Reel {
    pub(crate) fn mount(name: &str, dark: bool) -> Self {
        let scope = HeadlessScopeGuard::enter();
        let state = crate::probe::start(&format!("gallery/{name}"), dark).unwrap();
        let rt = shell::app(state).headless_runtime((WIDE, 1400.), Env::new(dark, 1.));
        let mut reel = Self {
            rt,
            pace: 1.,
            _scope: scope,
        };
        reel.rest();
        reel
    }

    pub(crate) fn show(&mut self, entry: &'static Entry) {
        self.rt
            .update(|s, _| s.gallery.as_mut().unwrap().show(entry));
        self.rest();
    }

    fn set(&mut self, change: impl FnOnce(&mut State) + 'static) {
        self.rt.update(|s, _| {
            change(s);
            s.update_theme();
        });
        self.rest();
    }

    /// Let this much time pass, sixty frames a second. At a pace of 0.25 the
    /// part only sees a quarter of it.
    pub(crate) fn play(&mut self, seconds: f64) {
        for _ in 0..(seconds * 60.).round() as usize {
            self.rt.frame(self.pace / 60.);
        }
    }

    pub(crate) fn pace(&mut self, pace: f64) {
        self.pace = pace;
    }

    /// Open, or close again, from wherever it is.
    pub(crate) fn turn(&mut self) {
        self.rt.update(|s, tx| {
            tx.animated();
            let g = s.gallery.as_mut().unwrap();
            g.open = !g.open;
        });
        self.rt.frame(0.);
    }

    pub(crate) fn rest(&mut self) {
        for _ in 0..12 {
            self.rt.frame(0.1);
        }
    }

    /// Opacity and place of an element with all that moves it.
    fn drawn(&self, key: &str) -> Option<([f32; 4], f32)> {
        self.rt
            .elements()
            .into_iter()
            .rfind(|e| e.key.as_deref() == Some(key))
            .map(|e| (e.rect, e.opacity * e.layer_opacity))
    }
}

/// The same for the whole tree, to compare two moments.
fn all(rt: &Runtime<State>) -> Vec<(String, [f32; 4], f32)> {
    rt.elements()
        .into_iter()
        .map(|e| (e.path, e.rect, e.opacity * e.layer_opacity))
        .collect()
}

fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance() + 0.05, b.luminance() + 0.05);
    a.max(b) / a.min(b)
}

/// Texts and icons too faint for what is painted under them.
fn faint(rt: &Runtime<State>, on: Ground) -> Vec<String> {
    let look = &rt.state.look;
    // The light counts as its hardest colour.
    let base = match (on, look.light.band) {
        (Ground::Page, _) => look.ground,
        (Ground::Bar, None) => look.bar,
        (Ground::Song, None) => look.ground,
        (_, Some(band)) => band.hardest(),
    };
    let all = rt.elements();
    let mut bad = Vec::new();
    for (i, e) in all.iter().enumerate() {
        let shown = e.opacity * e.layer_opacity;
        let Some(ink) = e.text_color.filter(|ink| ink.a * shown > 0.05) else {
            continue;
        };
        let words = e.text.as_deref().is_some_and(|t| !t.trim().is_empty());
        // What cannot be used may be fainter, and its reason is told.
        if e.disabled || !(words || e.role == "icon") {
            continue;
        }
        let (x, y) = (e.rect[0] + e.rect[2] * 0.5, e.rect[1] + e.rect[3] * 0.5);
        // The names on a ground that slides are cut off at its edge.
        let [vx, vy, vw, vh] = e.visible;
        let seen = vx <= x && x <= vx + vw && vy <= y && y <= vy + vh;
        if !seen && e.path.contains("-chosen-names") {
            continue;
        }
        let mut under = base;
        for b in &all[..i] {
            let [bx, by, w, h] = b.rect;
            let covers = bx <= x && x <= bx + w && by <= y && y <= by + h;
            let sheet = b.key.as_deref().is_some_and(|k| k.starts_with("sheet-"));
            let fill = b.effective_fill.unwrap_or(b.fill);
            let a = fill.a * b.opacity * b.layer_opacity;
            if covers && !sheet && b.rect[2] < WIDE && a > 0. {
                under = laid(under, fill.alpha(a));
            }
        }
        let got = contrast(laid(under, ink.alpha(ink.a * shown)), under);
        let least = if words { 4.5 } else { 3. };
        if got < least - 0.02 {
            let what = e.text.as_deref().unwrap_or("icon");
            bad.push(format!("{what} in {}: {got:.2}", e.path));
        }
    }
    bad
}

const STEP: f32 = 24.;

/// What a keyboard and a reader need from every control on the sheet.
fn unnamed(rt: &Runtime<State>) -> Vec<String> {
    let mut bad = Vec::new();
    for e in rt.elements() {
        if !e.focusable {
            continue;
        }
        let name = e.accessible_name.as_deref().unwrap_or_default();
        if name.is_empty() || e.role.is_empty() || e.role == "group" {
            bad.push(format!("{}: {:?} {name:?}", e.path, e.role));
        }
        if e.rect[2] < STEP || e.rect[3] < STEP {
            bad.push(format!("{}: only {:?}", e.path, &e.rect[2..]));
        }
    }
    bad
}

/// Every entry in one theme, at rest and, if asked, under each hand.
fn walk(reel: &mut Reel, theme: &str, hands: bool) -> Vec<String> {
    let mut bad = Vec::new();
    for entry in entries() {
        let mut say = |state: &str, found: Vec<String>| {
            bad.extend(
                found
                    .into_iter()
                    .map(|f| format!("{theme} {} {state}: {f}", entry.name)),
            );
        };
        reel.show(entry);
        say("at rest", unnamed(&reel.rt));
        say("at rest", faint(&reel.rt, entry.ground));
        if entry.moves || !hands {
            continue;
        }
        for (place, hand, key) in specimens(&reel.rt.state) {
            if hand == Hand::Off {
                continue;
            }
            act(&mut reel.rt, &place, &key, hand);
            reel.play(0.4);
            let state = format!("{key} {hand:?}");
            say(&state, faint(&reel.rt, entry.ground));
            if hand == Hand::Keys {
                let on = reel
                    .rt
                    .elements()
                    .into_iter()
                    .any(|e| e.key.as_deref() == Some(&key) && e.focused && e.focus_visible);
                if !on {
                    say(&state, vec!["the keyboard does not show".into()]);
                }
            }
            let_go(&mut reel.rt, hand);
            reel.rt.update(|_, tx| tx.blur());
            reel.play(0.3);
        }
    }
    bad
}

/// There and back, held, slowed and turned halfway. Nothing jumps, stays
/// behind or goes on asking for frames.
fn turned(reel: &mut Reel, entry: &'static Entry) {
    let name = entry.name;
    let closed = all(&reel.rt);
    reel.turn();
    reel.rest();
    assert!(!reel.rt.frame(0.1), "{name}: still at work when open");
    assert_ne!(closed, all(&reel.rt), "{name}: did nothing");
    reel.turn();
    reel.rest();
    assert_eq!(all(&reel.rt), closed, "{name}: left something behind");
    reel.turn();
    reel.pace(0.25);
    reel.play(0.2);
    let slow = all(&reel.rt);
    reel.pace(0.);
    reel.play(0.5);
    assert_eq!(all(&reel.rt), slow, "{name}: moved while it was held");
    reel.pace(1.);
    let before = reel.drawn("moved");
    reel.turn();
    if let (Some((_, before)), Some((_, after))) = (before, reel.drawn("moved")) {
        assert!((before - after).abs() < 0.05, "{name}: {before} to {after}");
    }
    reel.rest();
    assert_eq!(all(&reel.rt), closed, "{name}: lost its way back");
}

/// With reduced motion the first frame is the last.
fn at_once(reel: &mut Reel, entry: &'static Entry) {
    for _ in 0..2 {
        reel.turn();
        let first = all(&reel.rt);
        reel.rest();
        assert_eq!(first, all(&reel.rt), "{} moved", entry.name);
    }
}

fn every_transition_has_an_entry() {
    for body in include_str!("../../ui/motion.rs")
        .split("\npub(crate) fn ")
        .skip(1)
    {
        let name = body.split('(').next().unwrap().replace('_', "-");
        if body[..body.find("\n}").unwrap()].contains("shown(") {
            let entry = format!("move-{name}");
            assert!(entries().any(|e| e.name == entry), "no {entry}");
        }
    }
}

/// The one test of the parts. A new entry is in it by being in the gallery.
#[test]
fn every_entry_can_be_found_read_and_comes_to_rest() {
    every_transition_has_an_entry();
    let mut reel = Reel::mount("play", true);
    let mut bad = walk(&mut reel, "dark", true);
    for entry in entries() {
        reel.show(entry);
        if entry.moves {
            turned(&mut reel, entry);
        }
        // Only the light on a line that waits for its song goes on.
        if entry.name != "seek" {
            assert!(!reel.rt.frame(0.1), "{}: still at work", entry.name);
        }
    }
    reel.set(|s| s.settings.reduce_motion = ReduceMotion::On);
    // What the callers of these decide for themselves is checked with them.
    let callers = ["move-pane", "move-clear"];
    for entry in entries().filter(|e| !callers.contains(&e.name)) {
        reel.show(entry);
        if entry.moves {
            at_once(&mut reel, entry);
        }
        assert!(!reel.rt.frame(0.1), "{}: still at work", entry.name);
    }
    reel.set(|s| s.settings.theme = ThemeMode::Light);
    bad.extend(walk(&mut reel, "light", true));
    for theme in ColourTheme::ALL {
        reel.set(move |s| s.settings.colour_theme = theme);
        bad.extend(walk(&mut reel, &format!("{theme:?}"), false));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_menu_takes_the_keyboard_and_gives_it_back() {
    let mut reel = Reel::mount("menu-open", true);
    let focus = |reel: &Reel| reel.rt.presented_focus_key().map(str::to_owned);
    reel.rt.focus_by_role("button", "More");
    press(&mut reel.rt, Key::Enter);
    reel.rest();
    assert_eq!(focus(&reel).as_deref(), Some("menu-opened/Not for me"));
    // A dimmed row can be reached, so that its reason is read, and not pressed.
    press(&mut reel.rt, Key::Down);
    reel.rest();
    assert_eq!(focus(&reel).as_deref(), Some("menu-opened/Shuffle"));
    press(&mut reel.rt, Key::Enter);
    assert_eq!(reel.rt.state.gallery.as_ref().unwrap().presses, 0);
    press(&mut reel.rt, Key::Down);
    press(&mut reel.rt, Key::Enter);
    assert_eq!(reel.rt.state.gallery.as_ref().unwrap().presses, 1);
    press(&mut reel.rt, Key::Escape);
    reel.rest();
    assert!(reel.drawn("menu-opened").is_none());
    assert_eq!(focus(&reel).as_deref(), Some("menu-trigger"));
}

#[test]
fn a_slider_follows_the_hand_and_the_keys() {
    let mut reel = Reel::mount("seek", true);
    let at = |reel: &Reel, i: usize| reel.rt.state.gallery.as_ref().unwrap().slides[i].at();
    let [x, y, w, h] = reel.rt.presented("seek:0").unwrap().0;
    let y = y + h * 0.5;
    reel.rt.pointer_move(x + w * 0.25, y);
    reel.rt.pointer_down(x + w * 0.25, y);
    reel.rt.frame(0.);
    assert!((at(&reel, 0) - 0.25).abs() < 0.01);
    reel.rt.pointer_move(x + w * 0.8, y + 200.);
    reel.rt.frame(0.);
    assert!(
        (at(&reel, 0) - 0.8).abs() < 0.01,
        "lost the hand below the line"
    );
    reel.rt.pointer_up(x + w * 0.8, y + 200.);
    reel.rt.frame(0.);
    assert!((at(&reel, 0) - 0.8).abs() < 0.01);
    reel.rt.focus_by_role_in("seek-3", "slider", "Seek");
    let before = at(&reel, 3);
    press(&mut reel.rt, Key::Right);
    assert!((at(&reel, 3) - before - 0.01).abs() < 0.001);
    press(&mut reel.rt, Key::End);
    assert_eq!(at(&reel, 3), 1.);
    // A silence too short to see is drawn, and hit, eight points wide.
    let marks = [(0., 0.001), (0.999, 1.)];
    assert_eq!(silence(&marks, 400., 0.015), Some(0.001));
    assert_eq!(silence(&marks, 400., 0.985), Some(1.));
    assert_eq!(silence(&marks, 400., 0.5), None);
}
