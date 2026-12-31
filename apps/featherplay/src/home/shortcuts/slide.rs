//! Rows that close up, or come back, in a list that is scrolled. At its end the list gets
//! shorter or longer with them, and its place moves along with the rows.
use super::*;
use rune::Tx;
use std::cell::Cell;
use std::rc::Rc;

/// The scroller that a list is in, as it was drawn last.
#[derive(Clone, Copy, Default)]
pub(super) struct Reach {
    pub list: usize,
    pub at: f32,
    pub end: f32,
    /// In a low window the links scroll together with it.
    pub pages: bool,
}

/// Where the rows were before some went or came back.
pub(super) struct Stood {
    list: usize,
    places: Places,
    high: f32,
}

/// Where the list was before and after its rows closed up, for Undo.
#[derive(Clone, Copy)]
struct Way {
    list: usize,
    from: f32,
    to: f32,
}

#[derive(Default)]
pub(super) struct Slide {
    pub reach: Rc<Cell<Reach>>,
    way: Option<Way>,
    /// The curve of the rows, so that what stays in sight stands still.
    swell: motion::Swell,
    /// Where the last two steps led. If it is elsewhere, the listener scrolls as well.
    steps: [f32; 2],
    /// Room under the last row, which keeps the end where it was until the list is there.
    spare: f32,
    back: Option<Way>,
}

impl Slide {
    pub fn spare(&self, list: usize) -> f32 {
        match self.way {
            Some(way) if way.list == list => self.spare,
            _ => 0.,
        }
    }

    #[cfg(all(test, feature = "probe"))]
    pub fn moves(&self) -> bool {
        self.way.is_some()
    }

    /// A frame can poll twice before the list is drawn where the last step led.
    fn leads(&self, at: f32) -> bool {
        self.steps.iter().any(|step| (step - at).abs() <= 1.)
    }

    /// Another removal has a way back of its own.
    pub fn forget(&mut self) {
        self.back = None;
    }
}

impl Shortcuts {
    /// Before some of its rows go or come back. What follows is no other move of them.
    pub(super) fn stands(&mut self, list: usize) -> Stood {
        self.placed.1.clear();
        Stood {
            list,
            places: self.around(list),
            high: self.high(list),
        }
    }

    /// They have gone, or are back. The others go to their places from where they were drawn.
    pub(super) fn settles(&mut self, stood: Stood, back: bool) {
        let Stood { list, places, high } = stood;
        let now = self.around(list);
        if places == now {
            return;
        }
        if !places.is_empty() {
            self.glide.go(&places, &now);
        }
        let reach = self.slide.reach.get();
        if reach.list != list {
            self.slide.way = None;
            return;
        }
        let end = reach.end - self.slide.spare(list) + self.high(list) - high;
        let end = end.max(0.);
        // Undo goes back to where the row was, unless the listener has gone elsewhere.
        let was = self.slide.back.take().filter(|was| {
            let there = match self.slide.way {
                Some(_) => self.slide.leads(reach.at),
                None => (was.to - reach.at).abs() <= 1.,
            };
            back && was.list == list && there
        });
        let to = was.map_or(reach.at, |was| was.from).min(end);
        let way = Way {
            list,
            from: reach.at,
            to,
        };
        self.slide.way = (to != reach.at).then_some(way);
        self.slide.spare = (reach.at - end).max(0.);
        self.slide.swell = motion::Swell::default();
        self.slide.steps = [reach.at; 2];
        if !back {
            self.slide.back = self.slide.way;
        }
    }

    /// Whether the list is still on its way, and whether it has just arrived. Whoever
    /// scrolls meanwhile does so on top of it.
    pub(super) fn slides(&mut self, tx: &mut Tx, travel: bool) -> (bool, bool) {
        let slide = &mut self.slide;
        let Some(way) = slide.way else {
            return (false, false);
        };
        let reach = slide.reach.get();
        slide
            .swell
            .step(true, motion::speed::MOVE, (&*tx).into(), travel);
        if reach.list == way.list {
            let at = way.from + (way.to - way.from) * slide.swell.value();
            let by = at - slide.steps[1];
            let (list, arrives) = (sidebar::scroller(reach), !slide.swell.moving());
            // The end comes closer, and nobody gets past it.
            let past = slide.spare > 0. && reach.at + by > at + 1.;
            if past || arrives && slide.leads(reach.at) {
                tx.scroll_to_instant(list, 0., at);
            } else {
                tx.scroll_by_f64(list, None, Some(by.into()));
            }
            slide.steps = [slide.steps[1], at];
        }
        if slide.swell.moving() {
            return (true, false);
        }
        slide.way = None;
        (false, true)
    }

    /// The rows in sight and enough on both sides of them.
    fn around(&self, list: usize) -> Places {
        let reach = self.slide.reach.get();
        let at = if reach.list == list { reach.at } else { 0. };
        let first = (at / sidebar::ROW) as usize;
        self.places_from(list, first.saturating_sub(SEEN / 4), 0.)
    }

    fn high(&self, list: usize) -> f32 {
        let (pins, rows) = (self.sidebar_pins[list], sidebar::shown(self, list));
        let gap = if 0 < pins && pins < rows {
            sidebar::gap(list)
        } else {
            0.
        };
        rows as f32 * sidebar::ROW + gap
    }
}
