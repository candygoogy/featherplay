use std::borrow::Cow;

use featherplay_core::model::VideoType;
use featherplay_core::{i18n, text::plain, tr, trn};
use featherplay_ytm::HomeItem;
use rune::{Color, El, Family, Key, KeyEvent, Live, LiveRegion, Shape, Span, TextStyle, Tx};
use rune::{canvas_live, col, el, row, text, text_input};

use super::{Command, How, Input, Rows, Status, Target};
use crate::search::query;
use crate::ui::look::Look;
use crate::ui::motion::{Followers, Swell, Trail, speed};
use crate::ui::parts::button::{self, On, Spot};
use crate::ui::parts::{self, Glyph, Inks, Say, felt, target};
use crate::ui::small::{self, RISE, Tone};
use crate::ui::tokens::{Type, radius};
use crate::ui::{Theme, font, motion, plain_scroll};

const FIELD: f32 = 70.;
const FOOT: f32 = 58.;
/// The list stands this far in, and a row's own content further.
const INSET: f32 = 10.;
const PAD: f32 = 12.;
/// Every text begins here.
const TEXT: f32 = 76.;
/// The middle of what stands before it.
const MARK: f32 = 42.;
/// From this many choices on they stand closer together.
const MANY: usize = 7;
const TELL: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"quictell"));
/// The rest after the last letter before the results are counted aloud.
const RESTS: f64 = 0.8;
/// How clear the rows for fewer letters are.
const WAITS: f32 = 0.8;

/// How high the box is with all the rows that it can have, and a song.
#[cfg(any(test, not(feature = "probe")))]
const TALLEST: f32 = 527.;
/// What it keeps from the edges of the screen.
#[cfg(any(test, not(feature = "probe")))]
const GAP: f32 = 8.;
/// It never gets lower than this.
#[cfg(any(test, not(feature = "probe")))]
const LEAST: f32 = FIELD + FOOT + 68.;

/// How far under the top of a screen the box stands, and how high it may be, in
/// its own points. `over` shrinks before the list has to scroll. The box is
/// measured with all its rows, so that it stays where it opens.
#[cfg(any(test, not(feature = "probe")))]
pub(super) fn stands(work: f32, over: f32, zoom: f32) -> (f32, f32) {
    let over = over.min((work - TALLEST * zoom - GAP).max(GAP));
    (over, ((work - over - GAP) / zoom).max(LEAST))
}

/// Where everything in the list is.
struct Places {
    /// The top and the height of each choice.
    rows: Vec<[f32; 2]>,
    /// A line over the choices, and one over the searches.
    head: Option<f32>,
    searches: Option<f32>,
    note: Option<f32>,
    end: f32,
}

const NOTE: f32 = 82.;

fn places(rows: &Rows) -> Places {
    let results = rows.music.results.len();
    let many = rows.count() >= MANY;
    let head = if many { 25. } else { 31. };
    let mut y = FIELD;
    let mut take = |height: f32| {
        let top = y;
        y += height;
        top
    };
    let note = (matches!(rows.status, Status::Offline | Status::Empty)
        || rows.status == Status::Recent && results == 0)
        .then(|| take(NOTE));
    let headed = rows.status == Status::Waiting || rows.status == Status::Recent && results > 0;
    let top = headed.then(|| take(head));
    let mut all: Vec<_> = (0..results)
        .map(|i| {
            let height = match rows.status {
                Status::Results if i == 0 => 68.,
                _ if many => 50.,
                _ => 54.,
            };
            [take(height), height]
        })
        .collect();
    let queries = rows.music.queries.len();
    let searches = (queries > 0 && results > 0).then(|| take(head));
    let height = if many { 32. } else { 36. };
    all.extend((0..queries).map(|_| [take(height), height]));
    Places {
        rows: all,
        head: top,
        searches,
        note,
        end: y + INSET,
    }
}

/// What moves between two views.
#[derive(Clone, Copy)]
struct At {
    open: f32,
    /// The ground of the choice: its top, its height and how far it is there.
    pick: [f32; 3],
    /// How far the foot has the next song's colour.
    way: f32,
    /// How clear the rows are.
    clear: f32,
}

#[derive(Default)]
pub(super) struct Moves {
    followers: Followers<At>,
    began: bool,
    open: Swell,
    y: Trail,
    h: Trail,
    pick: Swell,
    way: Swell,
    clear: Swell,
    revision: u64,
    foot: Option<Color>,
    last: Option<Color>,
}

impl Moves {
    /// Whether any of the box is still to be seen.
    #[cfg(feature = "probe")]
    pub(super) fn shown(&self) -> bool {
        self.open.value() > 0.
    }

    fn at(&self) -> At {
        At {
            // A window without a clock shows what it would come to.
            open: if self.began { self.open.value() } else { 1. },
            pick: [self.y.value(), self.h.value(), self.pick.value()],
            way: self.way.value(),
            clear: if self.began { self.clear.value() } else { 1. },
        }
    }

    pub(super) fn poll(
        &mut self,
        input: &PickAt,
        foot: Color,
        open: bool,
        still: bool,
        tx: &mut Tx,
    ) -> bool {
        let now = tx.clock();
        let first = !std::mem::replace(&mut self.began, true);
        small::reveal(&mut self.open, open, (&*tx).into());
        let fresh = first || self.revision != input.revision;
        self.revision = input.revision;
        if let Some([y, h]) = input.place {
            // A new list has its choice at once.
            if fresh || still || self.pick.value() == 0. {
                self.y.jump(y);
                self.h.jump(h);
            }
            self.y.go(y, speed::MARK, now);
            self.h.go(h, speed::MARK, now);
        }
        self.y.step(now);
        self.h.step(now);
        self.pick.step(
            input.place.is_some(),
            speed::MARK,
            (&*tx).into(),
            !fresh && !still,
        );
        // Slowly, so that a list doesn't blink at every letter.
        self.clear
            .step(!input.waits, speed::EXPAND, (&*tx).into(), !fresh && !still);
        let mut dirty = first;
        if self.foot != Some(foot) {
            let old = self.foot.replace(foot);
            self.last = match (self.last, old) {
                (Some(last), Some(old)) => Some(between(last, old, self.way.value())),
                _ => old,
            };
            self.way = Swell::default();
            dirty = true;
        }
        if self.last.is_some() {
            self.way.step(true, speed::LIGHT, (&*tx).into(), true);
            if !self.way.moving() {
                self.last = None;
                dirty = true;
            }
        }
        self.followers.at(&self.at());
        if self.open.moving()
            || self.y.moving()
            || self.h.moving()
            || self.pick.moving()
            || self.clear.moving()
            || self.last.is_some()
        {
            tx.wake_after(std::time::Duration::ZERO);
        }
        dirty
    }
}

fn between(a: Color, b: Color, way: f32) -> Color {
    let [a, b] = [a, b].map(Color::to_oklab);
    Color::from_oklab_mapped(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * way))
}

/// Where the choice is, for `Moves`.
pub(super) struct PickAt {
    revision: u64,
    place: Option<[f32; 2]>,
    /// The rows are those of fewer letters.
    waits: bool,
}

#[cfg(all(test, feature = "probe"))]
impl PickAt {
    pub(super) fn shown(&self) -> bool {
        self.place.is_some()
    }
}

impl Input {
    /// Say once, not at every letter, what the words have found.
    pub(super) fn tell(&mut self, tx: &mut Tx) {
        if let Some(said) = self.said.take() {
            tx.announce(i18n::text("", said), LiveRegion::Polite);
        }
        let Some(asked) = self.asked else {
            return;
        };
        let at = asked + RESTS;
        if at > tx.clock() {
            tx.wake_at_key(TELL, at);
            return;
        }
        // The answer to all the letters comes with a poll of its own.
        if !self.live() {
            if !std::mem::replace(&mut self.waits, true) {
                tx.announce(tr!("Searching…"), LiveRegion::Polite);
            }
            return;
        }
        let line = match self.rows.status {
            Status::Results => {
                let n = self.rows.count();
                trn!("{n} result" | "{n} results" % n)
            }
            Status::Empty => tr!("No results for “{}”", self.rows.text),
            Status::Offline => tr!("You're offline").to_owned(),
            Status::Recent | Status::Reading | Status::Waiting | Status::Submit => {
                self.asked = None;
                return;
            }
        };
        self.asked = None;
        tx.announce(line, LiveRegion::Polite);
    }

    pub(super) fn pick_at(&self) -> PickAt {
        PickAt {
            revision: self.revision,
            place: self
                .chosen()
                .and_then(|i| places(&self.rows).rows.get(i).copied()),
            waits: !self.live() && self.rows.count() > 0,
        }
    }
}

/// What the foot says about the song.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Playing {
    pub title: String,
    pub artist: String,
    pub on: bool,
}

/// All that a view needs besides what is typed.
pub(super) struct Shown<'a> {
    pub theme: &'a Theme,
    pub tone: &'a Tone,
    pub foot: Color,
    pub playing: Option<&'a Playing>,
    /// Someone else chooses the songs, so Enter only opens items with a page.
    pub guest: Option<&'a str>,
    pub width: f32,
    /// How high the box may be.
    pub room: f32,
    pub glass: bool,
    pub still: bool,
}

fn key<T: Target>(s: &mut T, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.input().edit.is_composing() {
        return false;
    }
    match event.key {
        Key::Up | Key::Down if event.mods.is_empty() => {
            let input = s.input();
            input.step(event.key == Key::Down);
            let list = format!("quick-list-{}", input.revision);
            match input.selected {
                // What stands over the first row and under the last comes too.
                None | Some(0) => tx.scroll_to(list, 0., 0.),
                Some(i) if i + 1 == input.rows.count() => {
                    tx.scroll_to(list, 0., places(&input.rows).end);
                }
                Some(i) => tx.scroll_into_view(row_key(input.revision, i)),
            }
            tx.request_poll();
        }
        _ if crate::shell::leaves(event) => s.issue(Command::Dismiss),
        Key::Enter => {
            let how = match event.mods {
                rune::Mods::NONE => How::Play,
                rune::Mods::SHIFT => How::Next,
                rune::Mods::CTRL => How::Open,
                _ if crate::shell::primary(event) => How::Open,
                _ => return false,
            };
            if !tx.key_repeat() {
                s.enter(how);
                tx.request_poll();
            }
        }
        _ => return false,
    }
    true
}

fn row_key(revision: u64, i: usize) -> String {
    format!("quick-{revision}-{i}")
}

fn manrope(size: f32, weight: f32, leading: f32, tracking: f32) -> TextStyle {
    TextStyle::new(size, weight)
        .family(Family::Named("Manrope"))
        .lh(leading)
        .tracking(tracking * size)
}

fn field<T: Target>(input: &Input, look: &Look, width: f32) -> El {
    // The example is smaller than what is typed in its place.
    let size = if input.edit.text.is_empty() { 18. } else { 23. };
    let example = if width < 392. {
        tr!("Search music")
    } else {
        tr!("Search songs, albums, artists, playlists")
    };
    let chosen = input
        .chosen()
        .map_or_else(String::new, |i| row_key(input.revision, i));
    let edit = text_input(&input.edit, manrope(size, 550., 32., -0.015))
        .key("quick-input")
        .label(tr!("Quick search"))
        // The focus stays here. A screen reader follows the arrows by this.
        .active_descendant(chosen)
        .single_line()
        .max_len(2048)
        .grow(1.)
        .min_w(0.)
        .h(44.)
        .py(6.)
        .color(look.ink)
        .selection_style(look.selection())
        .no_focus_ring()
        .placeholder(example, look.ink2)
        .on_mount(|_: &mut T, tx| tx.focus("quick-input", false))
        .on_edit(|s: &mut T| &mut s.input().edit)
        .on_input_paste(|s: &mut T, paste, _| {
            if !paste
                .text()
                .contains(|ch: char| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
            {
                return false;
            }
            let line = query::single_line(paste.text());
            if !line.is_empty() {
                s.input().edit.paste(&line);
            }
            true
        })
        .on_input_change(|s: &mut T, tx| {
            let input = s.input();
            if !input.edit.is_composing() {
                let text = input.edit.text.clone();
                input.ask(tx.clock());
                s.issue(Command::Edit(text));
            }
            tx.request_poll();
        })
        .on_input_key(key::<T>);
    let close = felt(
        target(look, Say::new("quick-close", tr!("Close")), false),
        1.,
    )
    .focusable(false)
    .preserve_focus_on_press(true)
    .size(32., 32.)
    .radius(8.)
    .hover_fill(look.hover)
    .child(crate::ui::parts::keys::caps(look, tr!("Esc"), Type::Label, look.ink2).a11y_hidden())
    .on_press(|s: &mut T| s.issue(Command::Dismiss));
    row()
        .absolute(0., 0.)
        .size(width, FIELD)
        .center_y()
        .pl(MARK - 12.)
        .pr(16.)
        .gap(TEXT - MARK - 12.)
        .child(Glyph::Search.el(24., look.ink2))
        .child(edit)
        .child(close)
}

/// The bent arrow of the Return key.
fn enter(look: &Look, solid: bool) -> El {
    let (side, ink) = if solid {
        (18., look.on_solid)
    } else {
        (16., look.ink)
    };
    crate::ui::parts::keys::enter(look, Glyph::Return.el(side, ink), solid)
}

/// The name with the letters that were typed in it a little heavier.
fn matched(name: &str, typed: &str, style: TextStyle, ink: Color) -> El {
    let shown = plain(name);
    let mut line = text(shown.as_ref())
        .font(style)
        .color(ink)
        .truncate()
        .help_when_truncated(shown.as_ref());
    if let Some((from, to)) = found(&shown, typed) {
        line = line.spans(vec![Span::new(from, to).weight(750.)]);
    }
    line
}

fn found(name: &str, typed: &str) -> Option<(usize, usize)> {
    let typed = typed.trim().to_lowercase();
    if typed.is_empty() {
        return None;
    }
    // Lower case can be longer than what it was made from, so each place is
    // tried in the name itself.
    name.char_indices().find_map(|(from, _)| {
        let mut left = typed.as_str();
        for (i, c) in name[from..].char_indices() {
            for lower in c.to_lowercase() {
                left = left.strip_prefix(lower)?;
            }
            if left.is_empty() {
                return Some((from, from + i + c.len_utf8()));
            }
        }
        None
    })
}

fn option<T: Target>(input: &Input, look: &Look, i: usize, name: &str, height: f32) -> El {
    let revision = input.revision;
    let selected = input.chosen() == Some(i);
    let base = row()
        .key(row_key(revision, i))
        .label(name)
        .role("option")
        .a11y_selected(selected)
        // The focus stays in the field, which has the arrows.
        .tab_index(-1)
        .keyboard_focus_only()
        .preserve_focus_on_press(true)
        .hit()
        .no_focus_ring()
        .h(height)
        .radius(radius::ROW)
        .center_y()
        .pr(PAD)
        .gap(14.)
        .on_pointer_move_local(move |s: &mut T, _, tx| {
            let input = s.input();
            if input.revision == revision && input.live() && input.selected != Some(i) {
                input.selected = Some(i);
                tx.request_poll();
            } else {
                tx.live_only();
            }
        })
        .on_press(move |s: &mut T| s.pick(revision, i, How::Play));
    match look.edge.filter(|_| selected) {
        Some(edge) => base.border(2., edge),
        None => base,
    }
}

/// What Enter does with the choice, and its other two buttons.
fn actions<T: Target>(
    look: &Look,
    revision: u64,
    i: usize,
    verb: Option<&str>,
    next: bool,
    open: bool,
) -> El {
    let small = |key: &'static str, name: &'static str, hint, glyph, how| {
        let say = Say::new(key, name).hint(hint);
        button::round(look, Inks::plain(look), Spot::Row, say, glyph, On::Never)
            .focusable(false)
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut T| s.pick(revision, i, how))
    };
    let mut line = row().key("quick-does").center_y().shrink_by(0.);
    if next {
        line = line.child(small(
            "quick-next",
            tr!("Play next"),
            "Shift+Enter",
            Glyph::PlayNext,
            How::Next,
        ));
    }
    if open {
        line = line.child(small(
            "quick-open",
            tr!("Open in featherplay"),
            "Ctrl+Enter",
            Glyph::Open,
            How::Open,
        ));
        if verb.is_some() {
            line = line
                .child(el().w(10.))
                .child(el().size(1., 20.).fill(look.hair))
                .child(el().w(10.));
        }
    }
    if let Some(verb) = verb {
        line = line
            .child(
                text(verb)
                    .font(Type::Button.style())
                    .color(look.ink)
                    .a11y_hidden(),
            )
            .child(el().w(9.))
            .child(enter(look, true));
    }
    line
}

fn name(item: &HomeItem) -> Cow<'_, str> {
    match item {
        HomeItem::Track(t) => t.display_title(),
        HomeItem::Album(a) => a.title.as_str().into(),
        HomeItem::Artist(a) => a.name.as_str().into(),
        HomeItem::Playlist(p) => crate::browse::list_name(&p.id, &p.title),
    }
}

/// The whole of what Enter does, for whoever hears the list read.
fn plays(item: &HomeItem) -> &'static str {
    match item {
        HomeItem::Track(t) => match t.video_type {
            VideoType::Episode => tr!("Play episode"),
            VideoType::MusicVideo | VideoType::UserVideo => tr!("Play video"),
            _ => tr!("Play song"),
        },
        HomeItem::Album(_) => tr!("Play album"),
        HomeItem::Artist(_) => tr!("Play artist"),
        HomeItem::Playlist(p) if p.id.0.starts_with("MPSP") => tr!("Play podcast"),
        HomeItem::Playlist(_) => tr!("Play playlist"),
    }
}

/// An artist without a picture: the first letters of the name.
pub(super) fn initials(look: &Look, name: &str, side: f32) -> El {
    let letters: String = name
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect();
    let (size, weight) = if side > 40. { (17., 650.) } else { (14., 700.) };
    let plate = el()
        .size(side, side)
        .radius(side * 0.5)
        .center()
        .fill(look.ink2.alpha(0.18))
        .a11y_hidden();
    plate.child(
        text(letters)
            .font(manrope(size, weight, size + 4., 0.))
            .color(look.ink),
    )
}

fn note(look: &Look, heading: &str, detail: &'static str, width: f32) -> El {
    col()
        .size(width, NOTE)
        .pt(14.)
        .px(24.)
        .items_center()
        .child(
            text(heading)
                .font(manrope(17., 700., 24., -0.01))
                .color(look.ink)
                .truncate()
                .help_when_truncated(heading),
        )
        .child(parts::say(detail, Type::SecondLine, look.ink2).help_when_truncated(detail))
}

/// The three small bars of a song that plays, or the two of one that waits.
fn bars(look: &Look, on: bool) -> El {
    let heights: &[f32] = if on { &[6., 13., 9.] } else { &[10., 10.] };
    row()
        .gap(2.)
        .center_y()
        .shrink_by(0.)
        .a11y_hidden()
        .children(heights.iter().map(|&h| el().size(2., h).fill(look.ink2)))
}

fn foot(input: &Input, look: &Look, shown: &Shown, sleeve: Option<El>, seen: &Live<f32>) -> El {
    let width = shown.width;
    let mut line = row()
        .size(width, FOOT)
        .center_y()
        .pl(MARK - 17.)
        .pr(if width < 458. { 12. } else { 24. })
        .gap(TEXT - MARK - 17.);
    if let Some(playing) = shown.playing {
        let title = plain(&playing.title);
        let artist = plain(&playing.artist);
        let says = |value: &str, style: TextStyle, ink| {
            text(value)
                .font(style)
                .color(ink)
                .truncate()
                .help_when_truncated(value)
        };
        let names = col()
            .min_w(0.)
            .shrink()
            .child(says(&title, Type::Button.style(), look.ink))
            .child(says(&artist, font(12., 400.).lh(17.), look.ink2));
        let names = row()
            .grow(1.)
            .min_w(0.)
            .shrink()
            .center_y()
            .gap(12.)
            .child(names)
            .children((width >= 458.).then(|| bars(look, playing.on)));
        line = line.children(sleeve).child(names);
    } else {
        line = line.child(el().grow(1.));
    }
    // They keep their room until the next answer, but go with the choice.
    let Some(i) = input.selected else { return line };
    let mut hints = row().center_y().shrink_by(0.).gap(15.).a11y_hidden();
    let hint = |key: &str, does: &str| {
        let mut hint = row().center_y().gap(3.);
        if !key.is_empty() {
            hint = hint.child(crate::ui::parts::keys::caps(
                look,
                key,
                Type::Label,
                look.ink,
            ));
        }
        hint.child(enter(look, false))
            .child(el().w(3.))
            .child(text(does).font(Type::SecondLine.style()).color(look.ink2))
    };
    if i >= input.rows.music.results.len() {
        if width >= 392. {
            hints = hints.child(hint("", tr!("Open in featherplay")));
        }
    } else {
        let opens = shown.guest.is_some()
            && input
                .rows
                .music
                .results
                .get(i)
                .is_some_and(|r| super::has_page(&r.item));
        if width >= 392. && shown.guest.is_none() {
            hints = hints.child(hint("Shift", tr!("Play next")));
        }
        if width >= 458. && !opens {
            hints = hints.child(hint("Ctrl", tr!("Open")));
        }
    }
    line.child(hints.live_opacity(seen))
}

pub(super) fn render<T: Target>(
    input: &Input,
    shown: &Shown,
    cover: impl Fn(&Look, usize, &HomeItem, f32) -> El,
    sleeve: Option<El>,
) -> El {
    let look = &shown.tone.look(shown.theme);
    let width = shown.width;
    let moves = &input.moves;
    moves.followers.clear();
    let now = moves.at();
    let places = places(&input.rows);
    // With no song and nothing to choose it would be empty.
    let foots = shown.playing.is_some() || input.rows.count() > 0;
    let foot_high = if foots { FOOT } else { 0. };
    let height = (places.end + foot_high).min(shown.room);
    let foot_y = height - foot_high;
    let music = &input.rows.music;
    let status = &input.rows.status;
    let typed = input.edit.text.trim();
    let wide = width - 2. * INSET;

    let mut list = el()
        .absolute(0., -FIELD)
        .size(width, places.end)
        .live_opacity(
            &moves
                .followers
                .live(&now, |at| WAITS + (1. - WAITS) * at.clear),
        )
        .role("listbox")
        .label(tr!("Search suggestions"));
    let picked = look.ink.alpha(if look.edge.is_some() {
        0.
    } else if shown.theme.dark {
        0.08
    } else {
        0.06
    });
    let end = places.end;
    let ground = moves.followers.shape(&now, move |at, shape: Shape| {
        let [y, h, seen] = at.pick;
        shape.view_box(width, end).rounded_rect(
            [INSET, y, wide, h],
            radius::ROW,
            picked.alpha(picked.a * seen),
        )
    });
    list = list.child(
        canvas_live(&ground)
            .absolute(0., 0.)
            .size(width, end)
            .inert()
            .a11y_hidden(),
    );
    let head = |words: &str, y: f32, of: f32| {
        text(words)
            .font(Type::Label.style())
            .color(look.ink2)
            .absolute(INSET + PAD, y + of)
    };
    let of = if input.rows.count() >= MANY { 6. } else { 10. };
    if let Some(y) = places.head {
        let line = if *status == Status::Waiting {
            crate::ui::motion::waiting(head(tr!("Searching…"), y, of).key("quick-wait"))
        } else {
            head(tr!("Recent"), y, of)
        };
        list = list.child(line);
    }
    if let Some(y) = places.searches {
        list = list.child(head(tr!("Searches"), y, of));
    }
    if let Some(y) = places.note {
        let said = match status {
            Status::Offline => note(
                look,
                tr!("You're offline"),
                tr!("Search comes back with the connection."),
                width,
            ),
            Status::Empty => note(
                look,
                tr!("No matches"),
                tr!("Check the spelling, or try fewer words."),
                width,
            ),
            _ => note(
                look,
                tr!("Nothing picked here yet"),
                tr!("Type a song, album, artist or playlist. Enter plays it."),
                width,
            ),
        };
        list = list.child(said.absolute(0., y));
    }
    let typed = if *status == Status::Results {
        typed
    } else {
        ""
    };
    for (i, result) in music.results.iter().enumerate() {
        let [y, h] = places.rows[i];
        let selected = input.chosen() == Some(i);
        let first = i == 0 && *status == Status::Results;
        let side = if first { 48. } else { 40. };
        let name = name(&result.item);
        let subtitle = crate::search::result_subtitle(result);
        let style = if first {
            manrope(18., 700., 23., -0.01)
        } else {
            font(15., 600.).lh(20.)
        };
        let title = matched(&name, typed, style, look.ink);
        let opens = shown.guest.is_some() && super::has_page(&result.item);
        let does = if shown.guest.is_none() {
            Some(plays(&result.item))
        } else if opens {
            Some(tr!("Open"))
        } else {
            None
        };
        let tag = input.tags[i].map(|tag| i18n::text("", tag));
        let mut says = match does {
            Some(does) => format!("{name}, {subtitle}, {does}"),
            None => format!("{name}, {subtitle}"),
        };
        if let Some(tag) = tag {
            says = format!("{says}, {tag}");
        }
        let mut item = option::<T>(input, look, i, &says, h)
            .description(shown.guest.unwrap_or_default())
            .pl(MARK - INSET - side * 0.5)
            .gap(TEXT - MARK - side * 0.5)
            .child(cover(look, i, &result.item, side))
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(if first { 2. } else { 0. })
                    .child(title)
                    .child(
                        parts::say(&subtitle, Type::SecondLine, look.ink2)
                            .help_when_truncated(subtitle),
                    ),
            );
        if let Some(tag) = tag {
            let tag = parts::say(tag, Type::Label, look.ink).key("quick-tag");
            item = item.child(tag.shrink_by(0.));
        }
        if selected {
            let (wide, guest) = (width >= 392., shown.guest.is_some());
            let verb = if !guest {
                Some(tr!("Play"))
            } else if opens {
                Some(tr!("Open"))
            } else {
                None
            };
            let next = wide && !guest;
            let open = wide && !opens;
            if verb.is_some() || next || open {
                item = item.child(actions::<T>(look, input.revision, i, verb, next, open));
            }
        }
        list = list.child(item.w(wide).absolute(INSET, y));
    }
    for (n, q) in music.queries.iter().enumerate() {
        let i = music.results.len() + n;
        let [y, h] = places.rows[i];
        let words = match status {
            Status::Empty => tr!("Search for “{}”", q.text),
            Status::Submit => tr!("Open in featherplay").to_string(),
            _ => q.text.clone(),
        };
        let mut item = option::<T>(input, look, i, &words, h)
            .pl(MARK - INSET - 9.)
            .gap(TEXT - MARK - 9.)
            .child(Glyph::Search.el(18., look.ink2))
            .child(
                matched(&words, typed, Type::Text.style(), look.ink)
                    .grow(1.)
                    .min_w(0.),
            );
        if input.chosen() == Some(i) {
            let verb = if *status == Status::Submit {
                tr!("Open")
            } else {
                tr!("Search")
            };
            let does = actions::<T>(look, input.revision, i, Some(verb), false, false);
            item = item.child(does);
        }
        list = list.child(item.w(wide).absolute(INSET, y));
    }

    // A low screen has no room for all of them.
    let list = plain_scroll(&format!("quick-list-{}", input.revision))
        .absolute(0., FIELD)
        .size(width, foot_y - FIELD)
        .child(el().size(width, end - FIELD).child(list));

    let window = small::Frame {
        size: [width, height],
        glass: shown.glass,
        round: small::CORNER,
    };
    let corner = window.corner();
    let (to, last) = (shown.foot, moves.last);
    let mut under = el().absolute(0., foot_y).size(width, FOOT).inert();
    if look.edge.is_none() {
        let colour = move |at: &At| match last {
            Some(last) => between(last, to, at.way),
            None => to,
        };
        let shape = moves.followers.shape(&now, move |at, shape: Shape| {
            shape.view_box(width, FOOT).rounded_rect_corners(
                [0., 0., width, FOOT],
                [0., 0., corner, corner],
                colour(at),
            )
        });
        under = under.child(canvas_live(&shape).absolute(0., 0.).size(width, FOOT));
    }
    under = under.child(
        el().absolute(0., 0.)
            .size(width, 1.)
            .fill(look.edge.unwrap_or(look.ink.alpha(0.07))),
    );
    let still = shown.still;
    let seen = moves.followers.live(&now, |at| at.open.clamp(0.002, 1.));
    let picked = moves.followers.live(&now, |at| at.pick[2]);
    let way = moves.followers.live(&now, move |at| {
        [0., if still { 0. } else { -RISE * (1. - at.open) }]
    });
    let inside = el()
        .absolute(0., 0.)
        .size(width, height)
        .live_offset(&way)
        .child(list)
        .child(field::<T>(input, look, width))
        .children(foots.then(|| foot(input, look, shown, sleeve, &picked).absolute(0., foot_y)));
    let panel = el()
        .key("quick-search")
        .role("dialog")
        .label(tr!("Quick search"))
        .size(width, height)
        .hit()
        // The foot has a colour of its own, under the light on the edge.
        .child(window.ground(shown.tone, None, |el| el))
        // An empty one keeps the place of what follows.
        .child(if foots { under } else { el().absolute(0., 0.) })
        .child(window.light(look));
    motion::still(small::contents(panel, inside, &seen))
}

/// The colour of the foot over that of the window: a fifth of the song's.
pub(crate) fn foot_colour(song: Option<Color>) -> Color {
    song.map_or(Color::TRANSPARENT, |song| song.alpha(0.2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_fits_every_screen_and_moves_up_before_its_list_scrolls() {
        let mut rows = Rows::submit("", Status::Results);
        rows.music.queries = vec![rows.music.queries[0].clone(); 3];
        rows.music.results = (0..super::super::RESULTS)
            .map(|_| featherplay_ytm::SuggestedResult {
                item: HomeItem::Artist(featherplay_ytm::ArtistSummary {
                    id: featherplay_core::model::ArtistId("a".into()),
                    name: "A".into(),
                    thumbnail: None,
                }),
                subtitle: String::new(),
            })
            .collect();
        assert_eq!(places(&rows).end + FOOT, TALLEST);

        assert_eq!(stands(1032., 200., 1.), (200., 824.));
        // Lower screens take it from the space over the box first.
        assert_eq!(stands(600., 120., 1.), (65., 527.));
        assert_eq!(stands(432., 86.4, 1.), (8., 416.));
        for work in [432., 600., 720., 1032., 2112.] {
            for zoom in [0.8, 1., 1.25, 1.5, 2.] {
                let (over, room) = stands(work, work / 5., zoom);
                if room > LEAST {
                    assert!(over + TALLEST.min(room) * zoom + GAP <= work + 0.01);
                }
            }
        }
    }
}
