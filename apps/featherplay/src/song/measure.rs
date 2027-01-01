//! Where the cover, its title and the words stand in a window.
use featherplay_store::LyricsSize;

use crate::lyrics::page::Place;
use crate::ui::size::Class;

/// What the page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Look {
    #[default]
    Cover,
    /// The cover with the words beside it.
    Both,
    /// The words alone.
    Alone,
}

/// What the measures depend on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Room {
    pub window: [f32; 2],
    pub look: Look,
    pub letters: LyricsSize,
    pub full: bool,
    /// Height reserved for the timing controls above the bar.
    pub timing: f32,
    /// Up next is out as a card.
    pub card: bool,
}

impl Room {
    fn letters_and_cover(self, free: f32, small: bool, step: f32) -> (f32, f32) {
        let Self {
            window: [w, _],
            full,
            card,
            ..
        } = self;
        let three = card && Class::of(w) == Class::ExtraWide;
        let word = if small {
            29.
        } else {
            let ideal = along(w, &[[800., 28.], [1100., 37.], [1620., 49.], [2560., 71.]]);
            let size = (ideal * if full { 1.075 } else { 1. })
                .min(free * 0.068)
                .max(23.);
            if three { size.min(w * 0.0227) } else { size }
        };
        let word = (word * step).round();
        let mut cover = along(w, &COVER) * if full { 1.08 } else { 1. };
        if three {
            // The cover gives way, so Up next never takes the words' place here.
            let left = crate::stage::next_at(w) - 2. * 40. - 48. - word * 13. - 45.;
            cover = cover.min(0.30 * w).min(left.floor());
        }
        cover = cover.min(free * 0.74).round();
        (word, cover)
    }

    fn bottom(self, foot: f32) -> f32 {
        let bottom = self.window[1] - foot;
        if self.look == Look::Both && self.timing > 0. {
            bottom - 10. - self.timing
        } else {
            bottom
        }
    }

    fn strip(self, subject: f32, across: f32, foot: f32) -> [f32; 3] {
        let play = crate::controls::play_middle(self.window[0]);
        // Up next can leave too little room even for a wrapped strip.
        let middle = if self.card && across - play < 128. {
            across / 2.
        } else if self.timing == 0. {
            subject
        } else {
            play
        };
        let half = middle.min(across - middle) - EDGE;
        [middle, foot - 10., 2. * half]
    }
}

/// The window's own row at the top, with the way back and the tools.
pub(crate) const TOP: f32 = 52.;
/// Space kept between groups and the window's edges.
const EDGE: f32 = 12.;
/// Free at both sides of the words at the least, for a halo and a focus ring.
const SIDE: f32 = 40.;
/// The buttons under the title, with the gap above them.
pub(crate) const BUTTONS: f32 = 44.;
pub(crate) const ABOVE: f32 = 14.;
/// Where the words begin and end where no cover stands beside them.
const CLEAR: [f32; 2] = [52., 92.];

/// Cover, gap and margins interpolate independently so the column still
/// has room for a phrase on a tall, narrow screen.
const COVER: [[f32; 2]; 4] = [[800., 230.], [1100., 357.], [1620., 582.], [2560., 866.]];
const GAP: [[f32; 2]; 4] = [[800., 40.], [1100., 64.], [1620., 113.], [2560., 150.]];

/// Straight lines between the widths that are named.
fn along(w: f32, points: &[[f32; 2]]) -> f32 {
    let next = points.iter().position(|p| w <= p[0]);
    let next = next.unwrap_or(points.len() - 1).max(1);
    let ([a, from], [b, to]) = (points[next - 1], points[next]);
    from + (to - from) * ((w - a) / (b - a)).clamp(0., 1.)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Measures {
    /// Its left, its top and its side, which is nothing where it is left out.
    pub cover: [f32; 3],
    /// Left, top and width.
    pub title: [f32; 3],
    pub words: Place,
    /// The strip that times the words: its middle, its foot, and the most it
    /// may take. With no words it stands on the cover.
    pub strip: [f32; 3],
    /// The card stands where the words would.
    pub hidden: bool,
    /// The cover is small, with its title beside it.
    pub small: bool,
    /// One row for the title.
    pub low: bool,
    /// The title is set larger, and in the largest windows all of it.
    pub large: bool,
    pub huge: bool,
    /// The buttons stand under the title, not beside Back.
    pub below: bool,
}

impl Measures {
    pub(crate) fn new(room: Room) -> Self {
        let Room {
            window: [w, h],
            look,
            letters,
            full,
            card,
            ..
        } = room;
        let class = Class::of(w);
        let small = class == Class::Narrow;
        let foot = class.foot();
        let free = h - foot - TOP;
        let low = free < 420. && !small;
        let pad = match class {
            Class::Narrow => 20.,
            Class::Medium => 32.,
            _ => 40.,
        };
        let grow = ((w - 1568.) / 992.).clamp(0., 1.) * ((free - 780.) / 300.).clamp(0., 1.);
        let step = match letters {
            LyricsSize::Small => [0.88, 0.88],
            LyricsSize::Medium => [1., 1.],
            LyricsSize::Large => [1.16, 1.12],
        };
        let bottom = room.bottom(foot);
        let (word, mut cover) = room.letters_and_cover(free, small, step[0]);
        let large = !low && !small && cover >= 370.;
        let huge = grow > 0.5;
        // The title with one line of its name, and what a second one adds.
        let (info, second) = match (low, large, huge) {
            (true, ..) => (100., 0.),
            (_, false, false) => (102., 28.),
            (_, large, huge) => {
                let (large, huge) = (f32::from(large), f32::from(huge));
                (102. + 6. * large + 6. * huge, 28. + 5. * large)
            }
        };
        cover = if small {
            68.
        } else {
            let least = if bottom < h - foot { 68. } else { 88. };
            let reserve = if !low && look == Look::Both {
                BUTTONS + EDGE + second + 4.
            } else {
                0.
            };
            cover.min(bottom - TOP - info - 12. - reserve).max(least)
        };
        // In a low window the name can be wider than the cover. Measure
        // the gap to the lyrics from the wider of the two.
        let column = cover.max(200.);
        let mut gap = if small { 0. } else { along(w, &GAP).round() };
        // The card stands beside the words where all three fit, else in
        // their place.
        let card = card && !small;
        let card_x = crate::stage::next_at(w);
        let beside = card_x >= 2. * pad + column + 48. + word * 13. + 45.;
        let third = beside && card;
        let end = if third {
            card_x - 45.
        } else {
            w - along(w, &[[800., 32.], [1100., 45.], [2560., 126.]])
        };
        let margin = if third {
            gap = gap.min(w * 0.043).round();
            (w * 0.045).round()
        } else {
            along(
                w,
                &[[800., 32.], [1100., 66.], [1620., 132.], [2560., 216.]],
            ) * if full { 0.82 } else { 1. }
        };
        let mut x = margin.min(end - column - gap - word * 12.).max(pad).round();
        let wide = (end - x - column - gap).max(1.);
        let mut y = (TOP + ((bottom - TOP - cover - info) / 2.).max(4.)).round();
        if look == Look::Both && !small && !low {
            // Cover, name and buttons are one group. It stands in the middle
            // between the window's top and the bar. A second line of the name
            // grows down and moves nothing.
            let group = cover + info + BUTTONS + EDGE;
            let most = bottom - group - EDGE - second;
            let middle = (h - foot - group) / 2. + if third { 0. } else { 18. };
            y = middle.min(most).max(TOP + 4.).round();
        }
        let words_x = x + column + gap;
        let mut hold = (y + cover * if third { 0.46 } else { 0.495 })
            / (h - foot + if full { 40. } else { 0. });
        if low {
            hold = 0.46;
        }
        if !beside && card {
            // The words are away: the album takes the middle of what is left.
            x = ((card_x - cover) / 2.).round();
        }
        let mut words = [words_x, 0., wide, word];
        let mut title = [x, y + cover + 20., column];
        if small {
            (x, y) = (20., TOP);
            title = [104., 60., w - 124.];
            words = [20., 128., w - 40., word];
            hold = ((h - 600.) * 0.0005 + 0.256).clamp(0.256, 0.34);
        }
        // What the card leaves free.
        let across = if card { card_x } else { w };
        match look {
            Look::Both => {}
            Look::Cover => {
                let most = if small {
                    w - 96.
                } else {
                    (w * 0.6).min((free * 0.75).max(440.))
                };
                // The buttons are in the header in a narrow or low window.
                // Allow a second line for a long name without moving the cover.
                let tools = if small || low { 0. } else { ABOVE + BUTTONS };
                let group = info + tools;
                cover = most
                    .min(across - 64.)
                    .min(free - group - second - EDGE - 4.)
                    .max(96.)
                    .round();
                x = ((across - cover) / 2.).round();
                let top = if small || low { TOP } else { 0. };
                let left = h - foot - cover - group;
                y = ((top + left) / 2.)
                    .min(left - second - EDGE)
                    .max(TOP + 4.)
                    .round();
                let wide = if small { w - x - 20. } else { cover.max(200.) };
                title = [x, y + cover + 20., wide];
            }
            Look::Alone => {
                let least = if small { 30. } else { 34. };
                let big = (free * 0.078).min(across * 0.037).clamp(least, 84.);
                let big = (big * step[1]).round();
                let wide = (big * 19.).min(across - 2. * pad);
                words = [((across - wide) / 2.).round(), TOP, wide, big];
                hold = 0.39;
            }
        }
        // The title as it is drawn, up to where the buttons begin.
        let text = info - 20.;
        let below = look != Look::Alone
            && !small
            && !low
            && title[1] + text + ABOVE + BUTTONS <= bottom - EDGE;
        let [words_x, words_y, wide, size] = words;
        // As much as the halo needs, or it would be cut flat.
        let side = SIDE.max(size * 1.5).min(words_x);
        let tall = h - foot - words_y + if full { 40. } else { 0. };
        let hidden = look == Look::Cover || card && !beside && look != Look::Alone;
        let strip = if look == Look::Cover {
            room.strip(x + cover / 2., across, y + cover)
        } else {
            room.strip(words_x + wide / 2., across, h - foot)
        };
        Self {
            cover: [x, y, cover],
            title,
            words: Place {
                window: room.window,
                x: words_x - side,
                y: words_y,
                w: wide + 2. * side,
                h: tall,
                pads: [side; 2],
                size,
                hold,
                row: false,
                ends: if small || look == Look::Alone {
                    [CLEAR[0], tall - CLEAR[1]]
                } else {
                    [y, y + cover]
                },
                dock: [
                    (words_y + 10.).max(if full { 24. } else { TOP }),
                    h - foot - 12. - 44.,
                ],
                blur: match look {
                    // Smaller letters take less to be as soft.
                    _ if w < 1040. => [1., 2.],
                    Look::Alone => [1.8, 3.4],
                    _ => [1.5, 2.8],
                },
                middle: look == Look::Alone,
                pair: (look == Look::Alone && full).then_some(h - foot - 16. - words_y),
            },
            strip,
            hidden,
            small: small && look != Look::Cover,
            low,
            large,
            huge,
            below,
        }
    }
}
