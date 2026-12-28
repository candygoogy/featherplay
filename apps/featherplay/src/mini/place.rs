//! How large the window is and where it hangs, on the screen that it is on. Its
//! edge there is chosen when it opens or is dropped, and stays while the words
//! open away from it and close again.

use featherplay_store::{MiniCorner, MiniPlace};
use rune::{Align, Display, DisplayTarget, OverlayPlacement, ScreenEdge};

use super::{DECK, GAP, fits};

/// More than this is a move, not a rounding.
const MOVED: f32 = 1.5;
/// Let go within this of its usual corner, it goes back there.
const CATCHES: f32 = 24.;
/// A tray icon is no further than this from an edge, or from a panel there.
const PANEL: f32 = 64.;

/// What is free around the window: left, top, right and bottom.
pub(super) type Gaps = [f32; 4];

/// The screen that a point is on.
pub(super) fn under((x, y): (i32, i32), displays: &[Display]) -> Option<&Display> {
    let within =
        |at: i32, from: i32, long: u32| (from..from.saturating_add_unsigned(long)).contains(&at);
    displays
        .iter()
        .find(|d| within(x, d.position.0, d.size.0) && within(y, d.position.1, d.size.1))
}

fn bounds(d: &Display) -> [i64; 4] {
    let (x, y) = d.position;
    let (width, height) = d.size;
    [x.into(), y.into(), width.into(), height.into()]
}

/// The screen whose tray icon was pressed here, and the point on it, in points. Wayland
/// counts the desktop in points and everything else in pixels. Some panels send a point
/// that is a little off, or one that they scaled themselves, so the nearest screen has it.
pub(super) fn pressed(
    at: (i32, i32),
    displays: &[Display],
    in_points: bool,
) -> Option<(&Display, [f32; 2])> {
    // Panels that don't know it send this.
    if at == (0, 0) {
        return None;
    }
    let seen = |d: &Display| {
        let unit = if in_points { 1. } else { d.scale as f32 };
        let long = [d.size.0, d.size.1].map(|px| px as f32 / d.scale as f32);
        let on = [at.0 - d.position.0, at.1 - d.position.1].map(|v| v as f32 / unit);
        let off = |i: usize| (-on[i]).max(on[i] - long[i]).max(0.);
        (off(0) + off(1), on, long)
    };
    let nearest = displays
        .iter()
        .min_by(|a, b| seen(a).0.total_cmp(&seen(b).0))?;
    let (_, on, long) = seen(nearest);
    Some((nearest, [0, 1].map(|i| on[i].clamp(0., long[i]))))
}

/// The screen that a place is on. After a new resolution only its name is the same,
/// and after another one was plugged in perhaps only where it lies.
pub(super) fn of<'a>(place: &MiniPlace, displays: &'a [Display]) -> Option<&'a Display> {
    let named = |d: &&Display| d.name.as_ref().is_some_and(|name| *name == place.screen);
    let lies = |d: &&Display| bounds(d) == place.bounds;
    let mut all = displays.iter();
    all.clone()
        .find(|d| named(d) && lies(d))
        .or_else(|| all.clone().find(named))
        .or_else(|| all.find(lies))
}

/// How large a screen is without its taskbar, in points.
pub(super) fn room(display: &Display) -> (f32, f32) {
    let (_, (width, height)) = display.work_area();
    let scale = display.scale as f32;
    (width as f32 / scale, height as f32 / scale)
}

/// What taskbars take from a screen on its four sides, in points.
pub(super) fn taken(display: &Display) -> Gaps {
    let ((left, top), (width, height)) = display.work_area();
    let [x, y, w, h] = bounds(display);
    let (left, top) = (i64::from(left) - x, i64::from(top) - y);
    let (right, bottom) = (w - left - i64::from(width), h - top - i64::from(height));
    [left, top, right, bottom].map(|px| px as f32 / display.scale as f32)
}

/// Rune measures from the whole screen anywhere but on Windows.
pub(super) fn on_bounds(place: OverlayPlacement, taken: Gaps) -> OverlayPlacement {
    let [left, top, right, bottom] = taken;
    match place {
        OverlayPlacement::Edge {
            edge,
            margin,
            align,
            inset,
        } => OverlayPlacement::Edge {
            edge,
            margin: margin + if edge == ScreenEdge::Top { top } else { bottom },
            align,
            inset: inset + if align == Align::Start { left } else { right },
        },
        other => other,
    }
}

/// Which screen a window of this size is on, or else the nearest one, and what
/// is free around it there. The screens' corners are seen from the window's.
pub(super) fn nearest(
    screens: &[[(f32, f32); 2]],
    (width, height): (f32, f32),
) -> Option<(usize, Gaps)> {
    let off = |at: f32, from: f32, to: f32| (from - at).max(at - to).max(0.);
    let far = |[start, end]: &[(f32, f32); 2]| {
        off(width / 2., start.0, end.0) + off(height / 2., start.1, end.1)
    };
    let all = screens.iter().enumerate();
    let (i, [start, end]) = all.min_by(|(_, a), (_, b)| far(a).total_cmp(&far(b)))?;
    Some((i, [-start.0, -start.1, end.0 - width, end.1 - height]))
}

/// The place by the icon that was last pressed, and the screen it was on. It counts there,
/// or where nobody knows which screen it will be.
pub(super) fn by_icon(
    icon: Option<&(DisplayTarget, Hang)>,
    screen: Option<&DisplayTarget>,
) -> Option<Hang> {
    let (on, hang) = icon?;
    screen.is_none_or(|screen| screen == on).then_some(*hang)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hang {
    /// At the top edge, so that the words open under the player.
    pub top: bool,
    align: Align,
    /// How far from that edge and from that side it was put, and how far it is,
    /// which can be less while it is larger.
    put: [f32; 2],
    is: [f32; 2],
    /// It was dropped while the words were open. The next time they open, the
    /// nearest edge is another.
    again: bool,
}

impl Hang {
    /// By the clock, wherever the taskbar is.
    pub(super) fn new(taskbar: ScreenEdge) -> Self {
        Self::on(taskbar == ScreenEdge::Top, taskbar == ScreenEdge::Left)
    }

    fn on(top: bool, left: bool) -> Self {
        Self {
            top,
            align: if left { Align::Start } else { Align::End },
            put: [GAP; 2],
            is: [GAP; 2],
            again: false,
        }
    }

    /// In the corner that was chosen, if one was.
    pub(super) fn corner(corner: MiniCorner) -> Option<Self> {
        match corner {
            MiniCorner::Tray => None,
            MiniCorner::TopLeft => Some(Self::on(true, true)),
            MiniCorner::TopRight => Some(Self::on(true, false)),
            MiniCorner::BottomLeft => Some(Self::on(false, true)),
            MiniCorner::BottomRight => Some(Self::on(false, false)),
        }
    }

    /// By the panel that a screen has. The tray is in the one on top where there are
    /// two, and a dock at a side has none.
    pub(super) fn panel([left, top, right, bottom]: Gaps) -> Option<Self> {
        let sides = [
            (top, ScreenEdge::Top),
            (bottom, ScreenEdge::Bottom),
            (left, ScreenEdge::Left),
            (right, ScreenEdge::Right),
        ];
        let (_, side) = sides.into_iter().find(|(taken, _)| *taken >= 1.)?;
        Some(Self::new(side))
    }

    /// Next to the icon that was pressed at this point of a screen with this much room
    /// between its panels, for a window of this size: over or under it, or beside it
    /// where its panel is at a side. In the middle of the screen there is no icon.
    pub(super) fn by(
        at: [f32; 2],
        taken: Gaps,
        room: (f32, f32),
        size: (f32, f32),
    ) -> Option<Self> {
        let [x, y] = [at[0] - taken[0], at[1] - taken[1]];
        let (top, left) = (y < room.1 / 2., x < room.0 / 2.);
        let side = if left { x } else { room.0 - x };
        let deep = if top { y } else { room.1 - y };
        if side.min(deep) > PANEL {
            return None;
        }
        let mut hang = Self::on(top, left);
        // Its middle is at the icon, along the panel.
        let (along, far, long) = if side > deep {
            (1, side, size.0)
        } else {
            (0, deep, size.1)
        };
        hang.put[along] = (far - long / 2.).max(GAP).round();
        hang.is = hang.put;
        Some(hang)
    }

    /// Where it was put before, in a window of this zoom now. With words that open
    /// for the first time since, the nearest edge can be another.
    pub(super) fn back(place: &MiniPlace, zoom: f32) -> Self {
        let mut put = place.gaps;
        if place.top && place.high == 202. {
            // Only the old 202-point player needs this migration. Switching
            // between the two current sizes keeps the chosen corner instead.
            put[0] = (put[0] - (DECK - place.high) * zoom).max(0.);
        }
        Self {
            top: place.top,
            align: if place.left { Align::Start } else { Align::End },
            put,
            is: put,
            again: true,
        }
    }

    /// What is kept of it, on this screen.
    pub(super) fn kept(&self, display: &Display, high: f32) -> MiniPlace {
        MiniPlace {
            top: self.top,
            left: self.align == Align::Start,
            gaps: self.put.map(|gap| (gap * 10.).round() / 10.),
            high,
            screen: display.name.clone().unwrap_or_default(),
            bounds: bounds(display),
        }
    }

    /// Whether it is anywhere else than it `usual`ly is.
    pub(super) fn away(&self, usual: Self) -> bool {
        (self.top, self.align, self.put) != (usual.top, usual.align, usual.put)
    }

    /// It was let go here. Whether that is its `usual` corner, where it goes back to.
    /// With words that open the other way there, Play keeps its place until they close.
    pub(super) fn let_go(&mut self, usual: Self, gaps: Gaps, shut: bool) -> bool {
        // Beyond an edge that it hangs on it goes back as well.
        let near =
            |(gap, put): (f32, f32)| gap - put <= CATCHES && (put <= GAP || put - gap <= CATCHES);
        let caught = usual.far(gaps).into_iter().zip(usual.put).all(near);
        if caught && (shut || self.top == usual.top) {
            *self = usual;
        }
        caught
    }

    /// How far it is from its edge and from its side.
    fn far(&self, [left, top, right, bottom]: Gaps) -> [f32; 2] {
        let side = if self.align == Align::Start {
            left
        } else {
            right
        };
        [if self.top { top } else { bottom }, side]
    }

    /// Whether it was carried since it was last placed.
    fn moved(&self, gaps: Gaps) -> bool {
        let far = self.far(gaps).into_iter().zip(self.is);
        far.into_iter().any(|(now, is)| (now - is).abs() > MOVED)
    }

    /// Take in where it is now. `shut` while the words are, until they open.
    /// Whether it was carried there.
    pub(super) fn find(&mut self, gaps: Gaps, shut: bool) -> bool {
        let moved = self.moved(gaps);
        let [left, top, right, bottom] = gaps.map(|gap| gap.max(0.));
        if moved {
            (self.align, self.put[1]) = if left < right {
                (Align::Start, left)
            } else {
                (Align::End, right)
            };
        }
        if shut && (moved || self.again) {
            self.top = top < bottom;
            self.again = false;
        } else if moved {
            // Play stays under the pointer while they close.
            self.again = true;
        } else {
            return false;
        }
        self.put[0] = if self.top { top } else { bottom };
        moved
    }

    /// The zoom and the place of a window of this size on a screen with this much
    /// room. All of it is on the screen, and as near to where it was put as it can.
    pub(super) fn fit(
        &mut self,
        room: (f32, f32),
        zoom: f32,
        size: (f32, f32),
    ) -> (f32, OverlayPlacement) {
        let zoom = fits(room, zoom, size);
        let near = |put: f32, room: f32, size: f32| put.min(room - size * zoom - GAP).max(0.);
        self.is = [
            near(self.put[0], room.1, size.1),
            near(self.put[1], room.0, size.0),
        ];
        let place = OverlayPlacement::Edge {
            edge: if self.top {
                ScreenEdge::Top
            } else {
                ScreenEdge::Bottom
            },
            align: self.align,
            inset: self.is[1],
            margin: self.is[0],
        };
        (zoom, place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: f32 = super::super::COMPACT.1;
    const LARGE: f32 = super::super::EXPANDED.1;

    /// Where a window lies, as Rune places it: its zoom, and what is free around it.
    fn lies(hang: &mut Hang, room: (f32, f32), zoom: f32, size: (f32, f32)) -> (f32, Gaps) {
        let (zoom, place) = hang.fit(room, zoom, size);
        let OverlayPlacement::Edge {
            edge,
            margin,
            align,
            inset,
        } = place
        else {
            panic!()
        };
        let rest = [
            room.0 - size.0 * zoom - inset,
            room.1 - size.1 * zoom - margin,
        ];
        let (left, right) = if align == Align::Start {
            (inset, rest[0])
        } else {
            (rest[0], inset)
        };
        let (top, bottom) = if edge == ScreenEdge::Top {
            (margin, rest[1])
        } else {
            (rest[1], margin)
        };
        (zoom, [left, top, right, bottom])
    }

    /// The top of a window of this height, and what is free around it.
    fn put(hang: &mut Hang, high: f32, room: f32) -> (f32, Gaps) {
        let (_, gaps) = lies(hang, (1300., room), 1., (super::super::WIDTH, high));
        (gaps[1], gaps)
    }

    fn whole(gaps: Gaps) -> bool {
        gaps.iter().all(|gap| *gap >= 0.)
    }

    #[test]
    fn it_is_as_large_as_its_own_screen_lets_it_be() {
        use super::super::{COMPACT, EXPANDED};
        // The rooms and zooms, and what is left of the zoom without its words
        // and with them.
        for (room, zoom, wants) in [
            ((540., 920.), 1.5, [524. / 384., 524. / 384.]),
            ((720., 920.), 1.5, [1.5, 1.5]),
            ((1920., 1032.), 1.5, [1.5, 1.5]),
            ((1920., 516.), 1.5, [1.5, 500. / EXPANDED.1]),
            ((1920., 360.), 1., [1., 344. / EXPANDED.1]),
        ] {
            let mut hang = Hang::new(ScreenEdge::Bottom);
            for (size, want) in [COMPACT, EXPANDED].into_iter().zip(wants) {
                let (is, gaps) = lies(&mut hang, room, zoom, size);
                assert_eq!((is, whole(gaps)), (want, true), "{size:?} in {room:?}");
            }
        }
        // Pinned in the middle, then made larger, and back.
        let mut hang = Hang::new(ScreenEdge::Bottom);
        hang.find([168., 300., 168., 410.], false);
        let middle = lies(&mut hang, (720., 920.), 1., COMPACT);
        let (zoom, gaps) = lies(&mut hang, (720., 920.), 1.5, COMPACT);
        assert!(zoom == 1.5 && whole(gaps), "{gaps:?}");
        hang.find(gaps, false);
        assert_eq!(lies(&mut hang, (720., 920.), 1., COMPACT), middle);
    }

    #[test]
    fn it_belongs_to_the_screen_that_most_of_it_is_on() {
        let [large, low] = [(0, 1032), (1920, 516)].map(|(x, high)| Display {
            id: None,
            name: None,
            position: (x, 0),
            size: (1920, high),
            scale: 1.,
            primary: x == 0,
        });
        let displays = [low, large];
        let on = |x| under((x, 1031), &displays).map(room);
        assert_eq!((on(1919), on(1920)), (Some((1920., 1032.)), None));
        assert_eq!(under((1920, 515), &displays).map(room), Some((1920., 516.)));
        // Seen from a window with its corner here.
        let from = |x: f32, y: f32| {
            let screens = [(1920., 516.), (0., 1032.)]
                .map(|(at, high)| [(at - x, -y), (at + 1920. - x, high - y)]);
            nearest(&screens, super::super::COMPACT).unwrap()
        };
        assert_eq!(from(1700., 40.).0, 1);
        assert_eq!(
            from(1800., 40.),
            (0, [-120., 40., 1656., 516. - 40. - SMALL])
        );
        // Under both of them it goes back up into the nearer one.
        assert_eq!(from(2500., 700.).0, 0);
        let mut hang = Hang::new(ScreenEdge::Bottom);
        hang.find(from(2500., 700.).1, false);
        assert!(whole(
            lies(&mut hang, (1920., 516.), 1., super::super::COMPACT).1
        ));
    }

    proptest::proptest! {
        #[test]
        fn wherever_it_is_dropped_all_of_it_stays_on_the_screen(
            room in (320f32..4000., 240f32..2200.),
            zoom in proptest::sample::select(vec![0.8f32, 1., 1.25, 1.5]),
            at in (-0.5f32..1.5, -0.5f32..1.5),
            opens in proptest::bool::ANY,
        ) {
            use super::super::{COMPACT, EXPANDED};
            let mut hang = Hang::new(ScreenEdge::Bottom);
            let (is, _) = lies(&mut hang, room, zoom, COMPACT);
            let free = (room.0 - COMPACT.0 * is, room.1 - COMPACT.1 * is);
            let (left, top) = (free.0 * at.0, free.1 * at.1);
            hang.find([left, top, free.0 - left, free.1 - top], opens);
            for size in [COMPACT, EXPANDED, COMPACT] {
                let (is, gaps) = lies(&mut hang, room, zoom, size);
                assert!(gaps.iter().all(|gap| *gap > -0.01), "{gaps:?}");
                let roomy = size.0 * zoom + 16. <= room.0 && size.1 * zoom + 16. <= room.1;
                assert!(is <= zoom && (is > zoom - 0.001 || !roomy), "{is} of {zoom}");
            }
        }
    }

    #[test]
    fn play_comes_back_to_its_place_when_the_words_close() {
        // Dropped so far from the top, on screens of these heights.
        for (y, room, below) in [
            (250., 760., true),
            (150., 520., true),
            (170., 520., false),
            (550., 760., false),
        ] {
            let mut hang = Hang::new(ScreenEdge::Bottom);
            hang.find([700., y, 208., room - y - SMALL], true);
            let (_, gaps) = put(&mut hang, LARGE, room);
            assert_eq!(hang.top, below, "{y} of {room}");
            hang.find(gaps, false);
            assert_eq!(put(&mut hang, SMALL, room).0, y, "{y} of {room}");
        }
        // It hangs by the clock until it is carried.
        let mut hang = Hang::new(ScreenEdge::Bottom);
        for (high, opens) in [(SMALL, true), (LARGE, false), (SMALL, true)] {
            let (top, gaps) = put(&mut hang, high, 1032.);
            assert_eq!(top, 1032. - 8. - high);
            hang.find(gaps, opens);
        }
    }

    #[test]
    fn dropped_with_its_words_it_keeps_its_side_until_they_open_again() {
        let mut hang = Hang::new(ScreenEdge::Bottom);
        put(&mut hang, LARGE, 760.);
        // Near the top now: the player is still under the words.
        hang.find([20., 10., 996., 340.], false);
        let (top, gaps) = put(&mut hang, SMALL, 760.);
        assert_eq!((hang.top, top), (false, 210.));
        hang.find(gaps, true);
        assert_eq!((hang.top, put(&mut hang, LARGE, 760.).0), (true, 210.));
    }

    /// A screen of this name, with its left edge here.
    fn screen(name: &str, x: i32, size: (u32, u32), scale: f64) -> Display {
        Display {
            id: None,
            name: Some(name.into()),
            position: (x, 0),
            size,
            scale,
            primary: x == 0,
        }
    }

    #[test]
    fn a_place_waits_for_its_screen_and_knows_it_again() {
        const FULL: (u32, u32) = (1920, 1080);
        let first = screen("ONE", 0, FULL, 1.);
        let second = screen("TWO", 1920, FULL, 1.);
        let place = Hang::back(&hung([40., 60.]), 1.).kept(&second, DECK);
        let on = |displays: &[Display]| of(&place, displays).cloned();
        assert_eq!(on(&[first.clone(), second.clone()]), Some(second.clone()));
        assert_eq!(on(std::slice::from_ref(&first)), None);
        // Another resolution and scale, another name, and the other one first.
        let large = screen("TWO", 1920, (3840, 2160), 1.5);
        let renamed = screen("THREE", 1920, FULL, 1.);
        let [left, main] = [("ONE", -1920), ("TWO", 0)].map(|(n, x)| screen(n, x, FULL, 1.));
        assert_eq!(on(&[first.clone(), large.clone()]), Some(large));
        assert_eq!(on(&[first, renamed.clone()]), Some(renamed));
        assert_eq!(on(&[left, main.clone()]), Some(main));
    }

    /// A place as it is kept, so far from the top and the left.
    fn hung(gaps: [f32; 2]) -> MiniPlace {
        MiniPlace {
            top: true,
            left: true,
            gaps,
            high: DECK,
            screen: "ONE".into(),
            bounds: [0; 4],
        }
    }

    #[test]
    fn play_opens_where_it_was_left_with_words_or_without() {
        const ROOM: f32 = 1032.;
        let on = screen("ONE", 0, (1300, 1032), 1.);
        // Dropped with its words or without, and where Play was then.
        for (high, top, y) in [
            (SMALL, true, 90.),
            (SMALL, false, 700.),
            (LARGE, false, 40.),
            (LARGE, true, 500.),
        ] {
            let mut hang = Hang::new(if top {
                ScreenEdge::Top
            } else {
                ScreenEdge::Bottom
            });
            hang.find([500., y, 416., ROOM - y - high], high == SMALL);
            let play = |hang: &Hang, y: f32, high: f32| if hang.top { y } else { y + high - SMALL };
            let was = play(&hang, y, high);
            let kept = hang.kept(&on, DECK);
            for opens in [SMALL, LARGE] {
                let mut hang = Hang::back(&kept, 1.);
                for high in [opens, SMALL + LARGE - opens, opens] {
                    let (y, gaps) = put(&mut hang, high, ROOM);
                    assert_eq!(play(&hang, y, high), was, "{high} high, dropped at {y}");
                    assert!(!hang.find(gaps, high == SMALL), "that was no carry");
                }
            }
        }
    }

    #[test]
    fn resizing_from_each_corner_keeps_both_gaps_and_fits_after_a_screen_change() {
        use super::super::Layout;
        for top in [true, false] {
            for left in [true, false] {
                let mut hang = Hang::on(top, left);
                hang.put = [32., 48.];
                let kept = hang.kept(&screen("ONE", 0, (1920, 1024), 1.), 170.);
                let mut hang = Hang::back(&kept, 1.);
                assert_eq!(hang.put, [32., 48.]);
                for words in [false, true] {
                    for zoom in [1., 1.25, 1.5, 2.] {
                        for fraction in [0., 0.5, 1., 0.] {
                            let size = Layout::new(fraction).size(words);
                            for room in [(360., 320.), (1920., 1024.)] {
                                let (_, gaps) = lies(&mut hang, room, zoom, size);
                                assert!(whole(gaps));
                                if room.0 == 1920. {
                                    assert_eq!(hang.far(gaps), [32., 48.]);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Its height has grown since some places were kept, over the controls.
    #[test]
    fn play_opens_where_it_was_left_by_a_lower_window() {
        const WAS: f32 = 202.;
        for (top, zoom) in [(true, 1.), (true, 1.5), (false, 1.), (false, 1.5)] {
            let kept = MiniPlace {
                top,
                high: WAS,
                ..hung([90., 60.])
            };
            // How far its foot was from the top of the screen.
            let foot = if top { 90. + WAS * zoom } else { 1032. - 90. };
            let mut hang = Hang::back(&kept, zoom);
            let (_, [_, y, ..]) = lies(&mut hang, (1920., 1032.), zoom, super::super::COMPACT);
            assert_eq!(y + SMALL * zoom, foot, "top {top}, {zoom}");
        }
        // Too near to the top it is as near as it can be.
        let kept = MiniPlace {
            high: WAS,
            ..hung([3., 60.])
        };
        assert_eq!(Hang::back(&kept, 1.).put, [0., 60.]);
    }

    #[test]
    fn its_usual_corner_catches_it() {
        let usual = Hang::new(ScreenEdge::Bottom);
        // How far from the right and from the bottom.
        for (right, bottom, caught) in [
            (8., 8., true),
            (30., 31., true),
            (-60., -20., true),
            (34., 8., false),
            (8., 34., false),
        ] {
            let mut hang = usual;
            let gaps = [1300. - right, 1000. - bottom, right, bottom];
            hang.find(gaps, true);
            assert_eq!(hang.let_go(usual, gaps, true), caught, "{gaps:?}");
            let away = hang.away(usual);
            assert_eq!((hang == usual, away), (caught, !caught), "{gaps:?}");
        }
        // Its words are under it, so Play is far from the corner until they close.
        let mut hang = Hang::new(ScreenEdge::Top);
        let gaps = [900., 620., 12., 10.];
        hang.find(gaps, false);
        assert!(hang.let_go(usual, gaps, false) && hang.top);
        // Next to an icon far from the side it is caught from both of its own sides.
        let usual = Hang::by([900., 12.], [0., 24., 0., 0.], (1300., 1000.), (384., 210.)).unwrap();
        for (right, caught) in [(208., true), (190., true), (180., false), (236., false)] {
            let gaps = [1300. - 384. - right, 8., right, 700.];
            let mut hang = usual;
            hang.find(gaps, true);
            assert_eq!(hang.let_go(usual, gaps, true), caught, "{right}");
        }
    }

    /// Where the four corners are, over and under panels, and the words with them.
    #[test]
    fn a_chosen_corner_is_clear_of_the_panels() {
        use super::super::{COMPACT, EXPANDED};
        assert_eq!(Hang::corner(MiniCorner::Tray), None);
        // A panel of 32 on top and a dock of 60 at the left.
        let (taken, room) = ([60., 32., 0., 0.], (1860., 1048.));
        for (corner, edge, align, margin, inset) in [
            (MiniCorner::TopLeft, ScreenEdge::Top, Align::Start, 40., 68.),
            (MiniCorner::TopRight, ScreenEdge::Top, Align::End, 40., 8.),
            (
                MiniCorner::BottomLeft,
                ScreenEdge::Bottom,
                Align::Start,
                8.,
                68.,
            ),
            (
                MiniCorner::BottomRight,
                ScreenEdge::Bottom,
                Align::End,
                8.,
                8.,
            ),
        ] {
            let mut hang = Hang::corner(corner).unwrap();
            for size in [COMPACT, EXPANDED, COMPACT] {
                let (zoom, place) = hang.fit(room, 1., size);
                let want = OverlayPlacement::Edge {
                    edge,
                    margin,
                    align,
                    inset,
                };
                assert_eq!((zoom, on_bounds(place, taken)), (1., want), "{corner:?}");
            }
        }
    }

    #[test]
    fn it_opens_on_the_side_that_has_the_panel() {
        let at = |taken| Hang::panel(taken).map(|hang| (hang.top, hang.align));
        assert_eq!(at([0.; 4]), None);
        assert_eq!(at([0., 27., 0., 0.]), Some((true, Align::End)));
        // MATE has one at the top and one at the foot. The tray is in the first.
        assert_eq!(at([0., 28., 0., 28.]), Some((true, Align::End)));
        assert_eq!(at([0., 0., 0., 40.]), Some((false, Align::End)));
        assert_eq!(at([64., 27., 0., 0.]), Some((true, Align::End)));
    }

    #[test]
    fn it_opens_next_to_the_icon_that_was_pressed() {
        // The second screen is sharper, to the left of the first and with a panel on top.
        let first = screen("ONE", 0, (1920, 1080), 1.);
        let mut second = screen("TWO", -2560, (2560, 1440), 2.);
        let panels = |on: &Display| match on.position.0 {
            0 => ([0.; 4], (1920., 1080.)),
            _ => ([0., 30., 0., 0.], (1280., 690.)),
        };
        let displays = [first, second.clone()];
        let open = |at, in_points| {
            let (on, point) = pressed(at, &displays, in_points)?;
            let (taken, room) = panels(on);
            let hang = Hang::by(point, taken, room, (384., 210.))?;
            Some((on.name.clone().unwrap(), hang.top, hang.align, hang.put))
        };
        let is = |name: &str, top, align, inset| Some((name.into(), top, align, [GAP, inset]));
        // Nobody knows it, or the pointer was somewhere else.
        assert_eq!(open((0, 0), false), None);
        assert_eq!(open((960, 400), false), None);
        // At the end of a panel, at its start, and in its middle.
        assert_eq!(open((1890, 1065), false), is("ONE", false, Align::End, 8.));
        assert_eq!(open((20, 1065), false), is("ONE", false, Align::Start, 8.));
        assert_eq!(open((1400, 10), false), is("ONE", true, Align::End, 328.));
        assert_eq!(
            open((-1960, 30), false),
            is("TWO", true, Align::Start, 108.)
        );
        // Panels at the sides, where it is beside the icon as far as the screen goes.
        let is = |top, align, margin| Some(("ONE".into(), top, align, [margin, GAP]));
        assert_eq!(open((12, 900), false), is(false, Align::Start, 75.));
        assert_eq!(open((1905, 300), false), is(true, Align::End, 195.));
        assert_eq!(open((1905, 1000), false), is(false, Align::End, GAP));
        // Wayland's points, where the second one is half as wide.
        second.position = (1920, 0);
        let displays = [displays[0].clone(), second];
        let (on, point) = pressed((3180, 700), &displays, true).unwrap();
        assert_eq!((on.name.as_deref(), point), (Some("TWO"), [1260., 700.]));
        // Beyond every screen it is on the nearest.
        let (on, point) = pressed((4000, 1400), &displays, true).unwrap();
        assert_eq!((on.name.as_deref(), point), (Some("TWO"), [1280., 720.]));
    }

    #[test]
    fn an_icon_says_where_it_opens_on_its_own_screen_alone() {
        let [one, two] = [1, 2].map(|id| DisplayTarget::Id(rune::DisplayId::from_raw(id)));
        let icon = (one.clone(), Hang::new(ScreenEdge::Top));
        assert_eq!(by_icon(Some(&icon), Some(&one)), Some(icon.1));
        assert_eq!(by_icon(Some(&icon), Some(&two)), None);
        assert_eq!(by_icon(Some(&icon), None), Some(icon.1));
        assert_eq!(by_icon(None, Some(&one)), None);
    }

    #[test]
    fn on_another_screen_a_place_is_as_near_as_it_can_be() {
        use super::super::{COMPACT, EXPANDED};
        for gaps in [
            [8., 8.],
            [700., 1100.],
            [f32::NAN, f32::INFINITY],
            [-50., 3.],
        ] {
            for (room, zoom) in [
                ((1280., 680.), 1.5),
                ((540., 920.), 1.),
                ((3840., 2100.), 0.8),
            ] {
                for size in [COMPACT, EXPANDED] {
                    let mut hang = Hang::back(&hung(gaps), zoom);
                    let (_, free) = lies(&mut hang, room, zoom, size);
                    assert!(whole(free), "{gaps:?} in {room:?}: {free:?}");
                }
            }
        }
        // A desktop that measures from the whole screen: its bar at the foot is 40 high.
        let (_, place) = Hang::new(ScreenEdge::Bottom).fit((1300., 700.), 1., COMPACT);
        let OverlayPlacement::Edge { margin, inset, .. } = on_bounds(place, [70., 0., 0., 40.])
        else {
            panic!()
        };
        assert_eq!((margin, inset), (48., 8.));
        assert_eq!(taken(&screen("LEFT", -1920, (1920, 1080), 1.25)), [0.; 4]);
    }
}
