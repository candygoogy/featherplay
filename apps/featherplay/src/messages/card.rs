//! The card: how large it is for what it says, and how it is drawn. Its ground takes its
//! width from what moves, and what lies on it keeps to the ground's two ends, so no word
//! is laid out again or cut on the way.

use rune::{
    Color, El, Key, KeyEvent, LineCap, Pixels, Shape, TextStyle, canvas_live, el, row, text,
};

use super::moves::{Moves, Part, Scene};
use super::{Mark, Message, Room, close, press, target};
use crate::State;
use crate::ui::parts::pop::Aimed;
use crate::ui::parts::{Glyph, Inks, Say, button, cover};
use crate::ui::tokens::{Type, floating, radius};

pub(super) const KEY: &str = "notice";
/// How far above the bar it stands.
pub(super) const ABOVE: f32 = 10.;
/// The most it is wide, and an update.
const MOST: f32 = 440.;
pub(crate) const WIDEST: f32 = 480.;
/// Beside Up next it gets no narrower than this.
pub(crate) const LEAST: f32 = 260.;
pub(super) const COVER: f32 = 40.;
const CORNER: f32 = 6.;
/// The covers behind the first one: how far to the right, how large and how clear.
const BEHIND: [(f32, f32, f32); 3] = [(0., 1., 1.), (10., 0.87, 0.92), (19., 0.74, 0.72)];
const OUT: [f32; 3] = [0., 8., 15.];
const BUTTON: f32 = 32.;
const TICK: f32 = 18.;
/// Between two buttons, and from the words to the first one.
const BETWEEN: f32 = 8.;
/// Space on either side of a plain action. On a tight update card give
/// this much back to each label before moving a button to another row.
const PAD: f32 = 6.;
const TO_ACTS: f32 = 20.;
const TO_CLOSE: f32 = 10.;
/// With less room than this for its words, a long message or a pair of buttons needs another row.
const READABLE: f32 = 190.;

/// Where everything is on a card.
pub(super) struct Lay {
    pub size: [f32; 2],
    cover: [f32; 3],
    /// Its words: left, top and width, and the height of each of the two.
    words: [f32; 3],
    lines: [f32; 2],
    /// Full explanation beneath the heading when the side column is too tall.
    details: Option<[f32; 4]>,
    acts: Vec<[f32; 3]>,
    close: [f32; 2],
}

#[cfg(feature = "probe")]
#[test]
fn a_narrow_card_keeps_the_playlist_name_above_open_and_undo() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let message = Message::of("A long playlist name for a small window", "In your library")
        .done()
        .act("Undo", |_| {})
        .open("Open".into(), |_| {});
    let lay = Lay::new(&message, LEAST);
    let [open, undo] = lay.acts.as_slice() else {
        panic!("both actions")
    };
    assert!(lay.words[2] >= LEAST - 80.);
    assert!(lay.words[1] + lay.lines.iter().sum::<f32>() <= open[1]);
    assert!(open[0] + open[2] <= undo[0]);
    assert!(undo[0] + undo[2] <= lay.close[0]);
    assert_eq!(lay.close[1], undo[1]);
    assert!(lay.close[0] + BUTTON <= lay.size[0]);
}

#[cfg(feature = "probe")]
#[test]
fn a_short_update_keeps_the_actions_below_the_highlight() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let message = Message::of(
        "O featherplay 0.14.1 está pronto para instalar",
        "A".repeat(80),
    )
    .update()
    .whole()
    .close("notice-later", |_| {})
    .button("notice-notes", "Novidades", false, |_| {})
    .aside()
    .button("notice-update", "Reinicie para atualizar", true, |_| {});
    let size = (320., 313.33334);
    let room = Room::new(size, Some(crate::controls::outer(size)), 0.);
    let lay = Lay::in_room(&message, room, 0.);
    let [notes, install] = lay.acts.as_slice() else {
        panic!("both actions")
    };
    assert!(lay.lines[0] >= 2. * title(&message).line_height);
    assert!(lay.size[1] <= room.foot - crate::chrome::HEIGHT - ABOVE);
    let [_, y, _, h] = lay.details.unwrap();
    assert!(h >= Type::SecondLine.style().line_height && y + h <= notes[1]);
    assert_eq!(notes[1], install[1]);
    assert!(notes[2] >= wide(&message.acts[0].name, Type::Button.style()));
    assert!(install[2] >= wide(&message.acts[1].name, Type::Button.style()) + 16.);
    assert!(notes[0] + notes[2] <= install[0]);
    assert!(install[0] + install[2] <= lay.size[0]);
}

fn title(message: &Message) -> TextStyle {
    match message.mark {
        Mark::Update => Type::PanelHead.style(),
        _ => Type::RowTitle.style().lh(19.),
    }
}

fn wide(value: &str, style: TextStyle) -> f32 {
    rune::text::measure(value, &[], style, None).0.ceil() + 1.
}

fn high(value: &str, style: TextStyle, room: f32, limit: usize) -> f32 {
    let tall = rune::text::measure(value, &[], style, Some(room)).1.ceil();
    tall.min(style.line_height * limit as f32)
}

fn detail_height(message: &Message, value: &str, room: f32, limit: usize) -> f32 {
    let style = Type::SecondLine.style();
    if message.mark == Mark::Update {
        let wrap = rune::text::RichLayoutOptions::new().wrap_anywhere();
        return rune::text::measure_with(value, &[], style, Some(room), wrap)
            .1
            .ceil();
    }
    high(value, style, room, limit)
}

impl Lay {
    pub(super) fn in_room(message: &Message, room: Room, lift: f32) -> Self {
        let mut lay = Self::new(message, room.most);
        let available = room.foot - lift - crate::chrome::HEIGHT - ABOVE;
        if lay.size[1] <= available || !message.whole || room.most == 0. {
            return lay;
        }
        let Some(detail) = message.event.as_deref() else {
            return lay;
        };
        // Keep the title, Close and the actions still. Only the explanation
        // needs to scroll, and only if a full-width paragraph is still too tall.
        let [first, second] = lay.lines;
        let top = (lay.words[1] + first).max(lay.cover[1] + lay.cover[2]) + 8.;
        let left = lay.cover[0];
        let right = lay
            .acts
            .last()
            .filter(|_| message.acts.last().is_some_and(|act| !act.plain))
            .map_or(lay.size[0] - left, |[x, _, w]| x + w);
        let width = right - left;
        let natural = detail_height(message, detail, width, usize::MAX);
        let foot = lay.size[1] - lay.words[1] - first - second;
        let line = Type::SecondLine.style().line_height;
        let lines = ((available - top - foot) / line).floor().max(1.);
        let height = natural.min(lines * line);
        lay.details = Some([left, top, width, height]);
        let delta = top + height + foot - lay.size[1];
        lay.size[1] += delta;
        for action in &mut lay.acts {
            action[1] += delta;
        }
        lay
    }

    pub fn new(message: &Message, most: f32) -> Self {
        let update = message.mark == Mark::Update;
        let most = if update { most } else { most.min(MOST) };
        let style = title(message);
        let second = Type::SecondLine.style();
        let event = message.event.as_deref();
        let detail = event.map_or(0., |event| wide(event, second));
        let text = wide(&message.thing, style).max(detail);
        if message.small() {
            let words = text.min(most - 60.);
            let high = if message.wraps() {
                high(&message.thing, style, words, 3)
            } else {
                19.
            };
            return Self {
                size: [words + 60., high + 25.],
                cover: [14., 13., 18.],
                words: [42., 12.5, words],
                lines: [high, 0.],
                details: None,
                acts: Vec::new(),
                close: [0.; 2],
            };
        }
        // At the smallest zoomed widths the app name is already in the
        // heading. Give the release and its explanation the tile's space.
        let (edge, side) = if update {
            (14., if most < 320. { 0. } else { 48. })
        } else {
            (8., COVER)
        };
        let from = if side == 0. {
            edge + 4.
        } else {
            edge + side + OUT[message.covers.len().saturating_sub(1)] + 12.
        };
        let names = message.acts.iter();
        let acts: Vec<_> = names
            .map(|act| {
                wide(&act.name, Type::Button.style()) + if act.plain { 2. * PAD } else { 28. }
            })
            .collect();
        let gaps = BETWEEN * acts.len().saturating_sub(1) as f32;
        let beside = acts.iter().sum::<f32>() + gaps;
        let closes = message.close.is_some();
        // The button's own margin takes the place of the edge.
        let end = if closes { TO_CLOSE + BUTTON + 6. } else { 16. };
        let to_acts = if acts.is_empty() {
            0.
        } else {
            TO_ACTS - 4. + beside
        };
        let room = most - from - end - to_acts;
        // Give an explanation longer than two lines the full width of the card.
        let under = !acts.is_empty()
            && (room < text.min(READABLE)
                || update
                || message.stays() && (acts.len() > 1 || detail > 2. * room));
        // A short card keeps the full line for a playlist name. Close goes
        // down with the actions when they need a separate row.
        let close_below = under && !message.stays();
        let end = if close_below { 16. } else { end };
        let room = if under { most - from - end } else { room };
        let words = text.min(room);
        let lines = if message.wraps() {
            // The sentence gets three lines. Give the explanation up to two
            // and let a long name use what is left.
            let most = if message.whole { usize::MAX } else { 2 };
            let event = event.map_or(0., |event| detail_height(message, event, words, most));
            let left = if message.whole {
                most
            } else {
                3 - (event / second.line_height).ceil() as usize
            };
            [high(&message.thing, style, words, left), event]
        } else {
            [19., if event.is_some() { 18. } else { 0. }]
        };
        let tall = lines[0] + lines[1];
        let head = (tall + 19.).max(side + 2. * edge);
        let mut size = [from + words + end + if under { 0. } else { to_acts }, head];
        let at = (head - BUTTON) * 0.5;
        let mut places = Vec::new();
        if under {
            let reserve = if close_below { BUTTON + BETWEEN } else { 0. };
            // Tighten the buttons first. Keep the usual margins whenever
            // the two labels still fit beside each other.
            let room = most - 2. * edge - 4. - reserve;
            let trim = if update && beside > room {
                2. * PAD
            } else {
                0.
            };
            let edge = if update && beside - trim * acts.len() as f32 > room {
                4.
            } else {
                edge
            };
            let margins = 2. * edge + 4. + reserve;
            let room = most - margins;
            size[0] = size[0].max((beside + margins).min(most));
            if update {
                size[0] = most;
            }
            let right = size[0] - edge - 4. - reserve;
            // From the right, and as many as fit side by side.
            let mut x = right;
            let mut rows = 0.;
            for (wide, act) in acts.iter().zip(&message.acts).rev() {
                let wide = (wide - trim).min(room);
                if x < right && x - wide < edge {
                    (x, rows) = (right, rows + BUTTON + BETWEEN);
                }
                let left = if act.plain { edge + 4. } else { x - wide };
                places.push([left, head + rows, wide]);
                x -= wide + BETWEEN;
            }
            places.reverse();
            size[1] += rows + BUTTON + 12.;
        } else {
            let mut x = size[0] - end + 4. - beside;
            for wide in &acts {
                places.push([x, at, *wide]);
                x += wide + BETWEEN;
            }
        }
        Self {
            size,
            cover: [edge, ((head - side) * 0.5).min(14.), side],
            words: [from, (head - tall) * 0.5, words],
            lines,
            details: None,
            acts: places,
            close: [
                size[0] - BUTTON - 6.,
                if close_below { head } else { at.min(14.) },
            ],
        }
    }
}

/// The colours of what is no longer there.
pub(super) fn pale(pixels: &Pixels) -> Option<Pixels> {
    pixels.with_rgba(|w, h, bytes| {
        let mut bytes = bytes.to_vec();
        for dot in bytes.as_chunks_mut::<4>().0 {
            let grey =
                0.299 * f32::from(dot[0]) + 0.587 * f32::from(dot[1]) + 0.114 * f32::from(dot[2]);
            for part in &mut dot[..3] {
                *part = (grey + (f32::from(*part) - grey) * 0.35) as u8;
            }
        }
        Pixels::from_rgba(w, h, bytes)
    })
}

/// The check mark as far as it is drawn, on a grid of 12.
fn check(shape: Shape, drawn: f32, ink: Color) -> Shape {
    const FIRST: f32 = 0.33;
    let shape = shape.view_box(12., 12.);
    if drawn <= 0.02 {
        return shape;
    }
    let along = |from: [f32; 2], to: [f32; 2], k: f32| {
        let at = |i: usize| from[i] + (to[i] - from[i]) * k.clamp(0., 1.);
        format!("L{} {}", at(0), at(1))
    };
    let [a, b, c] = [[2.6, 6.4], [5., 8.7], [9.5, 3.6]];
    let mut path = format!("M{} {}{}", a[0], a[1], along(a, b, drawn / FIRST));
    if drawn > FIRST {
        path += &along(b, c, (drawn - FIRST) / (1. - FIRST));
    }
    shape.stroke_svg(&path, 1.9, LineCap::Round, ink)
}

/// A ring that is filled this far, from the top.
fn ring(shape: Shape, share: f32) -> Shape {
    let around = |share: f32| {
        let turn = share.clamp(0., 0.9999) * std::f32::consts::TAU;
        let (x, y) = (12. + 9. * turn.sin(), 12. - 9. * turn.cos());
        format!("M12 3A9 9 0 {} 1 {x} {y}", u8::from(share > 0.5))
    };
    let shape = shape.view_box(24., 24.);
    let shape = shape.stroke_svg(&around(1.), 2.5, LineCap::Butt, Color::WHITE.alpha(0.3));
    if share <= 0.01 {
        return shape;
    }
    shape.stroke_svg(&around(share), 2.5, LineCap::Round, Color::WHITE)
}

/// Draws one message on a card that is `whole` large in the end.
struct Face<'a> {
    s: &'a State,
    scene: &'a Scene,
    lay: Lay,
    whole: [f32; 2],
    /// It is the one that goes.
    last: bool,
}

impl Face<'_> {
    fn live<T: rune::live::LiveValue>(
        &self,
        value: impl Fn(&Moves) -> T + 'static,
    ) -> rune::Live<T> {
        let stage = &self.s.messages.stage;
        stage.followers.live(&stage.moves(), value)
    }

    /// Hangs it on the ground's left end, or on its right one.
    fn hung(&self, part: Part, right: bool, el: El) -> El {
        let ([w, h], [wide, high], last) = (self.whole, self.lay.size, self.last);
        let at = self.live(move |m| {
            let x = if right {
                (w + m.size[0]) * 0.5 - wide
            } else {
                (w - m.size[0]) * 0.5
            };
            let [dx, dy] = m.way(part, last);
            [x + dx, h - (m.size[1] + high) * 0.5 + dy]
        });
        el.live_offset(&at)
    }

    fn inked(&self, part: Part, el: El) -> El {
        let last = self.last;
        el.live_opacity(&self.live(move |m| m.ink(part, last)))
    }

    fn picture(&self) -> El {
        let look = &self.s.look;
        let message = &self.scene.message;
        let [x, y, side] = self.lay.cover;
        let mut base = el().absolute(x, y).size(side, side).a11y_hidden();
        if side == 0. {
            return base;
        }
        if message.small() {
            base = base.child(message.glyph.el(side, look.ink));
        } else if message.mark == Mark::Update {
            let logo = crate::ui::brand(32.);
            let tile = el().size(side, side).center().radius(8.).fill(look.tone);
            base = base.child(tile.child(logo));
        } else if message.covers.is_empty() {
            let tile = match message.glyph {
                Glyph::Note => cover::cover(look, side, None),
                glyph => el()
                    .size(side, side)
                    .center()
                    .fill(look.tone)
                    .child(glyph.el(20., look.ink)),
            };
            base = base.child(tile.radius(CORNER));
        }
        for (i, picture) in message.covers.iter().enumerate().rev() {
            let (out, small, clear) = BEHIND[i];
            let corner = if picture.round { side * 0.5 } else { CORNER };
            let clear = if message.mark == Mark::Gone {
                0.55
            } else {
                clear
            };
            let mut picture = el()
                .absolute(0., 0.)
                .size(side, side)
                .radius(corner)
                .fill(look.no_cover)
                .pixels(&picture.pixels)
                .border(1., look.edge.unwrap_or(look.rim))
                .opacity(clear);
            if i > 0 {
                let last = self.last;
                let from = self.live(move |m| [out * m.spread(last), 0.]);
                let scale = self.live(move |m| 1. - (1. - small) * m.spread(last));
                picture = picture.live_offset(&from).live_scale(&scale);
            }
            base = base.child(picture);
        }
        self.inked(Part::Cover, self.hung(Part::Cover, false, base))
    }

    /// What the cover says of it.
    fn mark(&self) -> Option<El> {
        let look = &self.s.look;
        let message = &self.scene.message;
        let [x, y, side] = self.lay.cover;
        let (stage, last) = (&self.s.messages.stage, self.last);
        let mark = match message.mark {
            Mark::Done if !message.covers.is_empty() || message.glyph == Glyph::Note => {
                let ink = look.on_solid;
                let shape = move |m: &Moves, shape| check(shape, m.tick(last)[1], ink);
                let line = stage.followers.shape(&stage.moves(), shape);
                let at = side + 5. - TICK;
                let round = |size: f32, ground| {
                    let at = (TICK - size) * 0.5;
                    el().absolute(at, at)
                        .size(size, size)
                        .radius(size * 0.5)
                        .fill(ground)
                };
                el().absolute(x + at, y + at)
                    .size(TICK, TICK)
                    .live_scale(&self.live(move |m| m.tick(last)[0].max(0.01)))
                    .child(round(TICK + 4., look.notice))
                    .child(round(TICK, look.solid))
                    .child(canvas_live(&line).absolute(3., 3.).size(12., 12.))
            }
            Mark::Part(..) => {
                let line = move |m: &Moves, shape| ring(shape, m.ring(last));
                let line = stage.followers.shape(&stage.moves(), line);
                el().absolute(x, y)
                    .size(side, side)
                    .center()
                    .radius(CORNER)
                    .fill(Color::BLACK.alpha(0.467))
                    .child(canvas_live(&line).size(24., 24.))
            }
            _ => return None,
        };
        let mark = self.hung(Part::Cover, false, mark.a11y_hidden());
        Some(self.inked(Part::Mark, mark))
    }

    fn words(&self) -> Vec<El> {
        let look = &self.s.look;
        let message = &self.scene.message;
        let [x, y, wide] = self.lay.words;
        let [first, second] = self.lay.lines;
        let line = |part, value: &str, style: TextStyle, ink, top, high: f32| {
            let line = text(value).font(style).color(ink).w_full();
            let line = if message.mark == Mark::Update {
                line.wrap_anywhere()
            } else {
                line
            };
            let lines = (high / style.line_height).ceil() as usize;
            let line = if lines > 1 {
                line.max_lines(lines)
            } else {
                line.truncate()
            }
            .help_when_truncated(value);
            let line = row().absolute(x, top).size(wide, high).child(line);
            self.inked(part, self.hung(part, false, line))
        };
        let thing = line(
            Part::Thing,
            &message.thing,
            title(message),
            look.ink,
            y,
            first,
        );
        let event = message.event.as_deref().map(|event| {
            let style = Type::SecondLine.style();
            if let Some([left, top, width, height]) = self.lay.details {
                let key = if self.last {
                    "said-details"
                } else {
                    "notice-details"
                };
                let detail = crate::ui::plain_scroll(key)
                    .absolute(left, top)
                    .size(width, height)
                    .scroll_fade(rune::ScrollFade::strength((height / 6.).min(12.)))
                    .child(
                        text(event)
                            .font(style)
                            .color(look.ink2)
                            .w_full()
                            .wrap_anywhere(),
                    );
                return self.inked(Part::Event, self.hung(Part::Event, false, detail));
            }
            line(Part::Event, event, style, look.ink2, y + first, second)
        });
        [Some(thing), event].into_iter().flatten().collect()
    }

    fn acts(&self) -> Vec<El> {
        let look = &self.s.look;
        let message = &self.scene.message;
        let id = self.scene.id;
        let mut all = Vec::new();
        for (i, (act, [x, y, wide])) in message.acts.iter().zip(&self.lay.acts).enumerate() {
            let last = ["said-act-0", "said-act-1", "said-act-2"][i.min(2)];
            let say = Say::new(if self.last { last } else { act.key }, &act.name);
            let button = if act.plain {
                button::words(Inks::plain(look), look, say, false)
            } else if message.mark == Mark::Update {
                button::pill(look, say, act.strong, None).px(14. - PAD)
            } else {
                button::pill(look, say, act.strong, None)
            };
            let button = button.w(*wide).h(BUTTON);
            let button = if self.last {
                button
            } else {
                button.on_aimed_press(target, move |s: &mut State, _| press(s, id, i))
            };
            all.push((button.absolute(*x, *y), !act.plain));
        }
        if let Some(key) = message.close {
            let [x, y] = self.lay.close;
            let name = self.s.tr(if message.mark == Mark::Update {
                "Later"
            } else {
                "Close"
            });
            let say = Say::new(if self.last { "said-close" } else { key }, &name);
            let (spot, never) = (button::Spot::Head, button::On::Never);
            let button = button::round(look, Inks::plain(look), spot, say, Glyph::Close, never)
                .size(BUTTON, BUTTON);
            let button = if self.last {
                button
            } else {
                button.on_aimed_press(target, move |s: &mut State, _| close(s, id))
            };
            // A recalled update starts on its safe action. Tab then reaches
            // the release notes and the installer in reading order.
            let at = if message.mark == Mark::Update {
                0
            } else {
                all.len()
            };
            all.insert(at, (button.absolute(x, y), true));
        }
        let place = |(button, right): (El, bool)| {
            let button = row().absolute(0., 0.).size(0., 0.).child(button);
            self.inked(Part::Acts, self.hung(Part::Acts, right, button))
        };
        all.into_iter().map(place).collect()
    }

    fn draw(&self) -> El {
        let [w, h] = self.whole;
        let words = self.live(Moves::words);
        let face = el().absolute(0., 0.).size(w, h).live_opacity(&words);
        let face = face
            .child(self.picture())
            .children(self.mark())
            .children(self.words())
            .children(self.acts());
        if self.last {
            face.key("said-last").a11y_hidden().inert()
        } else {
            face.key("said")
        }
    }
}

/// What a pointer or the keyboard on it does: it stays, and then it has all of its time
/// again.
fn hold(s: &mut State, which: usize, on: bool, tx: &mut rune::Tx) {
    s.messages.held[which] = on;
    tx.live_only();
    tx.request_poll();
}

/// The card in a window whose bar is `room` away.
pub(crate) fn view(s: &State, room: Room) -> Option<El> {
    let messages = &s.messages;
    let stage = &messages.stage;
    let resized = messages.room.replace(room) != room;
    stage.followers.clear();
    let now = stage.now.as_ref()?;
    let lay = Lay::in_room(&now.message, room, super::lift(s));
    let [w, h] = lay.size;
    if resized {
        stage.fit(lay.size);
    }
    let face = Face {
        s,
        scene: now,
        lay,
        whole: [w, h],
        last: false,
    };
    let ground = floating(
        &s.look,
        el().fill(s.look.notice).radius(radius::SURFACE).hit(),
    );
    let shape = face.live(move |m| {
        let [wide, high] = m.size;
        [(w - wide) * 0.5, h - high, wide, high]
    });
    let ground = ground.absolute(0., 0.).size(w, h).live_rect(&shape);
    let last = stage.before.as_ref().map(|before| {
        let lay = Lay::in_room(&before.message, room, super::lift(s));
        Face {
            s,
            scene: before,
            lay,
            whole: [w, h],
            last: true,
        }
        .draw()
    });
    let card = el()
        .key(KEY)
        .role("group")
        .label(now.message.sentence())
        .absolute((room.middle - w * 0.5).round(), room.foot - h)
        .size(w, h)
        .live_offset(&face.live(|m| [0., m.down()]))
        .live_scale(&face.live(Moves::scale))
        .live_opacity(&face.live(Moves::ground))
        .on_hover_change(|s: &mut State, over, tx| hold(s, 0, over, tx))
        .on_focus_within_change(|s: &mut State, within, tx| hold(s, 1, within, tx))
        .child(ground)
        .children(last)
        .child(face.draw());
    let card = match now.message.close {
        Some(_) => {
            let id = now.id;
            card.on_key_preview(move |s: &mut State, event: &KeyEvent, _| {
                let escape = event.key == Key::Escape && event.mods.is_empty();
                if escape {
                    close(s, id);
                }
                escape
            })
        }
        None => card,
    };
    Some(if stage.open { card } else { card.inert() })
}
