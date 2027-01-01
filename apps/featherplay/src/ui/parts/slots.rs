//! Measure and place views, filters and form answers. Only form answers
//! share a moving ground. Their names stay in place as it slides.

use rune::El;

use crate::ui::motion;

/// What lies under the chosen one. On its way it covers others too, so it has
/// every name on it once more, and shows as much of them as it covers.
pub(crate) struct Ground<'a> {
    pub at: usize,
    pub el: El,
    pub radius: f32,
    /// One of the names as it can be read on this ground, in the middle of its place.
    pub lit: &'a dyn Fn(usize) -> El,
}

/// Where each of them stands: its left, its top and its width.
pub(crate) struct Slots {
    at: Vec<[f32; 3]>,
    size: [f32; 2],
    high: f32,
    inset: f32,
    knob: Option<Knob>,
}

/// Where the ground is a knob, as in a switch.
#[derive(Clone, Copy)]
pub(crate) struct Knob {
    /// Its left and its width, which are not always those of the chosen one.
    pub at: [f32; 2],
    pub by_hand: bool,
}

impl Slots {
    /// One behind another, and on a new line where the room ends.
    pub(crate) fn new(
        widths: impl IntoIterator<Item = f32>,
        high: f32,
        gap: f32,
        room: f32,
    ) -> Self {
        let (mut x, mut y, mut wide) = (0_f32, 0_f32, 0_f32);
        let at = widths.into_iter().map(|w| {
            let w = w.min(room);
            if x > 0. && x + w > room + 0.5 {
                (x, y) = (0., y + high + gap);
            }
            let place = [x, y, w];
            wide = wide.max(x + w);
            x += w + gap;
            place
        });
        let at = at.collect();
        Self {
            at,
            size: [wide, y + high],
            high,
            inset: 0.,
            knob: None,
        }
    }

    /// If one name wraps alone, bring its neighbour along when that leaves a pair above.
    pub(crate) fn keep_last_pair(mut self, gap: f32, room: f32) -> Self {
        if let [.., third, _, prev, last] = self.at.as_mut_slice()
            && last[0] == 0.
            && third[1] == prev[1]
            && prev[2] + gap + last[2] <= room
        {
            prev[0] = 0.;
            prev[1] = last[1];
            last[0] = prev[2] + gap;
            self.size[0] = self.at.iter().map(|[x, _, w]| x + w).fold(0., f32::max);
        }
        self
    }

    /// All on one line. Where that has too little room, each gives up its share.
    pub(crate) fn line(widths: &[f32], high: f32, gap: f32, room: f32) -> Self {
        let all: f32 = widths.iter().sum();
        let room = room - gap * widths.len().saturating_sub(1) as f32;
        let share = (room / all).clamp(0., 1.);
        Self::new(widths.iter().map(|w| w * share), high, gap, f32::INFINITY)
    }

    /// Room round all of them, on the ground that they share.
    pub(crate) fn inset(mut self, by: f32) -> Self {
        self.inset = by;
        self
    }

    pub(crate) fn knob(mut self, knob: Option<Knob>) -> Self {
        self.knob = knob;
        self
    }

    /// The left and the width of each.
    pub(crate) fn places(&self) -> impl Iterator<Item = [f32; 2]> + '_ {
        self.at.iter().map(|[x, _, w]| [*x, *w])
    }

    pub(crate) fn wide(&self) -> f32 {
        self.size[0] + 2. * self.inset
    }

    fn put(&self, i: usize, one: El) -> El {
        let [x, y, w] = self.at[i];
        one.absolute(x + self.inset, y + self.inset)
            .size(w, self.high)
    }

    /// `rest` is the ground of one that is not chosen, `ground` that of the
    /// chosen one, if there is one. That one lies over the names, which
    /// [`motion::covered`] takes away under it.
    pub(crate) fn row(
        &self,
        base: El,
        key: &str,
        rest: Option<&dyn Fn() -> El>,
        ground: Option<Ground<'_>>,
        still: bool,
        names: impl IntoIterator<Item = El>,
    ) -> El {
        let rest = rest
            .into_iter()
            .flat_map(|rest| (0..self.at.len()).map(move |i| self.put(i, rest().a11y_hidden())));
        let ground = ground.filter(|ground| ground.at < self.at.len()).map(
            |Ground {
                 at,
                 el,
                 radius,
                 lit,
             }| {
                let [x, y, w] = self.at[at];
                let [x, w] = self.knob.map_or([x, w], |knob| knob.at);
                let names = (0..self.at.len()).map(|i| {
                    let [x, y, w] = self.at[i];
                    lit(i).absolute(x, y).size(w, self.high)
                });
                // Its middle goes as far as that of the ground, the other way, even where the
                // ground gets wider or narrower: that decides which edge is in front.
                let names = rune::el()
                    .key(format!("{key}-chosen-names"))
                    .absolute(-x, -y)
                    .size(2. * self.size[0] - w, self.size[1])
                    .children(names);
                let names = match self.knob {
                    Some(knob) => motion::stands_on_knob(names, still || knob.by_hand),
                    None => motion::mark(names, still),
                };
                let there = |el: El| {
                    let el = el
                        .inert()
                        .a11y_hidden()
                        .absolute(x + self.inset, y + self.inset)
                        .size(w, self.high);
                    match self.knob {
                        Some(knob) => motion::knob_under(el, still || knob.by_hand),
                        None => motion::mark(el, still),
                    }
                };
                // What cuts off the names would cut off the line and the shadow round a knob.
                let (knob, ground) = match self.knob {
                    Some(_) => (Some(there(el)), rune::el()),
                    None => (None, el),
                };
                let ground = ground
                    .key(format!("{key}-chosen"))
                    .clip_rounded(radius)
                    .child(names);
                knob.into_iter().chain([there(ground)])
            },
        );
        let names = names.into_iter().enumerate();
        base.size(self.wide(), self.size[1] + 2. * self.inset)
            .shrink_by(0.)
            .children(rest)
            .children(names.map(|(i, one)| self.put(i, one)))
            .children(ground.into_iter().flatten())
    }
}

/// How wide a name is with this much beside it.
pub(crate) fn wide(name: &str, style: rune::TextStyle, pad: f32) -> f32 {
    rune::text::measure(name, &[], style, None).0.ceil() + 2. * pad
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use featherplay_store::CardSize::{Compact, Standard};
    use rune::{App, AppSpec, Cx, El, Env, Runtime, row, tooling::HeadlessScopeGuard};

    use super::super::Say;
    use super::super::{Type, target};
    use super::{Ground, Slots, wide};
    use crate::State;
    use crate::ui::motion;

    const FRAME: f64 = 1. / 60.;

    fn view(s: &State, _: &mut Cx<State>) -> El {
        let still = s.wheel.reduced.get();
        let chosen = usize::from(s.settings.card_size == Standard);
        // Exercise the sliding layer directly. View tabs now change in place.
        let names = ["Songs", "Playlists and albums"];
        let widths = names.map(|name| wide(name, Type::RowTitle.style(), 12.));
        let slots = Slots::new(widths, 32., 4., 400.);
        let ground = Ground {
            at: chosen,
            el: rune::el().radius(16.).fill(s.look.tone),
            radius: 16.,
            lit: &|i| rune::text(names[i]),
        };
        let buttons = names.iter().enumerate().map(|(i, name)| {
            let key = format!("it-{i}");
            target(&s.look, Say::new(&key, name), false).on_press(move |s: &mut State| {
                s.settings.card_size = if i == 0 { Compact } else { Standard };
            })
        });
        let row = slots.row(row(), "it", None, Some(ground), still, buttons);
        motion::still(rune::row().child(row))
    }

    /// The left edge and the width of the ground, or of one of the chips.
    fn at(rt: &Runtime<State>, part: &str) -> [f32; 2] {
        let [x, _, w, _] = rt.presented(&format!("it-{part}")).unwrap().0;
        [x, w]
    }

    #[test]
    fn the_ground_slides_in_one_and_goes_on_from_where_it_is() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-queue", true).unwrap();
        s.settings.card_size = Compact;
        s.wheel.reduced.set(false);
        let mut rt = App::new(AppSpec::without_init("test", (400., 100.), view))
            .with_state(s)
            .headless_runtime((400., 100.), Env::new(true, 1.));
        rt.frame(0.);
        let [first, second] = ["0", "1"].map(|i| at(&rt, i));
        assert_eq!(at(&rt, "chosen"), first, "it moves as it is first drawn");
        while rt.frame(FRAME) {}

        // How far it is on the way, by its edge and by its width.
        let share = |now: [f32; 2], from: [f32; 2], to: [f32; 2]| {
            let [x, w] = [0, 1].map(|i| (now[i] - from[i]) / (to[i] - from[i]));
            assert!((x - w).abs() < 0.05, "the edge is at {x}, the width at {w}");
            x
        };
        rt.click("it-1");
        rt.frame(FRAME);
        let commits = rt.stats.commits;
        let mut last = 0.;
        while last < 0.4 {
            let now = share(at(&rt, "chosen"), first, second);
            assert!(now >= last && now < 1., "{last} to {now}");
            last = now;
            // Only the ground goes along. The names on it stay over those under it.
            let names = rt.presented("it-chosen-names").unwrap().0;
            assert!((names[0] - first[0]).abs() < 1., "{names:?}, {first:?}");
            rt.frame(FRAME);
        }
        assert_eq!(rt.stats.commits, commits, "more than its paint changes");
        let turned = share(at(&rt, "chosen"), first, second);
        // `click` would let it come to rest first.
        let [x, y, w, h] = rt.presented("it-0").unwrap().0;
        let (x, y) = (x + w / 2., y + h / 2.);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(FRAME);
        let next = share(at(&rt, "chosen"), first, second);
        assert!((next - turned).abs() < 0.2, "{turned} to {next}");
        while rt.frame(FRAME) {}
        assert_eq!(at(&rt, "chosen"), first);

        rt.state.wheel.reduced.set(true);
        rt.click("it-1");
        assert_eq!(at(&rt, "chosen"), second, "it moves with less motion");
    }
}
