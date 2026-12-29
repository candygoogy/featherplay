//! Controls that hold a choice: tabs and chips, answers side by side, switches,
//! fields, and a value that opens a list.

use std::rc::Rc;

use rune::el::FocusGroupAxis;
use rune::{BoolHandler, Drag, Phase, TextEdit, Tx, row, text_input};

use super::slots::{self, Ground, Knob, Slots};
use super::*;
use crate::ui::look::{FADED, Face};
use crate::ui::tokens::{height, radius};

/// The width of a switch's knob, how far that and the one under an answer are from the edge,
/// and how much wider they get while they are held.
const KNOB: f32 = 22.;
const INSET: f32 = 3.;
const GIVE: f32 = 4.;

/// Views or filters of which one is chosen. `tab` says which of the two they
/// are. The room for the heavier name is kept, so choosing one moves nothing.
pub(crate) struct Chips<'a> {
    pub key: &'a str,
    pub names: &'a [&'a str],
    pub chosen: Option<usize>,
    pub tab: bool,
    /// Where they go on to a second line.
    pub room: f32,
    pub still: bool,
}

/// A radio already selects as the arrows move. Forcing focus to follow
/// selection too would send it back to the old filter until a reply arrives.
pub(crate) fn filters(base: El) -> El {
    base.role("radiogroup")
        .focus_group()
        .focus_group_axis(FocusGroupAxis::Horizontal)
}

/// `one` supplies the action. Selection belongs to each tab or filter, so
/// choosing a later item can never light the ones in between.
pub(crate) fn chips(look: &Look, base: El, of: &Chips<'_>, mut one: impl FnMut(usize) -> El) -> El {
    let widths = of
        .names
        .iter()
        .map(|name| crate::ui::figures::wide(name, Type::RowTitle) + 24.);
    let (base, kind) = if of.tab {
        let list = base
            .role("tablist")
            .focus_group()
            .focus_group_axis(FocusGroupAxis::Horizontal);
        (list, tabs::Kind::Tab)
    } else {
        (filters(base), tabs::Kind::Filter)
    };
    let items = of
        .names
        .iter()
        .enumerate()
        .map(|(i, name)| tabs::item(look, one(i), name, of.chosen == Some(i), kind, of.still));
    Slots::new(widths, height::TAB, 4., of.room).row(base, of.key, None, None, of.still, items)
}

/// A name on the ground of the chosen one.
fn lit(name: &str, style: Type, ink: Color) -> El {
    row().center().child(super::say(name, style, ink))
}

fn widths_of_answers<'a>(names: &'a [&str]) -> impl Iterator<Item = f32> + 'a {
    let style = Type::Button.style();
    names.iter().map(move |name| slots::wide(name, style, 12.))
}

/// The least that a row of answers takes.
pub(crate) fn answer_width(names: &[&str]) -> f32 {
    2. * INSET + widths_of_answers(names).sum::<f32>()
}

/// The width that a row of answers may take. Each has a place as wide as the longest name
/// needs, or one of its own where that is too much.
#[derive(Clone, Copy)]
pub(crate) enum Room {
    /// They go on to a second line where this ends.
    UpTo(f32),
    /// They stay on one line, and places of their own take all of it.
    All(f32),
}

impl Room {
    /// How wide the row is in it.
    pub(crate) fn wide(self, names: &[&str]) -> f32 {
        self.slots(names, height::ANSWER).inset(INSET).wide()
    }

    fn slots(self, names: &[&str], high: f32) -> Slots {
        let (Self::UpTo(room) | Self::All(room)) = self;
        let room = (room - 2. * INSET).max(1.);
        let mut widths: Vec<_> = widths_of_answers(names).collect();
        let longest = widths.iter().copied().fold(0., f32::max);
        if longest * widths.len() as f32 <= room {
            widths.fill(longest);
        } else if matches!(self, Self::All(_)) {
            let spare = (room - widths.iter().sum::<f32>()).max(0.);
            let each = spare / widths.len() as f32;
            widths.iter_mut().for_each(|w| *w += each);
        }
        match self {
            Self::UpTo(_) => Slots::new(widths, high, 0., room),
            Self::All(_) => Slots::line(&widths, high, 0., room),
        }
    }
}

/// A few answers of which one is chosen.
pub(crate) struct Answers<'a> {
    /// The question, for assistive technology.
    pub label: &'a str,
    pub key: &'a str,
    pub names: &'a [&'a str],
    /// The key of each.
    pub keys: &'a dyn Fn(usize) -> String,
    pub chosen: Option<usize>,
    pub room: Room,
    pub can: Can<'a>,
}

/// The answers on one ground, as that of a switch, and its knob under the chosen one. It can
/// be dragged to another. They are one stop for Tab, and the arrows choose.
pub(crate) fn answers(
    s: &State,
    of: &Answers<'_>,
    pick: impl Fn(&mut State, &mut Tx, usize) + 'static,
) -> El {
    let (look, ink, still) = (&s.look, &s.look.answers, s.wheel.reduced.get());
    let live = of.can == Can::Yes;
    let left = |c: Color| if live { c } else { c.alpha(c.a * FADED) };
    let high = height::ANSWER - 2. * INSET;
    let round = high * 0.5;
    let slots = of.room.slots(of.names, high).inset(INSET);
    let keys: Vec<_> = (0..of.names.len()).map(of.keys).collect();
    let knob = of.chosen.and_then(|at| knob_at(s, of, &slots, &keys, at));
    let pick = Rc::new(pick);

    let one = |i: usize| {
        let chosen = of.chosen == Some(i);
        let one = answer(
            look,
            Say::new(&keys[i], of.names[i]).can(of.can),
            chosen,
            // A hand takes the knob off it.
            chosen && !knob.is_some_and(|knob| knob.by_hand),
            still,
        );
        if !live {
            return one;
        }
        let act = pick.clone();
        let one =
            Turn::feels(one, &keys[i]).on_press(move |s: &mut State, tx: &mut Tx| act(s, tx, i));
        if chosen {
            dragged(one, of.key, i, &slots, keys.clone(), pick.clone())
        } else {
            one.hover_fill(look.hover)
        }
    };
    let name = if live { ink.ink } else { ink.ink_faded };
    let lit = |i: usize| lit(of.names[i], answer_of(of.chosen == Some(i)), name);
    let face = if live {
        ink.knob
    } else {
        Face {
            ink: [ink.knob_faded; 2],
            shadow: Color::TRANSPARENT,
            ring: left(ink.knob.ring),
        }
    };
    let base = one_of_several(of.label)
        .radius(height::ANSWER * 0.5)
        .fill(left(ink.ground))
        .border(1., left(ink.edge));
    let ones: Vec<_> = (0..of.names.len()).map(one).collect();
    slots.knob(knob).row(
        base,
        of.key,
        None,
        of.chosen.map(|at| Ground {
            at,
            el: face.paint(el().radius(round)),
            radius: round,
            lit: &lit,
        }),
        still,
        ones,
    )
}

/// What holds several of which one is chosen.
pub(crate) fn one_of_several(label: &str) -> El {
    row()
        .role("radiogroup")
        .label(label)
        .focus_group()
        .focus_group_axis(FocusGroupAxis::Horizontal)
        .focus_follows()
}

/// Where the knob is while `at` is chosen. It gives a little towards the one that is pressed.
fn knob_at(s: &State, of: &Answers<'_>, slots: &Slots, keys: &[String], at: usize) -> Option<Knob> {
    let places: Vec<_> = slots.places().collect();
    let [mut x, mut w] = *places.get(at)?;
    let hand = s.dragged_answer.as_ref().filter(|(key, _)| key == of.key);
    if let Some((_, middle)) = hand {
        // As wide as the two it is between, by how far it is from the one to the other.
        let next = places.windows(2).find(|two| *middle <= half(two[1]));
        if let Some([a, b]) = next {
            let part = (middle - half(*a)) / (half(*b) - half(*a));
            w = a[1] + (b[1] - a[1]) * part.clamp(0., 1.);
        }
        x = middle - w * 0.5;
    } else if !s.wheel.reduced.get() && of.can == Can::Yes {
        let held = s.held_switch.as_ref();
        if let Some(to) = keys.iter().position(|key| held == Some(key)) {
            let (before, after) = (at > 0, at + 1 < places.len());
            let [left, right] = match to.cmp(&at) {
                std::cmp::Ordering::Less => [GIVE, 0.],
                std::cmp::Ordering::Greater => [0., GIVE],
                std::cmp::Ordering::Equal if before && after => [GIVE * 0.5; 2],
                std::cmp::Ordering::Equal => [before, after].map(|on| f32::from(on) * GIVE),
            };
            (x, w) = (x - left, w + left + right);
        }
    }
    Some(Knob {
        at: [x, w],
        by_hand: hand.is_some(),
    })
}

fn half([x, w]: [f32; 2]) -> f32 {
    x + w * 0.5
}

/// The chosen one takes the knob along, and what that is nearest to when it is let go is
/// chosen. Rune tells a drag from a press, so that this is never both.
fn dragged(
    one: El,
    key: &str,
    at: usize,
    slots: &Slots,
    keys: Vec<String>,
    pick: Rc<impl Fn(&mut State, &mut Tx, usize) + 'static>,
) -> El {
    const SLACK: f32 = 4.;
    let key = key.to_owned();
    let middles: Vec<_> = slots.places().map(half).collect();
    one.touch_drag_axis(true)
        .on_drag(move |s: &mut State, drag: &mut Drag, tx| {
            let by = drag.x - drag.start_x;
            match drag.phase {
                Phase::Move if s.dragged_answer.is_some() || by.abs() > SLACK => {
                    let first = middles.iter().copied().fold(f32::MAX, f32::min);
                    let last = middles.iter().copied().fold(0., f32::max);
                    let middle = (middles[at] + by).clamp(first, last);
                    s.dragged_answer = Some((key.clone(), middle));
                }
                Phase::Up => {
                    let Some((_, middle)) = s.dragged_answer.take() else {
                        return;
                    };
                    tx.animated();
                    let far = |i: &usize| (middles[*i] - middle).abs();
                    let near = (0..middles.len()).min_by(|a, b| far(a).total_cmp(&far(b)));
                    if let Some(to) = near.filter(|to| *to != at && !drag.cancelled()) {
                        pick(s, tx, to);
                        tx.focus(keys[to].as_str(), tx.focus_visible());
                    }
                }
                _ => {}
            }
        })
}

/// One of them.
fn answer(look: &Look, say: Say<'_>, chosen: bool, covered: bool, still: bool) -> El {
    let base = target(look, say, false)
        .role("radio")
        .checked(chosen)
        .focus_selected(chosen)
        .radius(height::ANSWER * 0.5 - INSET);
    named(look, base, say, answer_of(chosen), covered, still)
}

fn answer_of(chosen: bool) -> Type {
    if chosen {
        Type::Button
    } else {
        Type::SecondLine
    }
}

/// The name of one of a row, as it is without the ground of the chosen one.
fn named(look: &Look, base: El, say: Say<'_>, style: Type, covered: bool, still: bool) -> El {
    let live = say.live();
    let ink = if live { look.ink2 } else { look.ink3 };
    let mut name = super::say(say.name, style, ink);
    let mut base = base;
    if live {
        base = felt(base, 1.);
        if !covered {
            name = name.group_color(look.ink);
        }
    }
    let base = base.child(motion::covered(name, covered, still));
    match say.can {
        Can::No(why) => base.help(why),
        _ => base,
    }
}

/// How a switch stands now, wherever it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Turn {
    pub on: bool,
    /// Something presses it, or the row that it stands for.
    pub held: bool,
    pub still: bool,
}

impl Turn {
    pub(crate) fn of(s: &State, key: &str, on: bool) -> Self {
        Self {
            on,
            held: s.held_switch.as_deref() == Some(key),
            still: s.wheel.reduced.get(),
        }
    }

    /// What is pressed tells the switch on it, for as long as that lasts.
    pub(crate) fn feels(base: El, key: &str) -> El {
        let key = key.to_owned();
        let base = base.hover_group_pointer();
        base.chain_on_pressing_change_handler(BoolHandler::new(
            move |s: &mut State, down, _: &mut Tx| {
                if down {
                    s.held_switch = Some(key.clone());
                } else if s.held_switch.as_ref() == Some(&key) {
                    s.held_switch = None;
                }
            },
        ))
    }
}

/// The one drawing of a switch. It takes no press and says nothing by itself. What is
/// pressed is a hover group, and lights it.
pub(crate) fn drawn(look: &Look, turn: Turn, live: bool) -> El {
    let Turn { on, held, still } = turn;
    let ink = &look.switch;
    let (w, h) = height::SWITCH;
    // Held, it gives a little towards the other side.
    let wide = KNOB + if held && live && !still { GIVE } else { 0. };
    let face = |of: &Face| {
        let el = el()
            .absolute(if on { w - INSET - wide } else { INSET }, INSET)
            .size(wide, h - 2. * INSET)
            .radius(h * 0.5 - INSET);
        of.paint(el)
    };
    // It reaches as far round the knob on both sides, and is all of the switch once that is on.
    let mut fill = el()
        .absolute(0., 0.)
        .size(if on { w } else { wide + 2. * INSET }, h)
        .radius(h * 0.5)
        .fill(ink.on[1])
        .gradient(ink.on[0], ink.on[1]);
    if let Some(rim) = ink.rim {
        fill = fill.border(1., rim);
    }
    let mut ground = el()
        .size(w, h)
        .radius(h * 0.5)
        .fill(ink.off)
        .border(1., ink.edge)
        .a11y_hidden();
    if live {
        ground = ground.group_fill(ink.over);
    }
    let [below, above] = motion::knob([face(&ink.knob), face(&ink.knob_on)], on, still);
    let ground = ground
        .child(motion::fills(fill, on, still))
        .child(below)
        .child(above.key("knob"));
    if live { ground } else { ground.opacity(FADED) }
}

pub(crate) fn switch(look: &Look, say: Say<'_>, turn: Turn) -> El {
    let (w, h) = height::SWITCH;
    let base = target(look, say, false)
        .role("switch")
        .checked(turn.on)
        .size(w, h)
        .radius(h * 0.5)
        .child(drawn(look, turn, say.live()));
    let base = if say.live() {
        let response = motion::fade(motion::HOVER);
        Turn::feels(base, say.key).hover_motion(response, response)
    } else {
        base
    };
    match say.can {
        Can::No(why) => base.help(why),
        _ => base,
    }
}

/// A line of text to fill in. `wrong` says what is the matter with it, and the
/// caller shows that under it.
pub(crate) fn field(
    look: &Look,
    say: Say<'_>,
    edit: &TextEdit,
    empty: &str,
    wrong: Option<&str>,
) -> El {
    let live = say.live();
    let (thick, edge) = match (look.edge, wrong) {
        (_, Some(_)) => (1.5, look.ink),
        (Some(edge), None) => (1., edge),
        (None, None) => (1., look.field_edge),
    };
    let base = text_input(edit, Type::SecondLine.style())
        .key(say.key)
        .single_line()
        .label(say.name)
        .h(height::FIELD)
        .px(10.)
        .py(6.)
        .radius(radius::FIELD)
        .fill(look.field)
        .border(thick, edge)
        .color(if live { look.ink } else { look.ink3 })
        // A thin space keeps the empty hint clear of the insertion caret.
        .placeholder(
            if empty.is_empty() {
                String::new()
            } else {
                format!("\u{2009}{empty}")
            },
            look.ink3,
        )
        .selection_style(look.selection());
    let base = ring(look, base, false);
    let base = match wrong {
        Some(what) => base.invalid(true).description(what),
        None => base,
    };
    match say.can {
        Can::Yes => base,
        Can::Busy => base.disabled(true).busy(true),
        Can::No(why) => base.disabled(true).description(why).help(why),
    }
}

/// The value a setting has now. It opens the list of the others, and has no
/// ground of its own at rest: a page of them would be a page of grey.
pub(crate) fn value(look: &Look, say: Say<'_>, now: &str, open: bool, still: bool) -> El {
    let live = say.live();
    let ink = if live { look.ink } else { look.ink2 };
    let mut base = target(look, say, false)
        .role("combobox")
        .a11y_value(now)
        .expanded(open)
        .h(height::ANSWER)
        .max_w(240.)
        .pl(12.)
        .pr(8.)
        .gap(6.)
        .radius(radius::control(height::ANSWER));
    if let Some(edge) = look.edge {
        base = base.border(1., edge);
    }
    if live {
        base = felt(base, 0.97).hover_fill(look.hover);
    }
    // It goes as the one under the pointer comes back.
    let ground = el()
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .radius(radius::control(height::ANSWER))
        .fill(look.hover)
        .inert()
        .a11y_hidden();
    let arrow = motion::Arrow::new(16.).el(look.ink2, open, still);
    let base = base
        .child(motion::lit(ground, open, still))
        .child(
            super::say(now, Type::SecondLine, ink)
                .shrink()
                .help_when_truncated(now),
        )
        .child(arrow);
    match say.can {
        Can::No(why) => base.help(why),
        _ => base,
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_few_answers_stay_on_one_line_however_long_their_names_are() {
    use crate::State;
    use rune::{Cx, Env, Runtime, tooling::HeadlessScopeGuard};
    const ROOM: f32 = 392.;
    const LONG: &str = "Only the people who were given the link";
    const NAMES: [[&str; 3]; 3] = [["One", "Two", "Three"], ["One", "Two", LONG], [LONG; 3]];
    fn view<const N: usize>(s: &State, _: &mut Cx<State>) -> El {
        let of = Answers {
            label: "All",
            key: "all",
            names: &NAMES[N],
            keys: &|i| format!("one-{i}"),
            chosen: Some(0),
            room: Room::All(ROOM),
            can: Can::Yes,
        };
        answers(s, &of, |_, _, _| ())
    }
    let _scope = HeadlessScopeGuard::enter();
    let views = [view::<0>, view::<1>, view::<2>];
    for (view, all) in views.into_iter().zip([false, true, true]) {
        let state = crate::probe::start("still-queue", true).unwrap();
        let mut rt = Runtime::new(state, view, (600., 200.), Env::new(true, 1.));
        rt.frame(0.);
        let at = [0, 1, 2].map(|i| rt.presented(&format!("one-{i}")).unwrap().0);
        assert!(at.iter().all(|r| r[1] == at[0][1]), "two lines: {at:?}");
        let wide: f32 = at.iter().map(|r| r[2]).sum();
        let room = ROOM - 2. * INSET;
        // Short ones have equal places, and those take no more than they need.
        assert_eq!((wide - room).abs() < 1., all, "{wide} of {room}");
        assert!(all || at.iter().all(|r| r[2] == at[0][2]), "{at:?}");
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_knob_gives_goes_front_first_and_turns_round_where_it_is() {
    use rune::{App, AppSpec, Cx, Env, Runtime, tooling::HeadlessScopeGuard};
    const FRAME: f64 = 1. / 60.;
    fn view(s: &State, _: &mut Cx<State>) -> El {
        let turn = Turn::of(s, "it", s.settings.autoplay);
        let it = switch(&s.look, Say::new("it", "It"), turn);
        motion::still(row().child(it.on_press(|s: &mut State| {
            s.settings.autoplay = !s.settings.autoplay;
        })))
    }
    // The left and the right edge of the knob, from the left of its switch.
    let edges = |rt: &Runtime<State>| {
        let from = rt.presented("it").unwrap().0[0];
        let [x, _, w, _] = rt.presented("knob").unwrap().0;
        [x - from, x + w - from]
    };
    let rest = |rt: &mut Runtime<State>| {
        for _ in 0..60 {
            rt.frame(FRAME);
        }
        assert!(!rt.frame(FRAME), "it is still at work");
    };
    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("still-queue", true).unwrap();
    state.settings.autoplay = false;
    state.wheel.reduced.set(false);
    let mut spec = AppSpec::without_init("test", (200., 100.), view);
    spec.poll = Some(|s: &mut State, _, tx| s.poll(tx));
    let mut rt = App::new(spec)
        .with_state(state)
        .headless_runtime((200., 100.), Env::new(true, 1.));
    rt.check_live_only(false);
    rt.frame(0.);
    let off = edges(&rt);
    let (w, h) = height::SWITCH;
    let on = [w - off[1], w - off[0]];
    let middle = [w * 0.5, h * 0.5];

    rt.pointer_move(middle[0], middle[1]);
    rt.pointer_down(middle[0], middle[1]);
    rest(&mut rt);
    assert_eq!(edges(&rt), [off[0], off[1] + GIVE]);
    // Let go outside, it only goes back.
    rt.pointer_move(190., 90.);
    rt.pointer_up(190., 90.);
    rest(&mut rt);
    assert_eq!(edges(&rt), off);

    let press = |rt: &mut Runtime<State>| {
        rt.pointer_move(middle[0], middle[1]);
        rt.pointer_down(middle[0], middle[1]);
        rt.pointer_up(middle[0], middle[1]);
        rt.frame(0.);
    };
    press(&mut rt);
    for _ in 0..3 {
        rt.frame(FRAME);
    }
    let way = edges(&rt);
    let gone = [0, 1].map(|i| (way[i] - off[i]) / (on[i] - off[i]));
    assert!(gone[1] > gone[0] + 0.1 && gone[1] < 1., "{gone:?}");
    press(&mut rt);
    let turned = edges(&rt);
    assert!(
        (0..2).all(|i| (turned[i] - way[i]).abs() < 1.),
        "{way:?} to {turned:?}"
    );
    rest(&mut rt);
    assert_eq!(edges(&rt), off);

    // Nobody pressed it: the same way, without the give.
    rt.state
        .post()
        .send(|s: &mut State| s.settings.autoplay = true);
    rt.frame(FRAME);
    rt.frame(FRAME);
    let way = edges(&rt);
    assert!(off[1] < way[1] && way[1] < on[1], "{way:?}");
    rest(&mut rt);
    assert_eq!(edges(&rt), on);

    rt.state.wheel.reduced.set(true);
    press(&mut rt);
    assert_eq!(edges(&rt), off, "it moves with less motion");
}

/// Words of very different widths, so that the knob gets wider and narrower on its way.
#[cfg(all(test, feature = "probe"))]
#[test]
fn the_names_stand_still_while_the_knob_goes_gives_and_is_dragged() {
    use featherplay_store::CardSize::{self, Compact, Large, Standard};
    use rune::{App, AppSpec, Cx, Env, Runtime, tooling::HeadlessScopeGuard};
    const FRAME: f64 = 1. / 60.;
    const ALL: [CardSize; 3] = [Compact, Standard, Large];
    fn view(s: &State, _: &mut Cx<State>) -> El {
        let names = ["On", "As the system has it", "Off"];
        let of = Answers {
            label: "It",
            key: "it",
            names: &names,
            keys: &|i| format!("it-{i}"),
            chosen: ALL.iter().position(|one| *one == s.settings.card_size),
            room: Room::UpTo(answer_width(&names)),
            can: Can::Yes,
        };
        let pick = |s: &mut State, _: &mut Tx, i: usize| s.settings.card_size = ALL[i];
        motion::still(row().child(answers(s, &of, pick)))
    }
    let place = |rt: &Runtime<State>, key: &str| {
        let [x, _, w, _] = rt.presented(key).unwrap().0;
        [x, x + w]
    };
    let knob = |rt: &Runtime<State>| place(rt, "it-chosen");
    let middle = |rt: &Runtime<State>, i: usize| {
        let [x, y, w, h] = rt.presented(&format!("it-{i}")).unwrap().0;
        [x + w * 0.5, y + h * 0.5]
    };
    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("still-queue", true).unwrap();
    state.settings.card_size = Compact;
    state.wheel.reduced.set(false);
    let mut spec = AppSpec::without_init("test", (400., 100.), view);
    spec.poll = Some(|s: &mut State, _, tx| s.poll(tx));
    let mut rt = App::new(spec)
        .with_state(state)
        .headless_runtime((400., 100.), Env::new(true, 1.));
    rt.check_live_only(false);
    rt.frame(0.);
    let names = place(&rt, "it-chosen-names")[0];
    let still = |rt: &Runtime<State>| {
        let now = place(rt, "it-chosen-names")[0];
        assert!(
            (now - names).abs() < 0.1,
            "the names are at {now}, not {names}"
        );
    };
    let rest = |rt: &mut Runtime<State>| {
        for _ in 0..60 {
            rt.frame(FRAME);
            still(rt);
        }
        assert!(!rt.frame(FRAME), "it is still at work");
    };
    let press = |rt: &mut Runtime<State>, i: usize| {
        let [x, y] = middle(rt, i);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
    };
    let at = [0, 1, 2].map(|i| place(&rt, &format!("it-{i}")));
    assert!(at[0][1] <= at[1][0] && at[1][1] <= at[2][0], "{at:?}");
    assert_eq!(knob(&rt), at[0]);

    // Held, it gives a little towards the one that is pressed, and let go outside it goes back.
    let [x, y] = middle(&rt, 1);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rest(&mut rt);
    assert_eq!(knob(&rt), [at[0][0], at[0][1] + GIVE]);
    rt.pointer_move(390., 90.);
    rt.pointer_up(390., 90.);
    rest(&mut rt);
    assert_eq!(knob(&rt), at[0]);

    // The edge in front is ahead, whichever way it goes, and it turns round where it is.
    for (from, to) in [(0, 2), (2, 1), (1, 0)] {
        press(&mut rt, to);
        for _ in 0..3 {
            rt.frame(FRAME);
            still(&rt);
        }
        let way = knob(&rt);
        let gone = [0, 1].map(|i| (way[i] - at[from][i]) / (at[to][i] - at[from][i]));
        let (front, back) = if to > from { (1, 0) } else { (0, 1) };
        assert!(gone[front] > gone[back] + 0.1, "{from} to {to}: {gone:?}");
        press(&mut rt, from);
        let turned = knob(&rt);
        let off = (0..2).all(|i| (turned[i] - way[i]).abs() < 1.);
        assert!(off, "{way:?} to {turned:?}");
        rest(&mut rt);
        press(&mut rt, to);
        rest(&mut rt);
        assert_eq!(knob(&rt), at[to]);
    }

    // In the hand it is where that is, and lands on what it is nearest to.
    let [x, y] = middle(&rt, 0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    let far = middle(&rt, 1)[0] - x;
    rt.pointer_move(x + far * 0.4, y);
    rt.frame(0.);
    still(&rt);
    let [left, right] = knob(&rt);
    assert!(((left + right) * 0.5 - (x + far * 0.4)).abs() < 0.6);
    assert_eq!(rt.state.settings.card_size, Compact, "it is not let go yet");
    let all = rt.elements();
    let mut under = all.iter().filter(|e| e.path.contains("/it-0/"));
    let name = under.find(|e| e.text.is_some()).unwrap();
    let seen = name.opacity * name.layer_opacity;
    assert!(seen > 0.9, "the name it was taken from is at {seen}");
    rt.pointer_move(x + far * 0.8, y);
    rt.pointer_up(x + far * 0.8, y);
    rest(&mut rt);
    assert_eq!((rt.state.settings.card_size, knob(&rt)), (Standard, at[1]));

    rt.state.wheel.reduced.set(true);
    press(&mut rt, 2);
    assert_eq!(knob(&rt), at[2], "it moves with less motion");
}
