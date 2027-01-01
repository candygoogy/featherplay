//! A song of the file. Opened, it shows what the file says and the answers to choose from.
//! The chosen answer is one thing: its cover and its words go between the card and the row.
use featherplay_controller::playlist_import::{Item, Offer, State as Answer};
use featherplay_core::model::Track;
use rune::{Color, Live, TextDecoration, col, el, row};

use super::page::{
    self, Card, Pick, ROW, aim, by_hand, choose, key_of, look, offers, put_back, show, shut,
};
use super::*;
use crate::controls::artists;
use crate::ui::motion;
use crate::ui::parts::choice::field;
use crate::ui::parts::cover::disc;
use crate::ui::parts::pop::Aimed as _;
use crate::ui::parts::{Can, Glyph, Say, button, say, target, words as text};
use crate::ui::size::Class;
use crate::ui::tokens::{Type, height, radius, width};

const COVER: f32 = width::ROW_COVER;
/// How far the row's ground reaches past its text.
const REACH: f32 = 10.;
const GAP: f32 = 12.;
/// Between the answers, and how far their ground reaches past the row's cover.
const APART: f32 = 4.;
const OUT: f32 = 4.;
/// A question of one line, with the air round it.
const ASKS: f32 = 34.;

/// The columns at the right: the button, and the length before it.
fn columns(s: &State) -> (f32, f32) {
    if s.class() == Class::Narrow {
        (72., 60.)
    } else {
        (84., 72.)
    }
}

/// What is asked about the song, or said of it.
pub(super) fn question(s: &State, at: usize) -> String {
    let Some(item) = page::item(s, at) else {
        return String::new();
    };
    let card = s.imports.page.card(at);
    if let Some(said) = card.and_then(|card| card.said.clone()) {
        return said;
    }
    let shown = offers(s, at).len();
    let status = card.and_then(|card| {
        let hand = &card.hand;
        match &hand.found {
            _ if hand.number.is_some() => Some(s.tr("Searching…")),
            _ if hand.failed => Some(s.tr("Can't reach the music service. Try again.")),
            Some(found) if found.is_empty() => Some(s.tr("Nothing found. Try fewer words.")),
            Some(found) if found.len() > 1 => Some(s.tr("Is one of these it?")),
            Some(_) => Some(s.tr("Is it this one?")),
            None => None,
        }
    });
    if item.unconfirmed() && shown > 0 {
        let warning =
            s.tr("Check the playlist. Choose a song here only if you want to add it again.");
        return match status {
            Some(status) => format!("{status} {warning}"),
            None => warning,
        };
    }
    if let Some(status) = status {
        return status;
    }
    let which = if shown > 1 {
        s.tr("Which one is it?")
    } else {
        s.tr("Is it this one?")
    };
    match &item.state {
        Answer::Sure(_) if item.song.id.is_some() => s.tr("Your file names exactly this song."),
        Answer::Sure(_) if item.song.seconds.is_none() => s.tr("Name and artist are the same."),
        Answer::Sure(_) => s.tr("Name, artist and length are the same."),
        Answer::Chosen { .. } if shown > 1 => {
            s.tr("You chose this one. Choose another to change it.")
        }
        Answer::Chosen { .. } => s.tr("You chose this one."),
        Answer::LeftOut(_) => s.tr("You left it out."),
        Answer::Missing => s.tr("Nothing fits. Change the words and search again."),
        Answer::Failed => s.tr("The music service had no answer for this song."),
        Answer::Check(_) => {
            let reason = words::reason(s, at, item).0;
            format!("{reason}. {which}")
        }
        Answer::Waits => String::new(),
    }
}

/// The word of a row that looks like a button. The whole row is pressed.
fn word(s: &State, name: &str, wide: f32) -> El {
    row()
        .size(wide, height::TAB)
        .center()
        .radius(radius::control(height::TAB))
        .fill(s.look.tone)
        .group_fill(s.look.tone_hover)
        .child(say(name, Type::Button, s.look.ink))
}

fn blank(s: &State, glyph: Option<Glyph>) -> El {
    el().size(COVER, COVER)
        .radius(radius::cover(COVER))
        .fill(if glyph.is_some() {
            s.look.tone
        } else {
            s.look.hover
        })
        .center()
        .children(glyph.map(|glyph| glyph.el(18., s.look.ink2)))
        .a11y_hidden()
}

fn picture(s: &State, item: &Item) -> El {
    if let Some(track) = item.track() {
        let url = crate::art::track_url(track);
        return s.image(url.as_deref(), COVER).a11y_hidden();
    }
    if matches!(item.state, Answer::Check(_)) {
        let ask = say("?", Type::RowTitle, s.look.ink2);
        return blank(s, None).fill(s.look.tone).child(ask);
    }
    blank(
        s,
        match item.state {
            Answer::Waits => None,
            Answer::LeftOut(_) => Some(Glyph::Close),
            _ => Some(Glyph::Note),
        },
    )
}

/// Who plays it, and where there is room the album: it tells a studio song from another one.
fn by(s: &State, track: &Track) -> String {
    let by = artists(track);
    match &track.album {
        Some(album) if s.class() != Class::Narrow && !album.title.is_empty() => {
            [by, album.title.clone()].join(" · ")
        }
        _ => by,
    }
}

/// The song of a row: the one that goes in, or as the file names it.
fn named(s: &State, item: &Item) -> (String, String) {
    let song = &item.song;
    let of = item.track().filter(|track| !track.title.is_empty());
    match of {
        Some(track) => (track.title.clone(), by(s, track)),
        None if song.title.is_empty() => {
            (tr!("A song without a name").to_owned(), song.artist.clone())
        }
        None => (song.title.clone(), song.artist.clone()),
    }
}

fn lines(title: El, by: El) -> El {
    col().grow(1.).min_w(0.).child(title).child(by)
}

/// The row as it is closed.
fn closed(s: &State, at: usize, item: &Item) -> (El, El, El) {
    let look = &s.look;
    let (name, by) = named(s, item);
    let (ink, ink2) = match item.state {
        Answer::Waits => (look.ink3, look.ink3),
        Answer::LeftOut(_) => (look.ink2, look.ink2),
        _ => (look.ink, look.ink2),
    };
    let style = if item.state == Answer::Waits {
        Type::Text
    } else {
        Type::RowTitle
    };
    let title = say(&name, style, ink).help_when_truncated(&name);
    let title = if matches!(item.state, Answer::LeftOut(_)) {
        title.text_decoration(TextDecoration::strikethrough(0..name.len()))
    } else {
        title
    };
    let told = lines(title, say(&by, Type::SecondLine, ink2));
    let (wide, _) = columns(s);
    let quiet = |what: &str| say(what, Type::SecondLine, look.ink2).min_w(0.);
    let time = |item: &Item| {
        let track = item.track().and_then(words::length);
        let time = track.map(words::time).unwrap_or_default();
        crate::ui::figures::label(&time, Type::SecondLine, look.ink2)
    };
    let narrow = s.class() == Class::Narrow;
    let shut = page::fixed(s, at);
    let end = row().gap(GAP).center_y().justify_end().min_w(0.);
    let end = match &item.state {
        _ if item.added() => end.child(quiet(&s.tr("Added"))).child(time(item)),
        _ if item.unconfirmed() => end.child(quiet(&s.tr("Not confirmed"))),
        Answer::Waits => end,
        Answer::Sure(_) => end.child(time(item)),
        Answer::Chosen { .. } => end.child(Glyph::Check.el(16., look.ink)).child(time(item)),
        Answer::Check(_) => {
            let why = words::reason(s, at, item).1;
            end.children((!narrow || shut).then(|| quiet(&why)))
                .children((!shut).then(|| word(s, &s.tr("Check"), wide)))
        }
        Answer::Missing | Answer::Failed => {
            let failed = item.state == Answer::Failed;
            let told = s.imports.page.tab == page::Tab::Missing && !failed || narrow;
            let what = if failed {
                s.tr("Not looked up")
            } else {
                s.tr("Not found")
            };
            end.children((!told || shut).then(|| quiet(&what)))
                .children((!shut).then(|| word(s, &s.tr("Search"), wide)))
        }
        Answer::LeftOut(_) => end.child(quiet(&s.tr("Left out"))),
    };
    (picture(s, item), told, end)
}

/// What the file says of it, while it is open.
fn asked(s: &State, at: usize, item: &Item) -> El {
    let look = &s.look;
    let song = &item.song;
    let (wide, long) = columns(s);
    let (name, by) = if song.title.is_empty() {
        named(s, item)
    } else {
        (song.title.clone(), song.artist.clone())
    };
    let from = match by.as_str() {
        "" => s.tr("In your file"),
        by => tr!("{} · in your file", by),
    };
    let length = song.seconds.map_or_else(
        || s.tr("No length"),
        |seconds| words::time(u64::from(seconds)),
    );
    let title = text(&name, Type::RowTitle, look.ink)
        .wrap_anywhere()
        .max_lines(3)
        .help_when_truncated(&name);
    row()
        .key(format!("import-asked-{at}"))
        .absolute(0., 0.)
        .w_full()
        .px(REACH)
        .items_start()
        .gap(GAP)
        .child(el().pt(8.).child(blank(s, Some(Glyph::File))))
        .child(lines(title, say(&from, Type::SecondLine, look.ink2)).py(9.))
        .child(
            row()
                .size(long, ROW)
                .center_y()
                .justify_end()
                .child(crate::ui::figures::label(
                    &length,
                    Type::SecondLine,
                    look.ink2,
                )),
        )
        .child(
            row()
                .size(wide, ROW)
                .center()
                .child(Glyph::Up.el(18., look.ink2)),
        )
}

pub(super) fn view(s: &State, at: usize, wide: f32) -> El {
    let Some(item) = page::item(s, at) else {
        return el();
    };
    let look = &s.look;
    let card = s.imports.page.card(at);
    let key = key_of(at);
    let (name, by) = named(s, item);
    let label = [name, by, words::state(s, at, item)].join(", ");
    let still = s.wheel.reduced.get();
    let (picture, told, end) = closed(s, at, item);
    let shuts = item.state == Answer::Waits || page::fixed(s, at);
    let mut head = target(look, Say::new(&key, &label), true)
        .w_full()
        .radius(radius::ROW)
        .on_aimed_press(
            move |s: &State| s.imports.shown().map(|(job, list)| (job.id, list, at)),
            move |s, tx| {
                if s.imports.page.open() == Some(at) {
                    shut(s, at, tx);
                } else {
                    show(s, at, tx);
                }
            },
        );
    if shuts {
        head = head.aria_disabled(true);
    } else {
        head = head
            .hover_group()
            .expanded(card.is_some_and(|card| card.open));
    }
    let below = format!("import-below-{at}");
    let Some(card) = card else {
        if !shuts {
            head = motion::row(head.hover_fill(look.hover).press_fill(look.hover));
        }
        // The words were there all the time, so only what is new comes up.
        let (picture, end) = if s.imports.page.came == Some(at) {
            let comes = |el: El, key: &str| motion::answers(el.key(key), still);
            (
                comes(picture, "import-came-picture"),
                comes(end, "import-came-end"),
            )
        } else {
            (picture, end)
        };
        let head = head
            .px(REACH)
            .gap(GAP)
            .child(picture)
            .child(told)
            .child(end);
        // Both parts are the ones of the opened row, so that they grow and don't jump.
        let head = motion::fits(head, ROW, still);
        let place = motion::opens(col().key(below).w_full(), false, still);
        return listed(col().w_full().child(head).child(place));
    };

    let now = card.motion.value();
    let live = |of: fn(f32) -> f32| {
        let of = move |at: &f32| of(*at).clamp(0., 1.);
        card.followers.live(&now, of)
    };
    let (rests, opens) = (live(|v| 1. - 2. * v), live(|v| 2. * v - 0.6));
    // The chosen one travels, so it is not in the row meanwhile.
    let travels = item.one().filter(|_| card.motion.moving());
    let hidden = Live::new(0.);
    let own = if travels.is_some() { &hidden } else { &rests };
    let shut_face = row()
        .absolute(0., 0.)
        .w_full()
        .px(REACH)
        .h(ROW)
        .gap(GAP)
        .center_y()
        .child(picture.live_opacity(own))
        .child(told.live_opacity(own))
        .child(end.live_opacity(&rests));
    let open_face = asked(s, at, item).live_opacity(&opens);
    let high = rune::memo::window_layout(&format!("import-asked-{at}"));
    let high = high.map_or(ROW, |[.., h]| h.max(ROW));
    let head = motion::fits(
        head.child(shut_face).child(open_face),
        if card.open { high } else { ROW },
        still,
    );
    let answers = motion::opens(
        col()
            .key(below)
            .w_full()
            .px(REACH)
            .child(answers(s, at, item, card, travels, &opens)),
        card.open,
        still,
    );
    let ground = el()
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .radius(radius::SURFACE)
        .fill(look.raised)
        .live_opacity(&live(|v| 4. * v));
    let ground = match look.edge {
        Some(edge) => ground.border(1., edge),
        None => ground,
    };
    let traveller = travels.and_then(|one| traveller(s, at, one, card, wide));
    listed(
        col()
            .w_full()
            .child(ground)
            .child(head)
            .child(answers)
            .children(traveller),
    )
}

fn listed(el: El) -> El {
    el.role("listitem")
}

/// The cover and the words of the chosen answer, between its place in the card and the row.
fn traveller(s: &State, at: usize, one: usize, card: &Card, wide: f32) -> Option<El> {
    let offers = offers(s, at);
    let offer = offers.get(one)?;
    let place = |key: String| rune::memo::window_layout(&key).map(|[_, y, ..]| y);
    let way = place(format!("import-pick-{at}-{one}"))
        .zip(place(key_of(at)))
        .map_or(ROW + ASKS + one as f32 * (ROW + APART), |(to, from)| {
            to - from
        });
    let now = card.motion.value();
    let offset = card.followers.live(&now, move |v| [0., way * v]);
    let quick = card.followers.live(&now, |v| (1. - 2. * v).clamp(0., 1.));
    let slow = card.followers.live(&now, |v| (2. * v - 1.).clamp(0., 1.));
    let look = &s.look;
    let track = &offer.track;
    let url = crate::art::track_url(track);
    let (column, long) = columns(s);
    let by = say(&by(s, track), Type::SecondLine, look.ink2).live_opacity(&quick);
    let item = page::item(s, at)?;
    let second = second(s, item, &offers, one).absolute(0., 0.).w_full();
    let by = el().w_full().child(by).child(second.live_opacity(&slow));
    Some(
        row()
            .absolute(REACH, 0.)
            .w(wide - 2. * REACH)
            .h(ROW)
            .gap(GAP)
            .center_y()
            .child(s.image(url.as_deref(), COVER))
            .child(lines(say(&track.title, Type::RowTitle, look.ink), by))
            .child(el().w(column + long))
            .live_offset(&offset)
            .inert()
            .a11y_hidden(),
    )
}

/// Begins with the one word that matters. The rest is quiet.
fn second(s: &State, item: &Item, offers: &[Offer], one: usize) -> El {
    let look = &s.look;
    let offer = &offers[one];
    let own = s
        .imports
        .page
        .cards
        .iter()
        .any(|card| card.hand.found.is_some());
    let mark = words::mark(offer);
    let closest = (!own && one == 0 && words::closest(&item.song, offers)).then(|| tr!("Closest"));
    let first = [closest, mark]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let by = artists(&offer.track);
    let album = offer.track.album.as_ref().map(|album| album.title.clone());
    let rest = [Some(by), album]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty());
    let mut rest = rest.collect::<Vec<_>>().join(" · ");
    if !first.is_empty() && !rest.is_empty() {
        rest.insert_str(0, " · ");
    }
    row()
        .min_w(0.)
        .children((!first.is_empty()).then(|| say(&first, Type::Button, look.ink).shrink_by(0.)))
        .child(say(&rest, Type::SecondLine, look.ink2).min_w(0.).shrink())
}

fn answers(
    s: &State,
    at: usize,
    item: &Item,
    card: &Card,
    travels: Option<usize>,
    opens: &Live<f32>,
) -> El {
    let look = &s.look;
    let narrow = s.class() == Class::Narrow;
    let still = s.wheel.reduced.get();
    let shown = offers(s, at);
    let missing = matches!(item.state, Answer::Missing | Answer::Failed);
    let asks = question(s, at);
    let asks = motion::answers(
        text(&asks, Type::Text, look.ink)
            .key(format!("import-asks-{asks}"))
            .role("status"),
        still,
    );
    let asks = el()
        .w_full()
        .pt(2.)
        .pb(12.)
        .pl(if narrow { 0. } else { COVER + GAP })
        .child(asks);
    // The chosen answer goes over its place.
    let asks = asks.live_opacity(opens);
    let hand = card.hand.open.then(|| hand(s, at, card, missing));
    let place = col().key(format!("import-by-hand-{at}")).w_full();
    let hand = motion::opens(place.children(hand), card.hand.open, still);
    let mut list = col().gap(APART).mx(-OUT);
    for one in 0..shown.len() {
        let gone = travels == Some(one);
        list = list.child(answer(s, at, item, &shown, one, gone));
    }
    // Another set of answers comes in its place.
    let set = card.hand.found.is_some();
    let list = motion::answers(list.key(format!("import-set-{set}-{}", shown.len())), still);

    let mut foot = row().gap(8.).flex_wrap();
    if !shown.is_empty() {
        foot = foot.pt(16.);
    }
    let what = move |s: &State| {
        let status = page::item(s, at).map(|item| words::state(s, at, item));
        (aim(s, at, 0), status)
    };
    if item.state == Answer::Failed {
        let name = s.tr("Try again");
        foot = foot.child(
            button::pill(look, Say::new("import-retry", &name), false, None)
                .on_aimed_press(what, move |s, tx| page::again(s, at, tx)),
        );
    }
    if !missing && !card.hand.open {
        let name = s.tr("Search by hand");
        foot = foot.child(
            button::pill(look, Say::new("import-by-hand", &name), false, None)
                .on_aimed_press(what, move |s, tx| by_hand(s, at, true, tx)),
        );
    }
    foot = foot.child(if matches!(item.state, Answer::LeftOut(_)) {
        let name = s.tr("Put it back");
        button::pill(look, Say::new("import-back", &name), false, None)
            .on_aimed_press(what, move |s, _| put_back(s, at))
    } else {
        let name = s.tr("Leave it out");
        button::pill(look, Say::new("import-out", &name), false, None)
            .on_aimed_press(what, move |s, tx| choose(s, at, Pick::Out, tx))
    });
    col()
        .w_full()
        .pb(12.)
        .child(asks)
        .child(hand)
        .children((!shown.is_empty()).then_some(list))
        .child(foot)
}

/// The place for a person's own words.
fn hand(s: &State, at: usize, card: &Card, missing: bool) -> El {
    let look = &s.look;
    let (wide, _) = columns(s);
    let busy = card.hand.number.is_some();
    let (label, search) = (s.tr("Search for this song"), s.tr("Search"));
    let field = field(
        look,
        Say::new("import-hand", &label),
        &card.hand.edit,
        "",
        None,
    )
    .h(height::TAB)
    .py(7.)
    .grow(1.)
    .min_w(0.)
    .select_all_on_focus(true)
    .on_edit(move |s: &mut State| {
        // The field goes with its card, and an edit can still be on its way.
        match s.imports.page.cards.iter().position(|card| card.at == at) {
            Some(card) => &mut s.imports.page.cards[card].hand.edit,
            None => &mut s.imports.page.spare,
        }
    })
    // The field would only lose the keyboard, and take a second press to close.
    .on_input_key(|s: &mut State, event: &rune::KeyEvent, tx: &mut Tx| {
        event.key == rune::Key::Escape && page::key(s, event, tx)
    })
    .on_submit(move |s: &mut State, _: &mut Tx| look_for(s, at));
    let can = if busy { Can::Busy } else { Can::Yes };
    let go = button::pill(
        look,
        Say::new("import-hand-go", &search).can(can),
        false,
        None,
    )
    .w(wide)
    .on_press(move |s: &mut State| look_for(s, at));
    let close = s.tr("Close the search");
    row()
        .w_full()
        .h(44.)
        .items_start()
        .gap(8.)
        .child(field)
        .child(go)
        .children((!missing).then(|| {
            crate::ui::parts::list::tool(
                look,
                Say::new("import-hand-close", &close),
                Glyph::Close,
                None,
                false,
            )
            .size(32., 32.)
            .on_press(move |s: &mut State, tx: &mut Tx| by_hand(s, at, false, tx))
        }))
}

fn look_for(s: &mut State, at: usize) {
    if s.imports
        .page
        .card(at)
        .is_some_and(|card| card.hand.number.is_none())
    {
        look(s, at);
    }
}

fn answer(s: &State, at: usize, item: &Item, offers: &[Offer], one: usize, gone: bool) -> El {
    let look_of = &s.look;
    let offer = &offers[one];
    let track = &offer.track;
    let own = s
        .imports
        .page
        .card(at)
        .is_some_and(|card| card.hand.found.is_some());
    let on = !item.unconfirmed()
        && (!own && item.one() == Some(one)
            || own && item.track().is_some_and(|chosen| chosen.id == track.id));
    let (wide, long) = columns(s);
    let plays = s.imports.listens.is(&track.id);
    let time = words::length(track).map(words::time).unwrap_or_default();
    let apart = words::difference(&item.song, track);
    let label = [
        tr!("Choose {}", track.title),
        words::mark(offer).unwrap_or_default().to_owned(),
        artists(track),
        time.clone(),
        apart.clone().unwrap_or_default(),
    ];
    let label = label.into_iter().filter(|part| !part.is_empty());
    let label = label.collect::<Vec<_>>().join(", ");
    let key = format!("import-pick-{at}-{one}");

    let mut title = row().gap(7.).items_start();
    if plays {
        let dot = el().size(6., 6.).radius(3.).fill(look_of.accent);
        title = title.child(el().pt(7.).child(dot));
    }
    let title = title.child(
        text(&track.title, Type::RowTitle, look_of.ink)
            .wrap_anywhere()
            .max_lines(3)
            .min_w(0.)
            .help_when_truncated(&track.title),
    );
    let told = col()
        .grow(1.)
        .min_w(0.)
        .py(9.)
        .child(title)
        .child(second(s, item, offers, one));
    // The length matters more when nothing else tells them apart.
    let apart = apart.map(|apart| {
        let (style, ink) = if words::mark(offer).is_some() {
            (Type::Time, look_of.ink2)
        } else {
            (Type::Label, look_of.ink)
        };
        crate::ui::figures::label(&apart, style, ink)
    });
    let time = col()
        .min_w(long)
        .self_center()
        .gap(1.)
        .items_end()
        .child(crate::ui::figures::label(
            &time,
            Type::SecondLine,
            look_of.ink2,
        ))
        .children(apart);
    let side = wide - OUT;
    let chosen = row()
        .absolute(0., 0.)
        .size(side, height::TAB)
        .center()
        .radius(radius::control(height::TAB))
        .fill(look_of.solid)
        .child(Glyph::Check.el(18., look_of.on_solid));
    let mark = el()
        .size(side, height::TAB)
        .child(word(s, &s.tr("Choose"), side))
        .child(motion::lit(chosen, on, s.wheel.reduced.get()));
    let ground = if on { look_of.tone } else { look_of.hover };
    let hint = (one < 5).then(|| (one + 1).to_string());
    let pick = target(look_of, Say::new(&key, &label), true)
        .w_full()
        .min_h(ROW)
        .checked(on)
        .hover_group()
        .items_start()
        .justify_start()
        .gap(if s.class() == Class::Narrow { 8. } else { GAP })
        .pl(OUT + COVER + GAP)
        .pr(OUT + OUT)
        .radius(radius::ROW)
        .fill(ground)
        .hover_fill(look_of.tone)
        .child(told)
        .child(time)
        .child(el().self_center().child(mark))
        .on_aimed_press(
            move |s: &State| aim(s, at, one),
            move |s, tx| choose(s, at, Pick::One(one), tx),
        );
    let pick = match &hint {
        Some(hint) => pick.shortcut_hint(hint.as_str()),
        None => pick,
    };
    let pick = motion::row(pick);
    let pick = match look_of.edge {
        Some(edge) => pick.border(1., edge),
        None => pick,
    };
    let base = el()
        .w_full()
        .child(pick)
        .child(cover(s, at, one, offer, plays).absolute(OUT, 8.));
    // Its cover and its words are on their way.
    if gone { base.opacity(0.) } else { base }
}

/// The cover of an answer plays it. In a room the others would hear it, so there it is a
/// picture.
fn cover(s: &State, at: usize, one: usize, offer: &Offer, plays: bool) -> El {
    let track = &offer.track;
    let url = crate::art::track_url(track);
    let picture = s.image(url.as_deref(), COVER);
    if !listen::offered(s, track) {
        return picture.a11y_hidden();
    }
    let name = if plays {
        s.tr("Pause")
    } else {
        tr!("Listen to {}", track.title)
    };
    let key = format!("import-listen-{at}-{one}");
    let corner = radius::cover(COVER);
    let glyph = if plays { Glyph::Pause } else { Glyph::Play };
    let veil = el()
        .absolute(0., 0.)
        .size(COVER, COVER)
        .radius(corner)
        .center()
        .fill(Color::BLACK.alpha(0.65))
        .group_press()
        .press_fill(Color::BLACK.alpha(0.88))
        .child(glyph.el(18., Color::WHITE));
    let small = disc(row(), 18.)
        .absolute(COVER - 21., COVER - 21.)
        .child(Glyph::Play.el(10., Color::WHITE));
    let (veil, small) = if plays {
        (veil, small.opacity(0.))
    } else {
        (veil.group_opacity(0., 1.), small.group_opacity(1., 0.))
    };
    let track = track.clone();
    let button = target(&s.look, Say::new(&key, &name), false);
    let button = if s.theme.hover_held {
        button
    } else {
        button.hover_group()
    };
    motion::row(button)
        .size(COVER, COVER)
        .radius(corner)
        .press_group()
        .child(picture.absolute(0., 0.))
        .child(small)
        .child(veil)
        .help(if plays { s.tr("Pause") } else { s.tr("Listen") })
        .on_aimed_press(
            move |s: &State| aim(s, at, one),
            move |s, _| listen::toggle(s, &track),
        )
}
