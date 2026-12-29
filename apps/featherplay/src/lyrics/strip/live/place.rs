//! A strip grows upwards from the middle of its bottom edge. Settings keep
//! that point in desktop pixels, Rune takes offsets in display-local points.
use super::{Displayed, Host, Strip, scale};
use crate::State;
use featherplay_core::sync::LockExt;
use featherplay_store::StripPlace;
use rune::{Align, Display, DisplayTarget, OverlayPlacement, ScreenEdge, Tx, WakeKey};

/// How far above the taskbar it stands until it is moved.
pub(super) const ABOVE: f32 = 32.;
const SAVE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"lyric-xy"));

#[derive(Default)]
pub(super) struct Drag {
    pub(super) armed: bool,
    last: Option<(i32, i32)>,
    pending: Option<(i32, i32)>,
}

impl Drag {
    fn observe(&mut self, [x, y, w, h]: [f32; 4], scale: f32) -> bool {
        let px = |n: f32| (n * scale).round() as i32;
        let point = (px(x).saturating_add(px(w) / 2), px(y).saturating_add(px(h)));
        let before = self.last.replace(point);
        // A click without travel can be followed by a line wrapping. The
        // panel's top changes then, but its bottom centre stays put.
        if !self.armed || before.is_none_or(|last| last == point) {
            return false;
        }
        self.pending = Some(point);
        true
    }

    fn take(&mut self) -> Option<(i32, i32)> {
        self.armed = false;
        self.pending.take()
    }
}

// The native move loop consumes button-up. Observe moves of the whole
// panel and replace one settle deadline. The rectangle has the screen's own
// points, and the window's scale has its zoom in it.
pub(super) fn moved(strip: &mut Strip, rect: [f32; 4], tx: &mut Tx) {
    tx.live_only();
    let high = rect[3];
    if strip.high.replace(high) != Some(high) {
        strip.post.send(move |s| grew(s, high));
    }
    let scale = tx.scale() / strip.zoom;
    if !strip.drag.lock_or_recover().observe(rect, scale) {
        return;
    }
    let due = tx.clock() + 0.4;
    strip.settle = Some(due);
    tx.wake_at_key(SAVE, due);
}

pub(super) fn cancel(strip: &mut Strip, tx: &mut Tx) -> bool {
    if strip.settle.take().is_some() {
        tx.cancel_wake(SAVE);
    }
    // A session reset can dismiss the strip directly. Don't carry an
    // unfinished drag into the next session.
    strip.drag.lock_or_recover().take();
    false
}

pub(super) fn poll(strip: &mut Strip, now: f64, _: &mut Tx) -> bool {
    if strip.settle.is_some_and(|due| now >= due) {
        strip.settle = None;
        strip.post.send(flush_place);
    }
    false
}

pub(crate) fn flush_place(s: &mut State) {
    if crate::preferences::applying_file(s) {
        return;
    }
    let Some(point) = s.lyrics.strip.drag.lock_or_recover().take() else {
        return;
    };
    let Some(anchor) = dragged(point, &rune::displays()) else {
        return;
    };
    let mut prefs = s.settings.desktop_lyrics.clone();
    if prefs.place != Some(anchor.place) {
        prefs.place = Some(anchor.place);
        super::super::write_desktop(s, prefs);
    }
    // Reclaim placement from the native move loop so the next wrapped
    // line grows upwards even if the user locks the strip immediately.
    let host = &mut s.lyrics.strip;
    if let Some(shown) = &mut host.shown {
        shown.place = Some(anchor.place);
        host.anchor = Some(anchor);
        let size = size(shown, host.high);
        host.put(size);
    }
}

/// How large the window is. Until it has told how high it got, there is room
/// for a line of two rows.
fn size(shown: &Displayed, high: Option<f32>) -> (f32, f32) {
    let least = || scale(shown.frame.size).height() * shown.zoom;
    (shown.frame.width * shown.zoom, high.unwrap_or_else(least))
}

/// Its lines take more room or less. Its foot stays where it was put unless its
/// top would leave the screen.
fn grew(s: &mut State, high: f32) {
    let host = &mut s.lyrics.strip;
    let Some(shown) = &host.shown else { return };
    host.high = Some(high);
    let size = size(shown, host.high);
    let place = host.anchor.as_ref().map(|a| a.position(size));
    let mut drag = host.drag.lock_or_recover();
    if place == host.put || drag.pending.is_some() {
        return;
    }
    // This is no drag, even after a click.
    drag.armed = false;
    drop(drag);
    host.put(size);
}

impl Host {
    fn put(&mut self, size: (f32, f32)) {
        if let (Some(anchor), Some(handle)) = (&self.anchor, &self.overlay) {
            self.put = Some(anchor.position(size));
            handle.set_display(anchor.target.clone());
            handle.set_placement(self.put);
        }
    }
}

pub(super) struct Anchor {
    target: DisplayTarget,
    place: StripPlace,
    scale: f32,
    // Rune's Edge offsets start at the work area on Windows and at
    // the full display bounds on X11.
    left: i32,
    bottom: i32,
}

impl Anchor {
    fn new(display: &Display, point: Option<(i32, i32)>) -> Self {
        let ((l, t), (w, h)) = display.work_area();
        let r = l.saturating_add_unsigned(w);
        let b = t.saturating_add_unsigned(h);
        let scale = display.scale as f32;
        let (x, bottom) = point.unwrap_or_else(|| {
            (
                l.midpoint(r),
                b.saturating_sub((ABOVE * scale).round() as i32),
            )
        });
        Self {
            target: display
                .id
                .clone()
                .map_or(DisplayTarget::Primary, DisplayTarget::Id),
            place: StripPlace {
                x,
                bottom,
                screen: [l, t, r, b],
            },
            scale,
            left: if cfg!(windows) { l } else { display.position.0 },
            bottom: if cfg!(windows) {
                b
            } else {
                display.position.1.saturating_add_unsigned(display.size.1)
            },
        }
    }

    /// How wide its screen is, in points.
    fn room(&self) -> f32 {
        let [l, _, r, _] = self.place.screen;
        (r - l) as f32 / self.scale
    }

    fn position(&self, (w, h): (f32, f32)) -> OverlayPlacement {
        let px = |n: f32| (n * self.scale).round() as i32;
        let [l, t, r, b] = self.place.screen;
        let left = self
            .place
            .x
            .saturating_sub(px(w) / 2)
            .min(r.saturating_sub(px(w)))
            .max(l);
        let bottom = self.place.bottom.min(b).max(t.saturating_add(px(h)));
        OverlayPlacement::Edge {
            edge: ScreenEdge::Bottom,
            align: Align::Start,
            inset: (left - self.left) as f32 / self.scale,
            margin: (self.bottom - bottom) as f32 / self.scale,
        }
    }
}

fn at((x, bottom): (i32, i32), displays: &[Display]) -> Option<Anchor> {
    let y = bottom.checked_sub(1)?;
    let d = displays.iter().find(|d| {
        let (l, t) = d.position;
        (l..l.saturating_add_unsigned(d.size.0)).contains(&x)
            && (t..t.saturating_add_unsigned(d.size.1)).contains(&y)
    })?;
    Some(Anchor::new(d, Some((x, bottom))))
}

fn dragged((x, bottom): (i32, i32), displays: &[Display]) -> Option<Anchor> {
    // on_screen_layout is relative to the primary display, which can have
    // a nonzero origin on an X11 desktop.
    let (l, t) = displays
        .iter()
        .find(|d| d.primary)
        .map_or((0, 0), |d| d.position);
    at((l.checked_add(x)?, t.checked_add(bottom)?), displays)
}

fn saved(place: StripPlace, displays: &[Display]) -> Option<Anchor> {
    at((place.x, place.bottom), displays).filter(|a| a.place.screen == place.screen)
}

fn opening(s: &State, place: Option<StripPlace>) -> Option<Anchor> {
    let displays = rune::displays();
    if let Some(anchor) = place.and_then(|p| saved(p, &displays)) {
        return Some(anchor);
    }
    if !s.desktop.hidden
        && let Some(w) = &s.desktop.window
        && w.is_minimized() != Some(true)
        && let Some(display) = w.display()
    {
        return Some(Anchor::new(&display, None));
    }
    displays
        .iter()
        .find(|d| d.primary)
        .or_else(|| displays.first())
        .map(|d| Anchor::new(d, None))
}

/// Find the point that it stands on, when it opens or the setting says another.
pub(super) fn aim(s: &mut State) {
    let place = s.settings.desktop_lyrics.place;
    let host = &s.lyrics.strip;
    if host.shown.is_none() {
        // A renderer change keeps the active anchor, including the default
        // on a different monitor, only while that work area still exists.
        let current = host.anchor.as_ref().map(|a| a.place);
        s.lyrics.strip.anchor = opening(s, current.or(place));
    } else if host.shown.as_ref().is_some_and(|old| old.place != place) {
        s.lyrics.strip.anchor = opening(s, place);
    }
}

/// How wide the screen is that it stands on.
pub(super) fn wide(s: &State) -> f32 {
    let anchor = s.lyrics.strip.anchor.as_ref();
    anchor.map_or(f32::INFINITY, Anchor::room)
}

pub(super) fn put(s: &mut State, shown: &Displayed) {
    let host = &mut s.lyrics.strip;
    if host.anchor.is_none() {
        if host.shown.is_none()
            && let Some(handle) = &host.overlay
        {
            handle.set_display(DisplayTarget::Primary);
            handle.set_placement(None);
        }
        return;
    }
    let looks = |d: &Displayed| (d.place, d.frame.width, d.frame.size, d.zoom);
    if host
        .shown
        .as_ref()
        .is_none_or(|old| looks(old) != looks(shown))
    {
        host.put(size(shown, host.high));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::DisplayId;

    fn displays() -> [Display; 2] {
        [false, true].map(|primary| Display {
            id: Some(DisplayId::from_raw(if primary { 1 } else { 2 })),
            name: None,
            position: if primary { (320, 0) } else { (-1600, -180) },
            size: (1920, 1080),
            scale: if primary { 1. } else { 1.5 },
            primary,
        })
    }

    #[test]
    fn a_taller_locked_strip_returns_to_the_saved_corner_after_wrapping() {
        let displays = displays();
        // Near the top right of a second display at 150% scale. There is
        // room above the anchor for one group, but not a wrapped translation.
        let place = StripPlace {
            x: 300,
            bottom: 60,
            screen: [-1600, -180, 320, 900],
        };
        let anchor = saved(place, &displays).unwrap();
        for h in [100., 152., 190., 320., 212., 152., 100.] {
            let OverlayPlacement::Edge { inset, margin, .. } = anchor.position((440., h)) else {
                panic!("expected bottom edge placement");
            };
            let left = -1600 + (inset * 1.5).round() as i32;
            let bottom = 900 - (margin * 1.5).round() as i32;
            assert_eq!(left + 660, 320);
            assert_eq!(bottom, place.bottom.max(-180 + (h * 1.5).round() as i32));
            assert_eq!(anchor.place, place);
        }
    }

    #[test]
    fn only_a_drag_saves_the_last_bottom_centre_before_lock() {
        let mut drag = Drag::default();
        assert!(!drag.observe([580., 940., 760., 100.], 1.));
        drag.armed = true;
        assert!(!drag.observe([580., 908., 760., 132.], 1.));
        assert_eq!(drag.take(), None);
        drag.armed = true;
        assert!(drag.observe([520., 800., 760., 132.], 1.));
        assert!(drag.observe([-1100., 250., 760., 100.], 1.5));
        let displays = displays();
        let place = dragged(drag.take().unwrap(), &displays).unwrap().place;
        assert_eq!(
            place,
            StripPlace {
                x: -760,
                bottom: 525,
                screen: [-1600, -180, 320, 900]
            }
        );
        assert!(!drag.observe([-1100., 218., 760., 132.], 1.5));
        assert_eq!(drag.take(), None);
        let anchor = saved(place, &displays).unwrap();
        assert_eq!(anchor.target, DisplayTarget::Id(DisplayId::from_raw(2)));
        assert_eq!(
            anchor.position((920., 136.)),
            OverlayPlacement::Edge {
                edge: ScreenEdge::Bottom,
                align: Align::Start,
                inset: 100.,
                margin: 250.,
            }
        );
        // Higher than what is over it, it goes as far down as it has to, and
        // back when it is lower again.
        let margin = |high: f32| match anchor.position((920., high)) {
            OverlayPlacement::Edge { margin, .. } => margin,
            other => panic!("{other:?}"),
        };
        assert_eq!((margin(470.), margin(600.)), (250., 120.));
        assert_eq!(margin(136.), 250.);
        assert!(saved(place, &displays[1..]).is_none());
        let mut changed = displays;
        changed[0].size.1 -= 40;
        assert!(saved(place, &changed).is_none());
    }

    proptest::proptest! {
        #[test]
        fn saved_strip_is_clamped_inside_its_screen_without_losing_the_anchor(
            x in -1600i32..320, bottom in -179i32..=900, width in proptest::sample::select(vec![320i32, 464, 760, 920])
        ) {
            let displays = displays();
            let place = StripPlace { x, bottom, screen: [-1600, -180, 320, 900] };
            let anchor = saved(place, &displays).unwrap();
            let OverlayPlacement::Edge { inset, margin, .. } = anchor.position((width as f32, 100.)) else { panic!() };
            let left = -1600 + (inset * 1.5).round() as i32;
            let base = 900 - (margin * 1.5).round() as i32;
            assert!((-1600..=320 - width * 3 / 2).contains(&left));
            assert!((-30..=900).contains(&base));
            if (-1600 + width * 3 / 4..=320 - width * 3 / 4).contains(&x) {
                assert_eq!(left + width * 3 / 4, x);
            }
            if bottom >= -30 {
                assert_eq!(base, bottom);
            }
            assert_eq!(anchor.place, place);
        }
    }
}
