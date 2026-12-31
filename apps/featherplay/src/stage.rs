//! Up next, which is a panel beside the library and a card over the song.
//! `scene` decides when it is there and how far on its way.

use rune::{Cx, El, Tx, col, el};

use crate::scene::{At, Frame, PANEL};
use crate::ui::parts::opening::{Parts, Surface, between};
use crate::ui::size::{Class, FADE};
use crate::{State, chrome, controls, queue};

/// The corners of Up next as a card.
const RADIUS: f32 = 20.;

/// The most a card of Up next is high.
const CARD_MOST: f32 = 880.;
/// How wide it is over a page of medium width.
const CARD: f32 = 360.;
/// How far the panel's tabs are from the window's edge, and the card's from its
/// own.
const PANEL_PAD: f32 = 14.;
const CARD_PAD: f32 = 8.;
/// From this width on there is room for names. A row comes out of nothing over
/// this much below the upper edge.
const NAMES: f32 = 236.;
const HEAD: f32 = 26.;
/// A card runs out this far above its foot.
const CARD_FADE: f32 = 20.;

/// Where Up next can be: its box, then the left and the top of what is in it.
#[derive(Clone, Copy)]
struct Shapes {
    /// The round button it opens out of.
    button: [f32; 4],
    /// At the window's right edge. Only the upper left corner is in view.
    panel: ([f32; 4], [f32; 2]),
    /// Over the song, and over everything in a narrower window.
    card: ([f32; 4], [f32; 2]),
}

impl Shapes {
    fn new(s: &State, (w, h): (f32, f32), class: Class) -> Self {
        let own_bar = !s.settings.system_title_bar;
        let (cx, cy) = controls::queue_middle((w, h));
        let [_, bar_y, bar_w, _] = controls::outer((w, h));
        let gap = class.bar_gap();
        let wide = match class {
            Class::Narrow => bar_w,
            Class::Medium => CARD,
            _ => PANEL,
        };
        let foot = bar_y - 8.;
        let least = if own_bar || class == Class::Narrow {
            class.top()
        } else {
            gap
        };
        // The panel and the card beside a page hold the list at one height, so
        // it goes neither up nor down between them.
        let top = if class <= Class::Medium {
            least.max(foot - CARD_MOST)
        } else {
            least
        };
        let left = next_at(w);
        let tabs = CARD_PAD + if own_bar { chrome::HEIGHT } else { gap };
        // Hide the horizontal stroke but keep the curve above the tabs.
        let above = 1.;
        let out = RADIUS + 1.;
        Self {
            button: [cx - 18., cy - 18., 36., 36.],
            panel: (
                [w - PANEL, -above, PANEL + out, h + above + out],
                [w - PANEL + PANEL_PAD, tabs],
            ),
            card: (
                [left, top, wide, foot - top],
                [left + CARD_PAD, top + CARD_PAD],
            ),
        }
    }
}

/// The left edge of the card.
pub(crate) fn next_at(w: f32) -> f32 {
    match Class::of(w) {
        Class::Narrow => controls::outer((w, 0.))[0],
        Class::Medium => w - Class::Medium.bar_gap() - CARD,
        class => w - class.bar_gap() - PANEL,
    }
}

/// Music pages fill the sheet from its normal inset. Shorter lists leave
/// their spare room on the right, where the wheel still turns the list.
pub(crate) struct Column {
    pub width: f32,
    /// What a detail page can count on beside an open panel.
    pub beside: f32,
    motion: crate::shell::ShelfMotion,
    pub extra: f32,
    retreat: f32,
    margins: bool,
}

impl Column {
    pub(crate) fn new(
        room: f32,
        frame: &Frame,
        retreat: f32,
        motion: crate::shell::ShelfMotion,
    ) -> Self {
        Self {
            width: room,
            beside: room + frame.push() - PANEL,
            motion,
            extra: 0.,
            retreat,
            margins: false,
        }
    }

    pub(crate) fn shelves(
        &mut self,
        s: &State,
        width: f32,
        left: f32,
        right: f32,
    ) -> crate::ui::parts::list::ShelfEdges {
        let edges = self.motion.edges(s, width, left, right);
        self.extra = edges.extra;
        edges
    }

    /// The space beside a shorter column should still scroll its list.
    pub(crate) fn fit(&mut self, limit: f32) -> f32 {
        self.margins |= self.width > limit;
        self.width.min(limit)
    }
}

/// The panel moves the page only when the sidebar has to retreat.
pub(crate) fn beside(s: &State, f: &Frame, column: Column, page: El) -> El {
    // Let the blank margins turn the same list as the column. The handler
    // glides wheel notches, while Rune routes continuous trackpad movement.
    let page = if column.margins {
        let list = crate::scene::list(s);
        crate::wheel::over(page.wheel_scrolls(list.clone()), list)
    } else {
        page
    };
    slide(s, f, column.retreat, page)
}

pub(crate) fn slide(s: &State, f: &Frame, distance: f32, page: El) -> El {
    let (moving, end) = if f.layout.class == Class::Medium {
        (f.next().moving(), f.end().next[0])
    } else {
        (f.side().moving() && f.clear() == f.push(), f.end().side)
    };
    if distance == 0. || !moving {
        return page;
    }
    let offset = s
        .queue
        .page
        .live(&s.scene.page_slide(), move |at| [distance * (end - at), 0.]);
    page.live_offset(&offset)
}

/// The page in a narrow window, where the card is as wide as the bar: it ends
/// at the card's upper edge, and is gone where its corners end. `top` is where
/// the page begins.
pub(crate) fn page_ends(s: &State, f: &Frame, top: f32, page: El) -> El {
    let next = f.next();
    if f.layout.class != Class::Narrow || !next.open() && !next.moving() {
        return page;
    }
    let (_, h) = f.size;
    let [_, edge, ..] = Shapes::new(s, f.size, Class::Narrow).card.0;
    let least = ((edge + RADIUS - top) / (h - top)).clamp(0., 1.);
    let left = f.follow(move |at| 1. - (1. - least) * at.next[0].clamp(0., 1.));
    page.origin(0.5, 0.)
        .live_h_frac(&left)
        .clip_fade(0., 0., 0., RADIUS)
}

/// Up next: a panel beside the library, a card over the song and in a narrower
/// window. It is one surface, so it goes from one to the other, and into its
/// button, from wherever it is.
pub(crate) fn next(s: &State, cx: &mut Cx<State>, f: &Frame) -> Option<El> {
    let next = f.next();
    if !next.open() && !next.moving() {
        return None;
    }
    let (w, h) = f.size;
    let layout = f.layout;
    let shapes = Shapes::new(s, f.size, layout.class);
    let compact = layout.compact;
    // The song holds still while it dissolves. Lay out the returning
    // lyrics for the panel straight away so its reading line stays put.
    let panel = layout.reduced && !s.page.is_stage() && crate::lyrics::on_side(s);
    let turn = move |at: &At| match (compact, panel) {
        (true, _) => 1.,
        (_, true) => 0.,
        _ => at.rise,
    };
    let end = turn(&f.end());
    let rect = move |at: &At| {
        let shape = between(shapes.panel.0, shapes.card.0, turn(at));
        between(shapes.button, shape, at.next[0])
    };
    // It is laid out for where it is going. Its words keep their places.
    let (rest, room) = if end == 1. {
        let ([_, top, wide, high], rest) = shapes.card;
        let room = queue::Room {
            width: wide - 2. * CARD_PAD,
            margin: CARD_PAD,
            height: top + high - rest[1],
            end: 12.,
            fade: CARD_FADE,
        };
        (rest, room)
    } else {
        let rest = shapes.panel.1;
        let (page, over) = (layout.class.page_end(), layout.class.foot() + 8.);
        let room = queue::Room {
            width: PANEL - 2. * PANEL_PAD,
            margin: PANEL_PAD,
            height: h - page - rest[1],
            end: over - page,
            fade: FADE,
        };
        (rest, room)
    };
    // A row is wider in the card. Its end is where the surface has it.
    let slide = queue::ends(s);
    let wider = shapes.card.0[2] - 2. * CARD_PAD - (PANEL - 2. * PANEL_PAD);
    let parts: Parts = queue::parts(s).clone();
    // What it holds rides with its left edge, and never up or down.
    let place = move |at: &At| -> [f32; 2] {
        let (from, to, k) = (shapes.panel, shapes.card, turn(at));
        let ([left, _, now, _], [whole_left, _, whole, _]) = (rect(at), between(from.0, to.0, k));
        slide.set([wider * (k - end), 0.]);
        parts.fit(now, whole, NAMES);
        let [x, y] = std::array::from_fn(|i| from.1[i] + (to.1[i] - from.1[i]) * k);
        [x + left - whole_left, y]
    };
    let list = queue::view(s, cx, room).size(room.width, room.height);
    let mut inside = col().size(room.width, room.height).child(list);
    if end == 0. && !s.settings.system_title_bar {
        // The window is dragged by its whole upper edge.
        inside = inside.child(
            el().key("queue-handle")
                .absolute(-PANEL_PAD, -rest[1])
                .size(PANEL, chrome::HEIGHT)
                .window_drag(),
        );
    }
    let card = s.look.pop();
    let depth = if compact { card } else { s.look.side_panel() };
    let ground = col()
        .key("queue-ground")
        .hit()
        .on_press(|_: &mut State, tx: &mut Tx| tx.live_only());
    let mut ground = depth.paint(ground);
    // Keep the contact and the direction fixed throughout the lift.
    // Compact windows only ever show the card.
    if !compact && let (Some(panel), Some(card)) = (depth.shadows[0], card.shadows[0]) {
        ground = ground.live_shadow(&f.follow(move |at| panel.color.mix(card.color, turn(at))));
    }
    let (followers, now) = f.moves();
    let surface = Surface {
        followers,
        now,
        window: (w, h),
        corner: RADIUS,
        size: |at: &At| at.next[0],
        ink: |at: &At| at.next[1],
        rect,
        place,
        rest,
        soft: [HEAD, 0.],
    }
    .view(crate::frosted::Surface::Panel.apply(s, ground), inside)
    .key("queue-panel")
    .role("group")
    .label(s.tr("Up next"));
    let mut layer = col().key("queue-overlay").absolute(0., 0.).size(w, h);
    if compact {
        // A press beside it closes it.
        layer = layer.child(
            el().key("queue-beside")
                .absolute(0., 0.)
                .size(w, h)
                .hit()
                .on_press(State::toggle_queue)
                .on_wheel(|_: &mut State, _, _| true),
        );
    }
    Some(layer.child(surface))
}

/// How far the edges and sides of Up next travel: out of its button, and from
/// the panel to the card.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn ways(s: &State, size: (f32, f32), class: Class) -> [[f32; 4]; 2] {
    let shapes = Shapes::new(s, size, class);
    let ([panel, card], button) = ([shapes.panel.0, shapes.card.0], shapes.button);
    let far = |a: [f32; 4], b: [f32; 4]| std::array::from_fn(|i| (a[i] - b[i]).abs());
    let (out, over) = (far(panel, button), far(card, button));
    if class <= Class::Medium {
        return [over, [0.; 4]];
    }
    [
        std::array::from_fn(|i| f32::max(out[i], over[i])),
        far(panel, card),
    ]
}

#[cfg(all(test, feature = "probe"))]
mod tests;

#[cfg(all(test, feature = "probe"))]
#[test]
fn up_next_goes_from_panel_to_card_and_back_with_its_words() {
    for height in [1000., 1440.] {
        goes_and_comes_back(height);
    }
}

#[cfg(all(test, feature = "probe"))]
fn goes_and_comes_back(height: f32) {
    use rune::{Env, Key, KeyEvent, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("queue", true).unwrap();
    state.settings.nowplaying_side_open = true;
    state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = crate::shell::app(state).headless_runtime((1600., height), Env::new(true, 1.));
    rt.frame(0.);
    let mut previous = rt.presented("upcoming-0").unwrap().0;
    for entering in [true, false] {
        if entering {
            rt.click("bar-cover");
        } else {
            let escape = KeyEvent::from(Key::Escape);
            rt.key(escape.clone());
            rt.key_up(escape);
            rt.frame(0.);
        }
        let mut moved = 0;
        let mut resized = 0;
        for i in 1..=150 {
            rt.frame(1. / 240.);
            let row = rt.presented("upcoming-0").unwrap().0;
            if previous[0] != row[0] {
                moved += 1;
            }
            assert_eq!(previous[1], row[1], "the list goes up or down");
            resized += u8::from(previous[2] != row[2]);
            previous = row;
            let ([x, _, _, _], _) = rt.presented("queue-ground").unwrap();
            // The panel's own line, and 12 clear of the edge as a card.
            assert!((1188. ..=1200.).contains(&x));
            if i == 6 {
                assert!(
                    rt.find("home").is_some(),
                    "rail must outlive the start of the fade"
                );
                let out = rt.state.scene.rise().value();
                assert!(out > 0. && out < 1.);
            }
            if !entering && i > 147 {
                assert!(rt.find("now-stage").is_none());
            }
        }
        assert!(
            moved > 5 && resized == 1,
            "it jumped, or a row grew on its way"
        );
        // Its words ride with its left edge.
        let ([x, y, ..], _) = rt.presented("queue-ground").unwrap();
        let ([row, ..], _) = rt.presented("upcoming-0").unwrap();
        assert_eq!(
            (x, y > 0., row),
            if entering {
                (1188., true, 1196.)
            } else {
                (1200., false, 1214.)
            }
        );
    }
    assert_eq!(rt.state.page, crate::Page::Home);
}
