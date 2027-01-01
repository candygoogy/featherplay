//! Songs, cards, the heads above them, and what stands there when there is
//! nothing yet or nothing at all.

use std::ops::Range;

use rune::Span;

use super::*;
use crate::playing::Seen;
use crate::ui::tokens::{height, radius, space, width};

pub(crate) fn shelf_arrow(
    s: &State,
    key: &str,
    forward: bool,
    enabled: bool,
    press: impl Fn(&mut State, &mut rune::Tx) + 'static,
) -> El {
    use crate::ui::Icon;
    let (label, icon) = if forward {
        ("Scroll right", Icon::Forward)
    } else {
        (/* tr */ "Scroll left", Icon::Back)
    };
    let t = &s.theme;
    let button = keeps(crate::ui::target(t, key, &s.tr(label)), key)
        .size(40., 40.)
        .center()
        .radius(20.)
        .disabled(!enabled)
        .focusable(enabled);
    let icon = icon.element(18., t.text);
    // Keep the circle in place while its fill fades at the end of a turn.
    let face = row().size(32., 32.).radius(16.).center();
    if !enabled {
        return button.child(face.child(icon.opacity(0.42)));
    }
    // Only the inner circle lights up. Keep all 40 points clickable.
    let face = face
        .fill(t.hover)
        .group_press()
        .press_fill(t.pressed())
        .child(icon);
    let button = button.press_group().on_press(press);
    if t.hover_held {
        return motion::press(button.child(face), 0.96);
    }
    felt(button.child(face.group_fill(t.selected())), 0.96)
}

/// The room outside the first and last whole cards of a shelf. A page
/// still turns by whole cards. Only the window onto them is wider.
#[derive(Default)]
pub(crate) struct ShelfEdges {
    pub left: f32,
    pub right: f32,
    pub extra: f32,
    pub share: Option<rune::Live<f32>>,
}

impl ShelfEdges {
    pub fn span(&self, width: f32) -> f32 {
        self.left + width + self.right + self.extra
    }

    /// Fade what's beyond the page, including its captions, into whatever
    /// is behind it. At either end there's only empty padding under the mask.
    pub fn window(&self, el: El, reach: f32, continues: bool) -> El {
        let el = match &self.share {
            // While a panel moves, even a shelf that will fit can be cut.
            Some(share) => el.origin(0., 0.5).live_w_frac(share),
            None if !continues => return el.clip_soft(0.),
            None => el,
        };
        let fade = |room: f32| (room - reach - 4.).max(0.);
        el.clip_fade(fade(self.left), 0., fade(self.right), 0.)
    }
}

/// How it is with a song, or with what was started from a page (`crate::playing`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Now {
    #[default]
    No,
    /// Pressed, and not to be heard yet.
    Starting,
    Playing,
    Paused,
    /// It couldn't start.
    Failed,
}

/// Beside a small cover, which has no room for the sign.
pub(crate) fn dot(look: &Look, now: Now) -> El {
    let base = el().size(6., 6.).radius(3.);
    match now {
        Now::No | Now::Failed => base,
        Now::Starting | Now::Playing => base.fill(look.accent),
        Now::Paused => base.border(1.5, look.accent),
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Song<'a> {
    pub title: &'a str,
    pub by: &'a str,
    pub time: &'a str,
    /// Its place on an album, which stands where the cover would.
    pub number: Option<u32>,
    pub playing: Option<&'a Seen>,
    /// What that says in place of `by` (`playing::says`).
    pub said: &'a str,
    /// Picked, together with others or alone.
    pub chosen: bool,
    pub liked: bool,
    /// Its buttons stay without the pointer (`keeps`).
    pub held: bool,
}

/// A text with what was looked for in it bold and in the accent.
pub(crate) fn lit(look: &Look, text: El, found: &[Range<usize>]) -> El {
    if found.is_empty() {
        return text;
    }
    let span = |at: &Range<usize>| Span::new(at.start, at.end).bold().color(look.accent);
    text.spans(found.iter().map(span).collect::<Vec<_>>())
}

/// The page owns the action on the cover or number and any extra columns.
/// The time and hover buttons keep their places when a column disappears.
#[derive(Default)]
pub(crate) struct SongSlots<'a> {
    pub play: Option<El>,
    /// A broadcast uses the space of the time and the hidden actions.
    pub status: Option<El>,
    pub wide: bool,
    pub columns: Option<El>,
    pub title: Option<El>,
    /// Where in the title and in the line under it stands what was looked for.
    pub found: [&'a [Range<usize>]; 2],
    /// Add and Like. A shelf plays on press and only shows More.
    pub actions: Option<[El; 2]>,
}

pub(crate) const VIDEO_WIDTH: f32 = 72.;
/// At the right edge, More takes the place of the time on hover.
pub(crate) const TIME: f32 = 52.;
pub(crate) const ACTION: f32 = 32.;

pub(crate) fn song_with(
    look: &Look,
    say: Say<'_>,
    of: Song<'_>,
    cover: Option<El>,
    more: El,
    slots: SongSlots<'_>,
) -> El {
    let live = !matches!(say.can, Can::No(_));
    let at = say.key;
    let tall = if of.number.is_some() {
        height::ALBUM_SONG
    } else {
        height::SONG
    };
    let (ink, ink2) = if live {
        (look.ink, look.ink2)
    } else {
        (look.ink3, look.ink3)
    };
    let response = motion::fade(motion::HOVER);
    let mut base = target(look, say, true)
        .w_full()
        .h(tall)
        .radius(radius::ROW)
        .a11y_selected(of.chosen)
        .hover_group()
        .hover_motion(response, response);
    if of.chosen {
        base = base.fill(look.tone);
        if let Some(edge) = look.edge {
            base = base.border(1., edge);
        }
    } else if live {
        base = base.hover_fill(look.hover);
    }
    let art = width::ROW_COVER;
    let shown = |el: El| {
        if live {
            el.group_opacity(0., 1.)
        } else {
            el.opacity(0.)
        }
    };
    let tool = |el: El| if of.held { el } else { shown(el) };
    let width = if slots.wide { VIDEO_WIDTH } else { art };
    let lead = slots.play.unwrap_or_else(el).size(width, art).center();
    let shelf = slots.actions.is_none();
    let lead = if shelf {
        lead
    } else {
        lead.hover_group()
            .press_group()
            .hover_motion(response, response)
    };
    let now = crate::playing::state(of.playing);
    let mark = if !shelf && matches!(now, Now::Starting | Now::Playing) {
        Glyph::Pause
    } else {
        Glyph::Play
    };
    let lead = match (of.number, cover) {
        (Some(n), _) => {
            let number = crate::ui::figures::label(&n.to_string(), Type::SecondLine, ink2);
            let number = if live {
                number.group_opacity(1., 0.)
            } else {
                number
            };
            let play = shown(mark.el(18., look.ink)).absolute(11., 11.);
            match of.playing {
                Some(sign) => lead
                    .child(sign.beneath(number))
                    .child(sign.plain(at, art))
                    .child(sign.tool(art, play)),
                None => lead.child(number).child(play),
            }
        }
        (None, cover) => {
            let play = el()
                .absolute(0., 0.)
                .size(width, art)
                .radius(radius::cover(art))
                .fill(Color::BLACK.alpha(166. / 255.))
                .group_press()
                .press_fill(Color::BLACK.alpha(224. / 255.))
                .center()
                .child(mark.el(18., Color::WHITE));
            let cover = cover.unwrap_or_else(|| super::cover::cover(look, art, None));
            let lead = lead.child(cover.opacity(if live { 1. } else { 0.4 }));
            let play = shown(play);
            match of.playing {
                // A press here only starts the song again. Play under the pointer, which is
                // still there after the first press, would say that nothing plays.
                Some(sign) if shelf && matches!(now, Now::Starting | Now::Playing) => {
                    lead.child(sign.over(at, look, art, radius::cover(art), false))
                }
                Some(sign) => lead
                    .child(
                        sign.over(at, look, art, radius::cover(art), live)
                            .w(width)
                            .center(),
                    )
                    .child(sign.tool(art, play).w(width)),
                None => lead.child(play),
            }
        }
    };
    let sign = of.playing.filter(|_| live);
    let title = slots
        .title
        .unwrap_or_else(|| super::say(of.title, Type::RowTitle, ink));
    let title = lit(look, title, slots.found[0]);
    let title = match sign {
        Some(sign) => sign.title(title),
        None => title,
    };
    let mut told = col().grow(1.).min_w(0.).child(
        title
            .key("song-title")
            .help_when_truncated(of.title)
            .a11y_hidden(),
    );
    let (by, found) = match say.can {
        Can::No(why) => (why, &[][..]),
        _ => (of.by, slots.found[1]),
    };
    if !by.is_empty() {
        let text = super::say(by, Type::SecondLine, ink2);
        let by = lit(look, text, found).help_when_truncated(by).a11y_hidden();
        told = told.child(match sign {
            Some(sign) => sign.second(look, of.said, by),
            None => by,
        });
    }
    let base = base
        .px(space::ROW_REACH)
        .gap(12.)
        .justify_start()
        .child(lead)
        .child(told)
        .children(slots.columns);
    let Some([add, like]) = slots.actions else {
        // The words may go on to the button's own edge.
        return base.child(
            el().size(ACTION, ACTION)
                .ml(-12.)
                .child(tool(el().child(more))),
        );
    };
    let station = slots.status.is_some();
    let extra = if station { 2. * ACTION } else { 0. };
    let time = slots.status.unwrap_or_else(|| {
        text(of.time)
            .font(crate::ui::figures::style(Type::SecondLine.style()))
            .color(ink2)
            .a11y_hidden()
    });
    let time = row()
        .key("song-time")
        .absolute(-extra, 0.)
        .size(TIME + extra, ACTION)
        .center_y()
        .justify_end()
        .child(time);
    let time = if of.held {
        time.opacity(0.)
    } else if live {
        time.group_opacity(1., 0.)
    } else {
        time
    };
    let like = if of.liked {
        el().child(like)
    } else {
        tool(el().child(like))
    };
    let end = row()
        .size(TIME + 2. * ACTION, ACTION)
        .justify_end()
        .children((!station).then(|| tool(el().child(add))))
        .child(like)
        .child(
            el().size(TIME, ACTION).child(time).child(tool(
                el().key("song-more")
                    .absolute(TIME - ACTION, 0.)
                    .child(more),
            )),
        );
    base.child(end)
}

/// What a cover stands for shows in its corners.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Frame {
    #[default]
    Square,
    /// An artist, with the words in the middle.
    Round,
    /// A podcast.
    Soft,
}

impl Frame {
    pub(crate) fn corner(self, side: f32) -> f32 {
        match self {
            Self::Square => radius::cover(side),
            Self::Round => side * 0.5,
            Self::Soft => side * 0.14,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Card<'a> {
    pub side: f32,
    pub frame: Frame,
    pub playing: Option<&'a Seen>,
    pub by: &'a str,
    /// Quieter, at the end of that line.
    pub end: &'a str,
    /// Without a second line, where every card would say the same.
    pub short: bool,
    /// Where in its name and in `by` stands what was looked for.
    pub found: [&'a [Range<usize>]; 2],
    /// While cards are picked, whether this one is.
    pub picked: Option<bool>,
}

/// How tall the words under a cover are.
pub(crate) fn card_text(short: bool) -> f32 {
    height::CARD_TEXT - if short { 22. } else { 0. }
}

/// Two buttons side by side have to fit the smallest card.
fn over_sides(side: f32) -> (f32, f32) {
    if side < 100. { (32., 28.) } else { (40., 36.) }
}

pub(crate) fn black() -> Color {
    Color::srgb(0x111112)
}

/// A round button over a cover. The keyboard has the same on what it lies over.
pub(crate) fn over(say: Say<'_>, side: f32, fill: Color, ink: Color, glyph: Glyph) -> El {
    let base = row()
        .key(say.key)
        .role("button")
        .label(say.name)
        .hit()
        .center()
        .size(side, side)
        .radius(side * 0.5)
        .fill(fill)
        .child(glyph.el((side * 0.5).round(), ink));
    let scale = if glyph == Glyph::Play { 0.94 } else { 0.92 };
    motion::press(base, scale)
        .focusable(false)
        .focus_group_item(false)
        .help(say.name)
}

/// Play on a card whose cover is `side` wide.
pub(crate) fn card_play(say: Say<'_>, side: f32) -> El {
    over(say, over_sides(side).0, Color::WHITE, black(), Glyph::Play)
}

pub(crate) fn card_more(say: Say<'_>, side: f32) -> El {
    let fill = black().alpha(0.56);
    over(say, over_sides(side).1, fill, Color::WHITE, Glyph::More)
}

/// The record behind the cover of what plays.
fn disc(side: f32) -> El {
    let round = (side * 0.95).round();
    let inset = (side - round) * 0.5;
    el().absolute(inset + (side * 0.09).round(), inset)
        .size(round, round)
        .radius(round * 0.5)
        .fill(Color::srgb(0x19191b))
        .border(1., Color::WHITE.alpha(0.24))
        .inert()
        .a11y_hidden()
}

/// Over a cover while cards are picked: a ring in its corner, and round the
/// whole of it once it is one of them.
fn picked(look: &Look, side: f32, frame: Frame, on: bool) -> El {
    let at = if frame == Frame::Round {
        (side * 0.08).round()
    } else {
        8.
    };
    let ring = row()
        .absolute(at, at)
        .size(24., 24.)
        .radius(12.)
        .center()
        .border(1.5, Color::WHITE);
    let ring = if on {
        ring.fill(Color::WHITE).child(Glyph::Check.el(16., black()))
    } else {
        ring.fill(Color::BLACK.alpha(0.56))
    };
    let mut base = el().absolute(0., 0.).size(side, side).inert();
    if on {
        base = base.child(
            el().absolute(-3., -3.)
                .size(side + 6., side + 6.)
                .radius(frame.corner(side) + 3.)
                .border(3., look.ink),
        );
    }
    base.child(ring)
}

/// A cover with a name under it. Play and More come over the dark foot of the
/// cover with the pointer or the keyboard.
pub(crate) fn card(
    look: &Look,
    say: Say<'_>,
    of: Card<'_>,
    cover: El,
    play: Option<El>,
    more: El,
    mark: impl FnOnce(El) -> El,
) -> El {
    let Card { side, frame, .. } = of;
    let live = !matches!(say.can, Can::No(_));
    let round = frame == Frame::Round;
    let (ink, ink2) = if live {
        (look.ink, look.ink2)
    } else {
        (look.ink3, look.ink3)
    };
    let mut art = el().key("card-cover").size(side, side);
    if crate::playing::state(of.playing) == Now::Playing
        && frame == Frame::Square
        && look.edge.is_none()
    {
        art = art.child(disc(side));
    }
    art = art.child(cover.opacity(if live { 1. } else { 0.4 }));
    if live {
        art = art.child(super::cover::pressed(
            look,
            (side, side),
            frame.corner(side),
        ));
    }
    let (big, small) = over_sides(side);
    let (x, y) = if round {
        (((side - big) * 0.5).round(), (side * 0.9 - big).round())
    } else {
        (side - big - 8., side - big - 8.)
    };
    // Play goes over the sign, except while it says that a press was taken.
    let sign = of.playing.filter(|_| of.picked.is_none());
    let covers = sign.is_some_and(Seen::covers);
    let mut sign = sign.map(|sign| sign.round(say.key, big).absolute(x, y));
    if !covers {
        art = art.children(sign.take());
    }
    if let Some(on) = of.picked {
        art = art.child(mark(picked(look, side, frame, on)));
    } else if say.can == Can::Yes {
        let at = if round {
            (x + big + 6., y + (big - small) * 0.5)
        } else {
            (8., side - small - 10.)
        };
        let foot = el()
            .absolute(0., 0.)
            .size(side, side)
            .radius(frame.corner(side))
            .linear_gradient(
                std::f32::consts::PI,
                [
                    (0.6, Color::BLACK.alpha(0.)),
                    (1., Color::BLACK.alpha(0.42)),
                ],
            )
            .inert();
        let mut over = el().absolute(0., 0.).size(side, side).child(foot);
        if let Some(play) = play {
            over = over.child(play.absolute(x, y));
        }
        over = over.child(more.absolute(at.0, at.1));
        art = art.child(over.key("card-tools").group_opacity(0., 1.));
    }
    art = art.children(sign);
    let line = || {
        let line = row().w_full().h(20.).gap(8.).center_y();
        if round { line.justify_center() } else { line }
    };
    let name = lit(look, super::say(say.name, Type::RowTitle, ink), of.found[0]);
    let name = match of.playing.filter(|_| live) {
        Some(sign) => sign.title(name),
        None => name,
    };
    let name = line().child(name.shrink().help_when_truncated(say.name).a11y_hidden());
    let mut words = col().w_full().pt(10.).gap(2.).child(name);
    if !of.short {
        let by = lit(look, super::say(of.by, Type::SecondLine, ink2), of.found[1])
            .shrink()
            .help_when_truncated(of.by)
            .a11y_hidden();
        words = words.child(if of.end.is_empty() {
            line().child(by)
        } else {
            let end = crate::ui::figures::label(of.end, Type::SecondLine, look.ink3).a11y_hidden();
            line().child(by.grow(1.).min_w(0.)).child(end)
        });
    }
    let response = motion::fade(motion::HOVER);
    target(look, say, false)
        .hover_group()
        .press_group()
        .hover_motion(response, response)
        .w(side)
        .h(side + card_text(of.short))
        .radius(radius::cover(side))
        .items_start()
        .justify_start()
        .child(col().w(side).child(art).child(words))
}

/// A quiet button of the tools, with a word where there is room for one.
pub(crate) fn tool(look: &Look, of: Say<'_>, glyph: Glyph, word: Option<&str>, open: bool) -> El {
    let ink = if open { look.ink } else { look.ink2 };
    let mut base = target(look, of, false)
        .h(36.)
        .radius(radius::control(36.))
        .child(glyph.el(20., ink).group_color(look.ink));
    base = match word {
        Some(word) => base
            .px(8.)
            .gap(8.)
            .child(say(word, Type::Button, ink).group_color(look.ink)),
        None => base.w(36.),
    };
    if open {
        base = base.fill(look.tone);
    }
    let base = felt(base, 0.92).hover_fill(look.hover).help(of.name);
    if of.hint.is_empty() {
        base
    } else {
        super::keys::help(base, of.hint)
    }
}

/// Above a shelf or a list, with its buttons right after the words.
pub(crate) fn head(look: &Look, title: &str, buttons: Vec<El>) -> El {
    let name = say(title, Type::Section, look.ink)
        .shrink()
        .role("heading")
        .label(title);
    row()
        .w_full()
        .h(32.)
        .gap(4.)
        .center_y()
        .child(row().pr(6.).shrink().child(name))
        .children(buttons)
}

/// Nothing here: what would be, and the one way to get it.
pub(crate) fn empty(look: &Look, title: &str, line: &str, action: El) -> El {
    col()
        .max_w(400.)
        .items_start()
        .child(
            words(title, Type::Empty, look.ink)
                .role("heading")
                .label(title),
        )
        .child(words(line, Type::Text, look.ink2).pt(6.))
        .child(row().pt(16.).child(action))
}

pub(crate) fn bar(look: &Look, w: f32, h: f32) -> El {
    let base = el().size(w, h).radius(5.).fill(look.still).a11y_hidden();
    match look.edge {
        Some(edge) => base.border(1., edge),
        None => base,
    }
}

/// Keeps a song's place while it loads. Nothing in it moves. `nth` varies the
/// lengths, so a list does not look like a table.
#[cfg(feature = "probe")]
pub(crate) fn song_place(look: &Look, nth: usize) -> El {
    row_place(look, nth, Some(width::ROW_COVER), height::SONG).w_full()
}

/// Up next and Related use smaller covers and keep the reach inside the row. The
/// time ends at `end` from the right.
pub(crate) fn queue_place(look: &Look, nth: usize, side: f32, high: f32, end: f32) -> El {
    row_place(look, nth, Some(side), high).w_full().pr(end)
}

/// How many rows stand in `room`, so that a list that loads fills the window
/// and doesn't scroll.
pub(crate) fn fits(room: f32, row: f32) -> usize {
    ((room / row) as usize).clamp(3, 60)
}

/// A list and its tools, for as far as `room` goes.
pub(crate) fn collection_places(look: &Look, album: bool, room: f32) -> El {
    let tools = row()
        .w_full()
        .h(height::LIST_HEAD)
        .center_y()
        .gap(8.)
        .child(bar(look, 64., 11.))
        .child(bar(look, 96., 10.))
        .child(el().grow(1.))
        .child(bar(look, 40., 10.));
    let rows = song_places(look, album, room - height::LIST_HEAD);
    let places = col().w_full().a11y_hidden().inert();
    places.child(tools).child(rows)
}

/// The rows of it alone, under tools that are there.
pub(crate) fn song_places(look: &Look, album: bool, room: f32) -> El {
    row_places(look, (!album).then_some(width::ROW_COVER), room)
}

pub(crate) fn video_places(look: &Look, room: f32) -> El {
    row_places(look, Some(VIDEO_WIDTH), room)
}

fn row_places(look: &Look, cover: Option<f32>, room: f32) -> El {
    let high = if cover.is_some() {
        height::SONG
    } else {
        height::ALBUM_SONG
    };
    // With a width of their own the rows would end short of the times by twice the reach.
    let rows = (0..fits(room, high)).map(|i| row_place(look, i, cover, high).mx(-space::ROW_REACH));
    col().w_full().a11y_hidden().inert().children(rows)
}

/// A grid of cards for as far as `room` goes, `down` from row to row. The last
/// row can be cut off by the end of the window, as the cards that come will be.
pub(crate) fn grid_places(
    look: &Look,
    (side, down): (f32, f32),
    (columns, gap): (usize, f32),
    frame: Frame,
    room: f32,
) -> El {
    let rows = ((room / down).ceil() as usize).clamp(1, 12);
    let high = room.clamp(down, rows as f32 * down);
    let grid = col().h(high).clip_y().a11y_hidden().inert();
    grid.children((0..rows).map(|_| {
        let cards = (0..columns).map(|_| card_place(look, side, frame).shrink_by(0.));
        row()
            .h(down)
            .shrink_by(0.)
            .items_start()
            .gap(gap)
            .children(cards)
    }))
}

fn row_place(look: &Look, nth: usize, cover: Option<f32>, high: f32) -> El {
    let long = [168., 132., 196., 150., 118.][nth % 5];
    let base = row().px(space::ROW_REACH).gap(12.).center_y();
    let base = if let Some(cover) = cover {
        let short = [96., 118., 84., 104., 72.][nth % 5];
        let side = cover.min(width::ROW_COVER);
        base.h(high)
            .a11y_hidden()
            .child(bar(look, cover, side).radius(radius::cover(side)))
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(8.)
                    .child(bar(look, long, 11.).max_w_full())
                    .child(bar(look, short, 9.).max_w_full()),
            )
    } else {
        // Album rows start with a track number.
        base.h(high)
            .child(
                row()
                    .w(width::ROW_COVER)
                    .center()
                    .child(bar(look, 10., 10.)),
            )
            .child(bar(look, long, 11.).shrink())
            .child(el().grow(1.))
    };
    base.child(bar(look, 32., 10.))
}

/// The same for a card.
pub(crate) fn card_place(look: &Look, side: f32, frame: Frame) -> El {
    let name = bar(look, side * 0.72, 11.);
    let mut base = col()
        .size(side, side + card_text(false))
        .a11y_hidden()
        .child(bar(look, side, side).radius(frame.corner(side)))
        .child(col().pt(15.).child(name));
    if frame == Frame::Round {
        base = base.items_center();
    }
    base.child(col().pt(11.).child(bar(look, side * 0.5, 9.)))
}
