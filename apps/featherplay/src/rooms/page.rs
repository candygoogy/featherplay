use std::time::{Duration, Instant};

use featherplay_controller::controller::SitOut;
use featherplay_core::{text::plain, tr, trn};
use featherplay_integrations::together::NAME_MAX;
use featherplay_store::Settings;
use rune::{Align, Cx, El, Key, KeyEvent, Side, TextEdit, Tx, col, el, row, secret_input};

use super::{
    Control, Entry, Intent, Page, Phase, RoomCode, State, TogetherView, details, dismiss, host,
    lookup, perform, save_name,
};
use crate::ui::motion;
use crate::ui::parts::choice::{self, Room as Fits, Turn};
use crate::ui::parts::menu::{self, Row as Item};
use crate::ui::parts::pop::Entry as _;
use crate::ui::parts::{Can, Glyph, Say, button as pills, dialog, say, target, words};
use crate::ui::tokens::{Type, radius, ring, space};
use crate::ui::{self, Icon};

const PRIVACY: &str =
    "https://github.com/candygoogy/featherplay/blob/main/docs/privacy.md#listen-together";
/// From here the seats stand beside what else the page has.
const BESIDE: f32 = 1000.;
const BETWEEN: f32 = 40.;
/// Two panels side by side.
const TWO: f32 = 560.;
/// The least height of the lit panel.
const STAGE: f32 = 232.;
/// More people than this sit closer together.
const FEW: usize = 8;
/// What stands at either end of a panel's rows and cards.
const EDGE: f32 = 18.;
/// One's own seat in the room.
const YOU: &str = "room-seat-you";
const REMOVE: &str = "room-more-";

/// The room one is in, or the way into one.
pub(crate) fn label(s: &State) -> String {
    match s.rooms.view.as_deref() {
        Some(v) => match v.phase {
            Phase::Connecting => s.tr("Connecting…"),
            Phase::Reconnecting => s.tr("Reconnecting…"),
            Phase::Lost => s.tr("Lost the room"),
            Phase::Open if v.host => s.tr("Your room"),
            Phase::Open => tr!("With {}", host(v)),
        },
        None => s.tr("Listen together"),
    }
}

pub(crate) fn button(s: &State) -> El {
    let active = s.page == Page::Room || s.rooms.view.is_some();
    let label = label(s);
    ui::icon_button(&s.theme, "room", &label, Icon::Room, active).on_press(
        |s: &mut State, tx: &mut Tx| {
            if s.page == Page::Room {
                s.back();
            } else {
                details(s);
                if tx.focus_visible() {
                    // Connecting can leave End as the only action. Never
                    // put it under a second Enter just for opening details.
                    let key = match s.rooms.view.as_deref() {
                        None => "room-start",
                        Some(v) if v.phase == Phase::Lost => "room-rejoin",
                        Some(_) => "room-copy",
                    };
                    tx.focus(key, true);
                }
            }
        },
    )
}

pub(crate) fn view(s: &State, cx: &mut Cx<State>, width: f32) -> El {
    let look = &s.look;
    let v = s.rooms.view.as_deref();
    let (name, line) = match v {
        Some(v) => (heading(s, v), summary(s, cx, v)),
        None => (
            s.tr("Listen together"),
            s.tr(
                /* tr */ "The same song at the same moment, each from their own app.",
            ),
        ),
    };
    ui::scroll("room-page")
        .mount_whole()
        .w(width + 2. * space::TAB_REACH)
        .mx(-space::TAB_REACH)
        .px(space::TAB_REACH)
        .pb(32.)
        .on_key(room_key)
        .child(
            words(&name, Type::PageTitle, look.ink)
                .role("heading")
                .label(&name)
                .wrap_anywhere(),
        )
        .child(
            // Start disappears before Copy is available. Wait on the status, in
            // sight and off the Tab path, so a second Enter cannot end the room.
            ring(look, rune::text(&line), false)
                .font(Type::Text.style())
                .color(look.ink2)
                .self_start()
                .radius(radius::FIELD)
                .key("room-status")
                .role("status")
                .label(&line)
                .focusable(true)
                .tab_index(-1)
                .keyboard_focus_only()
                .on_focus_change_any(|on, tx| {
                    if on {
                        tx.scroll_into_view("room-status");
                        tx.focus_when_shown("room-copy", tx.focus_visible());
                    }
                    tx.live_only();
                })
                .wrap()
                .wrap_anywhere()
                .mt(space::PAGE_GAP),
        )
        .child(body(s, v, width))
}

fn body(s: &State, v: Option<&TogetherView>, width: f32) -> El {
    // With Up next open beside it, a guest's page has nothing more to say.
    let solo = v.is_some_and(|v| !v.host) && s.queue_visible();
    let large = width >= BESIDE;
    let beside = v.is_some() && large && !solo;
    let width = if v.is_some() {
        width
    } else {
        width.min(2. * ui::tokens::width::DIALOG + 20.)
    };
    let left = if beside {
        ((width - BETWEEN) * 0.535).round()
    } else {
        width
    };
    let right = if beside {
        width - BETWEEN - left
    } else {
        width
    };
    let tall = s.wheel.bar_top.get() - crate::chrome::HEIGHT - 94. - s.class().title_lead();
    let tall = if beside {
        tall.max(STAGE)
    } else if solo && large {
        (tall - 92.).max(STAGE)
    } else {
        STAGE
    };
    let (main, other) = match v {
        Some(v) => (
            stage(s, v, (left, tall), large),
            with(s, v, right, beside, solo),
        ),
        None => entry(s, width),
    };
    let still = s.wheel.reduced.get();
    let main = if still {
        main
    } else {
        motion::pane(main, false)
    };
    // Keep the disclosure and its button mounted on either side of the change.
    // Rune can then keep focus in the room when Start or End disappears.
    let rest = col().key("room-info").w(right).child(other).child(fine(s));
    let body = if beside {
        row().gap(BETWEEN).items_start()
    } else {
        col().gap(if v.is_some() { 28. } else { 12. })
    };
    // When the second column changes sides, the outgoing seats or
    // entry cards can fade only in the space the new layout leaves them.
    let main = col().key("room-main").w(left).clip_rounded(0.).child(main);
    body.w(width)
        .pt(if v.is_some() { 20. } else { EDGE })
        .child(main)
        // The second column should never travel across the seats.
        .child(motion::mark(rest, still || large))
}

fn heading(s: &State, v: &TogetherView) -> String {
    if v.host {
        s.tr("Your room")
    } else {
        tr!("{}'s room", host(v))
    }
}

/// What the relay gets to know, and where to read more.
fn fine(s: &State) -> El {
    let look = &s.look;
    let disclosure = s.tr("The relay shares your room name, the current and upcoming songs, playback position, play or pause status and room settings. Each listener streams the music separately.");
    let how = text_button(s, "room-privacy", &s.tr("How it works")).on_press(
        |s: &mut State, tx: &mut Tx| {
            if cfg!(any(test, feature = "probe")) {
                return;
            }
            let failed = |s: &mut State| s.notice(tr!("Couldn't open the link."));
            let opened = tx.open_url_then(PRIVACY, move |s: &mut State, result, _| {
                if result.is_err() {
                    failed(s);
                }
            });
            if opened.is_err() {
                failed(s);
            }
        },
    );
    col()
        .w_full()
        .max_w(520.)
        .pt(18.)
        .gap(6.)
        .children(relay(s))
        .child(words(&disclosure, Type::SecondLine, look.ink2))
        .child(row().ml(-8.).child(how))
}

/// Whose relay it is, if it is not the usual one.
fn relay(s: &State) -> Option<El> {
    let relay = s.settings.listen_together_relay.trim();
    (!relay.is_empty() && relay != Settings::LISTEN_TOGETHER_RELAY).then(|| {
        let said = tr!(
            "Rooms go through the relay at {}, set in the settings file.",
            relay
        );
        words(&said, Type::SecondLine, s.look.ink).wrap_anywhere()
    })
}

/// A word that does something, in line with the text.
fn text_button(s: &State, key: &str, label: &str) -> El {
    let look = &s.look;
    target(look, Say::new(key, label), false)
        .h(28.)
        .px(8.)
        .radius(14.)
        .hover_fill(look.hover)
        .child(say(label, Type::Button, look.ink))
}

/// An action of the room that is shown now, and of no later one.
fn does(s: &State, control: El, intent: Intent) -> El {
    let revision = s.rooms.revision;
    control.on_press(move |s: &mut State, tx: &mut Tx| {
        if s.page == Page::Room && revision == s.rooms.revision {
            perform(s, intent);
            match intent {
                Intent::Start if matches!(s.rooms.entry, Entry::Starting) => {
                    tx.focus("room-status", tx.focus_visible());
                }
                // Its button goes at once, and the next one ends the room.
                Intent::Rejoin => tx.focus("room", tx.focus_visible()),
                Intent::Leave => tx.focus_when_shown("room-start", tx.focus_visible()),
                _ => {}
            }
        }
    })
}

// The people

/// The people of the room in the light of the song that all of them hear.
fn stage(s: &State, v: &TogetherView, (width, tall): (f32, f32), large: bool) -> El {
    let look = &s.look;
    let still = s.wheel.reduced.get();
    let many = v.members.len() > FEW;
    let narrow = width < 560.;
    let (seat, face, gap) = match (many, large, narrow) {
        (true, ..) => (84., 60., 10.),
        (_, true, _) => (128., 112., 18.),
        (_, _, true) => (86., 72., 12.),
        _ => (92., 80., 18.),
    };
    let draw = Seats { s, seat, face };
    let mut seats: Vec<_> = (0..v.members.len()).map(|i| draw.person(v, i)).collect();
    if v.host && v.phase == Phase::Open && v.members.len() < 2 && !v.settings.locked {
        seats.extend([draw.free(0), draw.free(1)]);
    }
    let side = if narrow { 12. } else { 20. };
    let inner = width - 2. * side;
    let resized = s.rooms.laid.replace(width) != width;
    let highs: Vec<_> = seats.iter().map(|(_, high)| *high).collect();
    let (places, high) = places(&highs, inner, seat, gap);
    let seats = seats.into_iter().zip(places).map(|((one, _), (x, y))| {
        // The same one keeps its key wherever it goes.
        motion::seat(one.absolute(x, y), resized, still)
    });
    let base = col()
        .key("room-seats")
        .w(inner)
        // A page that was just opened has everybody in place.
        .mount_whole()
        .role("list")
        .label(trn!("{n} listening" | "{n} listening" % v.members.len()));
    // A seat can vanish while Copy takes focus. Reveal it once against
    // the new height. A name or status change leaves a manual scroll alone.
    let follow = el()
        .key(format!("room-seats-at-{high}"))
        .absolute(0., 0.)
        .size(0., 0.)
        .on_mount(|_: &mut State, tx| {
            if tx.focus_visible() && tx.focused() == Some("room-copy") {
                tx.scroll_center("room-copy");
            }
            tx.live_only();
        });
    let seats = motion::fits(base.children(seats).child(follow), high, resized || still);
    let light = crate::preferences::song_light(s);
    let edge = look.edge.unwrap_or(look.hair);
    col()
        .key("room-stage")
        .w(width)
        .min_h(tall)
        .px(side)
        .py(26.)
        .gap(if large { 32. } else { 20. })
        .center()
        .radius(20.)
        .clip_rounded(20.)
        .fill(look.raised)
        .border(1., edge)
        .children(light.map(|(song, light)| {
            let light = light
                .key(format!("room-light-{song}"))
                .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                .inert();
            motion::answers(light, still)
        }))
        .child(seats)
        .child(
            col().w_full().child(away(s, v)).child(
                col()
                    .key("room-invite-controls")
                    .w_full()
                    .child(code(s, v))
                    .child(acts(s, v)),
            ),
        )
}

/// Where seats this high stand, in lines that are centred, and how high all of
/// them are.
fn places(highs: &[f32], width: f32, seat: f32, gap: f32) -> (Vec<(f32, f32)>, f32) {
    let line = (((width + gap) / (seat + gap)) as usize).max(1);
    let mut places = Vec::with_capacity(highs.len());
    let mut top = 0.;
    for (i, highs) in highs.chunks(line).enumerate() {
        if i > 0 {
            top += gap;
        }
        let n = highs.len() as f32;
        let left = (width - n * seat - (n - 1.) * gap) * 0.5;
        places.extend((0..highs.len()).map(|i| (left + i as f32 * (seat + gap), top)));
        top += highs.iter().copied().fold(0., f32::max);
    }
    (places, top)
}

/// What stands for a name without a picture: its first letter or digit, never an emoji or
/// a sign that comes before it.
pub(super) fn letter(name: &str) -> String {
    let first = name.chars().find(|c| c.is_alphanumeric());
    first.unwrap_or('?').to_uppercase().collect()
}

/// A seat and how high it is.
type Seat = (El, f32);

struct Seats<'a> {
    s: &'a State,
    seat: f32,
    face: f32,
}

impl Seats<'_> {
    fn initial(&self) -> Type {
        match self.face {
            ..70. => Type::PanelHead,
            70. ..100. => Type::PageTitle,
            _ => Type::SongTitle,
        }
    }

    fn face(&self, name: &str) -> El {
        let look = &self.s.look;
        let first = letter(name);
        let (fill, edge) = if self.s.theme.dark {
            (
                rune::Color::WHITE.alpha(0.11),
                rune::Color::WHITE.alpha(0.08),
            )
        } else {
            (
                rune::Color::WHITE.alpha(0.65),
                rune::Color::BLACK.alpha(0.06),
            )
        };
        row()
            .size(self.face, self.face)
            .radius(self.face * 0.5)
            .center()
            .fill(fill)
            .border(1., look.edge.unwrap_or(edge))
            .child(say(&first, self.initial(), look.light.ink))
    }

    /// Between the face and the name.
    fn under(&self) -> f32 {
        if self.face < 70. { 7. } else { 10. }
    }

    fn named(&self, face: El, name: &str, under: &str) -> Seat {
        let look = &self.s.look;
        let mut high = self.face + self.under() + Type::Button.style().line_height;
        let name = say(name, Type::Button, look.light.ink)
            .max_w(self.seat)
            .help_when_truncated(name);
        let mut base = col()
            .w(self.seat)
            .items_center()
            .child(face)
            .child(name.mt(self.under()));
        if !under.is_empty() {
            base = base.child(say(under, Type::SecondLine, look.light.ink2));
            high += Type::SecondLine.style().line_height;
        }
        (base, high)
    }

    /// A place that somebody can still take.
    fn free(&self, nth: usize) -> Seat {
        let look = &self.s.look;
        let face = row()
            .size(self.face, self.face)
            .radius(self.face * 0.5)
            .center()
            .border(1.5, look.light.ink2)
            .child(Glyph::Artist.el(22., look.light.ink2));
        let name = self.s.tr(/* tr */ "A friend");
        let base = col()
            .key(format!("room-free-{nth}"))
            .a11y_hidden()
            .w(self.seat)
            .items_center()
            .child(face)
            .child(say(&name, Type::Text, look.light.ink2).mt(self.under()));
        let high = self.face + self.under() + Type::Text.style().line_height;
        (base, high)
    }

    fn person(&self, v: &TogetherView, i: usize) -> Seat {
        let s = self.s;
        let person = &v.members[i];
        let you = v.you.as_ref() == Some(&person.id);
        let out = v.cant_hear.contains(&person.id);
        let name = plain(person.name.trim());
        let shown = if you { s.tr("You") } else { name.to_string() };
        let role = if person.host {
            s.tr("Host")
        } else {
            String::new()
        };
        let mut label = shown.clone();
        if !role.is_empty() {
            label = format!("{label}, {role}");
        }
        if out {
            label = format!(
                "{label}. {}",
                s.tr("Can't hear this song in their country. Back at the next one.")
            );
        }
        let face = self.face(&name);
        let mut face = el()
            .size(self.face, self.face)
            .child(if out || v.phase == Phase::Lost {
                face.opacity(0.45)
            } else {
                face
            });
        if v.phase == Phase::Open && v.host && !you && !person.host {
            face = face.child(self.more(i, &name));
        }
        let key = if you {
            YOU.to_owned()
        } else {
            format!("room-seat-{}", person.id)
        };
        let (base, high) = self.named(face, &shown, &role);
        (base.key(key).role("listitem").label(label), high)
    }

    /// The small button on a seat, always there for the host, and its menu.
    fn more(&self, i: usize, name: &str) -> El {
        let s = self.s;
        let look = &s.look;
        let key = remove_key(s, i);
        let label = tr!("More about {}", name);
        let open = s.rooms.seat == Some((s.rooms.roster, i));
        let base = target(look, Say::new(&key, &label), false)
            .size(28., 28.)
            .radius(14.)
            .fill(look.ground)
            .border(1., look.edge.unwrap_or(look.hair))
            .hover_fill(look.ground.mix(look.ink, 0.12))
            .expanded(open)
            .child(Glyph::More.el(16., look.ink));
        let (revision, roster) = (s.rooms.revision, s.rooms.roster);
        let base = base
            .on_press(move |s: &mut State| {
                if s.page == Page::Room && revision == s.rooms.revision {
                    s.presses.opened();
                    s.rooms.seat = (!open).then_some((roster, i));
                }
            })
            .absolute(
                self.face - if self.face < 100. { 22. } else { 28. },
                self.face - 28.,
            );
        if !open {
            return base;
        }
        let mut panel = menu::menu(look, "room-seat-menu", &label, &key, 224.)
            .modal(true, |s: &mut State| {
                s.post().send(|s: &mut State| s.rooms.seat = None)
            })
            .modal_wheel_outside(true)
            .anchored_fit(key.as_str(), Side::Bottom, Align::Start, 4.)
            .child(menu::sub(look, name));
        let remove = s.tr(/* tr */ "Remove from the room");
        let of = Item {
            glyph: Some(Glyph::Close),
            ..Item::default()
        };
        let row = menu::item(look, Say::new("room-remove", &remove), of);
        panel = panel.child(row.on_entry(move |s: &mut State, tx: &mut Tx| {
            let mine = s.rooms.seat.take() == Some((roster, i));
            if mine && s.page == Page::Room && revision == s.rooms.revision {
                perform(s, Intent::Remove(i));
                tx.focus("room-copy", tx.focus_visible());
            }
        }));
        let panel = crate::frosted::Surface::Menu.apply(s, panel);
        base.portal("home-popup", motion::pop(panel, s.wheel.reduced.get()))
    }
}

/// Who cannot hear the song, in a sentence.
fn away(s: &State, v: &TogetherView) -> El {
    let out = |m: &&featherplay_integrations::together::Member| {
        v.cant_hear.contains(&m.id) && v.you.as_ref() != Some(&m.id)
    };
    let names: Vec<_> = v.members.iter().filter(out).collect();
    let line = match names.as_slice() {
        [] => String::new(),
        [one] => tr!(
            "{} can't hear this song in their country. Back at the next one.",
            plain(one.name.trim())
        ),
        more => tr!(
            "{} people can't hear this song in their country. Back at the next one.",
            more.len()
        ),
    };
    let line = (!line.is_empty()).then(|| {
        words(&line, Type::Text, s.look.light.ink)
            .align(Align::Center)
            .wrap_anywhere()
    });
    above(s, "room-away", line)
}

/// A line over the buttons, which makes room for itself.
fn above(s: &State, key: &str, line: Option<El>) -> El {
    let still = s.wheel.reduced.get();
    let open = line.is_some();
    let line = line.map(|line| motion::answers(line.key(format!("{key}-line")), still).pb(16.));
    let line = col().key(key).w_full().items_center().children(line);
    motion::opens(line, open, still)
}

/// The code, for somebody who is told it aloud.
fn code(s: &State, v: &TogetherView) -> El {
    let shown = s.rooms.show_code && v.phase == Phase::Open;
    let code = v.code.as_deref().filter(|_| shown);
    let code = code.and_then(RoomCode::parse).map(|code| {
        say(code.as_str(), Type::Section, s.look.light.ink)
            .secure()
            .revealed(true)
    });
    let line = above(s, "room-code-shown", code);
    if !shown || s.wheel.reduced.get() {
        return line;
    }
    // The first reveal can finish before the code has unfolded. Keep the
    // buttons above the player as it grows, without centring the whole page.
    line.chain_on_layout_tx(|s: &mut State, [_, _, _, h], tx| {
        // A fresh view while scrolling must not start another reveal.
        if h > s.rooms.code_height {
            s.rooms.code_height = h;
            tx.scroll_into_view("room-invite-controls");
        }
        tx.live_only();
    })
}

/// What the room offers, the way in for others first.
fn acts(s: &State, v: &TogetherView) -> El {
    let look = &s.look;
    let mut line = row()
        .key("room-sharing")
        .w_full()
        .flex_wrap()
        .justify_center()
        .center_y()
        .gap(8.);
    let pill = |key: &str, label: &str, solid, glyph| {
        pills::pill(look, Say::new(key, label), solid, glyph)
            .h(36.)
            .radius(18.)
    };
    let open = v.phase == Phase::Open;
    if open && !v.host && !v.following {
        let label = s.tr("Catch up");
        line = line.child(does(
            s,
            pill("room-catch", &label, true, None),
            Intent::CatchUp,
        ));
    }
    if v.phase == Phase::Lost && v.code.is_some() {
        let label = s.tr("Rejoin");
        line = line.child(does(
            s,
            pill("room-rejoin", &label, true, None),
            Intent::Rejoin,
        ));
    }
    if open && v.code.as_deref().and_then(RoomCode::parse).is_some() {
        let first = v.host || v.following;
        let label = s.tr("Copy invite link");
        line = line.child(copies(
            s,
            pill("room-copy", &label, first, Some(Glyph::Link)),
        ));
        let shown = s.rooms.show_code;
        let label = s.tr(if shown {
            /* tr */
            "Hide the code"
        } else {
            /* tr */
            "Show the code"
        });
        let revision = s.rooms.revision;
        let show =
            pill("room-reveal", &label, false, None).on_press(move |s: &mut State, tx: &mut Tx| {
                if revision == s.rooms.revision && s.page == Page::Room {
                    s.rooms.show_code = !s.rooms.show_code;
                    s.rooms.code_height = 0.;
                    tx.scroll_into_view("room-invite-controls");
                }
            });
        line = line.child(show);
    }
    let label = s.tr(if v.host {
        "End the room"
    } else {
        "Leave the room"
    });
    let leave = target(look, Say::new("room-leave", &label), false)
        .h(36.)
        .px(16.)
        .radius(18.)
        .hover_fill(look.hover)
        .child(say(&label, Type::Button, look.light.ink));
    line.child(does(s, leave, Intent::Leave))
}

fn copies(s: &State, button: El) -> El {
    let revision = s.rooms.revision;
    button.on_press(move |s: &mut State, tx: &mut Tx| {
        if cfg!(any(test, feature = "probe"))
            || s.page != Page::Room
            || revision != s.rooms.revision
        {
            return;
        }
        if let Some(code) = s
            .rooms
            .view
            .as_deref()
            .filter(|v| v.phase == Phase::Open)
            .and_then(|v| v.code.as_deref())
            .and_then(RoomCode::parse)
        {
            tx.copy_then(code.link(), move |s: &mut State, result, _| {
                if revision == s.rooms.revision {
                    s.copied(
                        result.is_ok(),
                        /* tr */ "Copied. Send it to a friend.",
                        /* tr */ "Couldn't copy the link. Try again.",
                    );
                }
            });
        }
    })
}

// What stands beside them

fn with(s: &State, v: &TogetherView, width: f32, beside: bool, solo: bool) -> El {
    let mut base = col().w_full().gap(32.);
    if v.host && v.phase == Phase::Open {
        base = base.child(settings(s, v, width));
    }
    if solo || s.queue_visible() {
        return base;
    }
    let name = if v.phase == Phase::Lost {
        s.tr("Up next")
    } else if v.host {
        s.tr(/* tr */ "Next for everyone")
    } else {
        tr!("{} plays next", host(v))
    };
    let shown = beside || !v.host || v.phase != Phase::Open;
    let used = if v.host && beside { 480. } else { 230. };
    base.children(shown.then(|| coming(s, &name, used)).flatten())
}

/// The songs after this one, as many as the window has room for.
fn coming(s: &State, name: &str, used: f32) -> Option<El> {
    let look = &s.look;
    let next = &s.player.as_ref()?.upcoming;
    if next.is_empty() {
        return None;
    }
    let room = s.wheel.bar_top.get() - crate::chrome::HEIGHT - used;
    let count = ((room / 52.) as usize).clamp(3, 9);
    let mut rows = col().w_full().pt(10.).role("list").label(name);
    for (i, track) in next.iter().take(count).enumerate() {
        let title = plain(&track.title);
        let by = plain(&crate::controls::artists(track)).to_string();
        let lines = col()
            .grow(1.)
            .min_w(0.)
            .child(say(&title, Type::RowTitle, look.ink).help_when_truncated(title.as_ref()))
            .child(say(&by, Type::SecondLine, look.ink2).help_when_truncated(&by));
        let time = track.duration.map(crate::ui::times::length);
        rows = rows.child(
            row()
                .key(format!("room-next-{i}"))
                .role("listitem")
                .label(format!("{title}, {by}"))
                .w_full()
                .h(52.)
                .gap(14.)
                .center_y()
                .child(
                    s.image(track.thumbnail.as_deref(), 40.)
                        .radius(radius::cover(40.)),
                )
                .child(lines)
                .children(time.map(|t| say(&t, Type::Clock, look.ink2))),
        );
    }
    let head = say(name, Type::Section, look.ink)
        .role("heading")
        .label(name);
    Some(col().key("room-next").w_full().child(head).child(rows))
}

/// Settings one under the other, with a line between them.
fn panel(s: &State, rows: impl IntoIterator<Item = El>) -> El {
    let look = &s.look;
    let mut base = col().w_full().radius(radius::SURFACE).fill(look.raised);
    if let Some(edge) = look.edge {
        base = base.border(1., edge);
    }
    for (i, line) in rows.into_iter().enumerate() {
        if i > 0 {
            base = base.child(el().h(1.).mx(EDGE).fill(look.hair));
        }
        base = base.child(line);
    }
    base
}

fn line(s: &State, name: &str, what: &str, control: El, under: bool) -> El {
    let look = &s.look;
    let lines = col()
        .grow(1.)
        .min_w(0.)
        .child(words(name, Type::RowTitle, look.ink))
        .child(words(what, Type::SecondLine, look.ink2));
    let base = if under {
        col().gap(10.)
    } else {
        row().gap(14.).center_y()
    };
    base.w_full()
        .min_h(58.)
        .px(EDGE)
        .py(10.)
        .child(lines)
        .child(control)
}

/// Who may pause and skip, before a room is started and in it.
fn who(s: &State, now: Control, width: f32, act: impl Fn(&mut State, Control) + 'static) -> El {
    let names = [s.tr("Only me"), s.tr("Everyone")];
    let names = [names[0].as_str(), names[1].as_str()];
    let of = [
        ("room-host", Control::Host),
        ("room-everyone", Control::Everyone),
    ];
    let beside = width - 2. * EDGE - 14. - 150.;
    let under = choice::answer_width(&names) > beside;
    let room = if under {
        Fits::All(width - 2. * EDGE)
    } else {
        Fits::UpTo(beside)
    };
    let asked = choice::Answers {
        label: &s.tr("Who can pause and skip"),
        key: "room-who",
        names: &names,
        keys: &|i| of[i].0.to_owned(),
        chosen: of.iter().position(|(_, c)| *c == now),
        room,
        can: Can::Yes,
    };
    let control = choice::answers(s, &asked, move |s, _, i| act(s, of[i].1));
    line(
        s,
        &s.tr(/* tr */ "Pause and skip"),
        &s.tr(/* tr */ "Anyone can pause for themselves"),
        control,
        under,
    )
}

fn settings(s: &State, v: &TogetherView, width: f32) -> El {
    let now = s.rooms.wanted(v);
    let revision = s.rooms.revision;
    let act = move |s: &mut State, control| {
        if s.page == Page::Room && revision == s.rooms.revision {
            perform(s, Intent::Control(control));
        }
    };
    let toggle = |key: &str, name: &str, what: &str, on, intent| {
        let turn = Turn::of(s, key, on);
        let control = choice::switch(&s.look, Say::new(key, name), turn).description(what);
        line(s, name, what, does(s, control, intent), false)
    };
    let skip = s.tr(if now.skip_unplayable {
        /* tr */
        "Skipped when most can't hear it"
    } else {
        /* tr */
        "They sit it out and rejoin"
    });
    let lock = s.tr(if now.locked {
        "No one new can join"
    } else if v.suggest_lock {
        "Lock the room to keep them out"
    } else {
        /* tr */
        "New people can still join"
    });
    let rows = [
        who(s, now.control, width, act),
        toggle(
            "room-skip",
            &s.tr("Skip songs most guests can't hear"),
            &skip,
            now.skip_unplayable,
            Intent::Skip,
        ),
        toggle(
            "room-lock",
            &s.tr("Lock the room"),
            &lock,
            now.locked,
            Intent::Lock,
        ),
    ];
    let name = s.tr(/* tr */ "What friends can do");
    let head = say(&name, Type::Section, s.look.ink)
        .role("heading")
        .label(&name);
    col().w_full().gap(12.).child(head).child(panel(s, rows))
}

// The way in

fn entry(s: &State, width: f32) -> (El, El) {
    let look = &s.look;
    if s.settings.listen_together_relay.trim().is_empty() {
        let line = s.tr("Listen together isn't available right now");
        return (words(&line, Type::Text, look.ink), col());
    }
    let two = width >= TWO;
    let each = if two { (width - 20.) * 0.5 } else { width };
    let card = |name: &str, line: &str, end: El| {
        col()
            .w(each)
            .padding(EDGE)
            .radius(radius::SURFACE)
            .fill(look.raised)
            .border(
                if look.edge.is_some() { 1. } else { 0. },
                look.edge.unwrap_or(look.hair),
            )
            .child(
                say(name, Type::Section, look.ink)
                    .role("heading")
                    .label(name),
            )
            .child(words(line, Type::Text, look.ink2).pt(4.).pb(12.))
            .child(end)
    };
    let busy = !matches!(s.rooms.entry, Entry::Ready);
    let starting = matches!(s.rooms.entry, Entry::Starting);
    let label = s.tr(if starting {
        "Opening the room…"
    } else {
        "Start a room"
    });
    let mut say_start = Say::new("room-start", &label);
    if busy {
        say_start = say_start.can(Can::Busy);
    }
    let start = pills::pill(look, say_start, true, None).h(36.).radius(18.);
    let start = if busy {
        start
    } else {
        does(s, start, Intent::Start)
    };
    let name = s.tr("Start a room");
    let line = s.tr(
        /* tr */ "You choose the songs. Friends come in with a link.",
    );
    let start = card(&name, &line, row().child(start));
    let name = s.tr("Join a room");
    let line = s.tr("Paste the link a friend sent, or type their code.");
    let join = card(&name, &line, code_field(s));
    let cards = if two { row().gap(20.) } else { col().gap(12.) };
    let cards = cards.key("room-entry").w(width).child(start).child(join);
    let who = panel(
        s,
        [who(
            s,
            if s.settings.listen_together_everyone {
                Control::Everyone
            } else {
                Control::Host
            },
            width,
            |s, control| super::set_defaults(s, |room| room.control = control),
        )],
    );
    (cards, col().w_full().child(who).child(seen_as(s)))
}

fn seen_as(s: &State) -> El {
    let look = &s.look;
    let name = &s.settings.listen_together_name;
    let name = if name.is_empty() { "Host" } else { name };
    row()
        .key("room-name-summary")
        .w_full()
        .pt(16.)
        .gap(4.)
        .center_y()
        .child(
            say(
                &s.tr(/* tr */ "Friends see you as"),
                Type::SecondLine,
                look.ink2,
            )
            .shrink_by(0.),
        )
        .child(
            say(name, Type::Button, look.ink)
                .shrink()
                .help_when_truncated(name),
        )
        .child(
            text_button(s, "room-edit-name", &s.tr("Change"))
                .shrink_by(0.)
                .on_press(|s: &mut State| {
                    s.rooms.name = Some(TextEdit::new(s.settings.listen_together_name.clone()));
                }),
        )
}

fn code_field(s: &State) -> El {
    let look = &s.look;
    let label = s.tr("Link or code");
    let joining = matches!(s.rooms.entry, Entry::Joining);
    let looking = matches!(s.rooms.entry, Entry::Looking(_));
    let wrong = s
        .rooms
        .refused()
        .then(|| s.tr("No room with that code. Check it with your friend, or ask for the link."));
    let (thick, edge) = match (&wrong, look.edge) {
        (Some(_), _) => (1.5, look.ink),
        (None, Some(edge)) => (1., edge),
        _ => (1., look.field_edge),
    };
    let input = secret_input(&s.rooms.input, Type::Text.style())
        .key("room-code")
        .label(label.clone())
        .max_len(512)
        .placeholder(format!("\u{2009}{label}"), look.ink2)
        .h(40.)
        .px(12.)
        .py(9.)
        .grow(1.)
        .min_w(0.)
        .radius(radius::FIELD)
        .fill(look.field)
        .border(thick, edge)
        .color(look.ink)
        .selection_style(look.selection())
        .on_secret_edit_opt(|s: &mut State| {
            (s.page == Page::Room
                && s.rooms.view.is_none()
                && matches!(s.rooms.entry, Entry::Ready))
            .then_some(&mut s.rooms.input)
        })
        .on_submit(|s: &mut State, _: &mut Tx| check_invite(s));
    let input = match &wrong {
        Some(what) => input.invalid(true).description(what.as_str()),
        None => input,
    };
    let name = s.tr(if joining {
        "Joining…"
    } else if looking {
        "Checking…"
    } else {
        "Join"
    });
    let mut of = Say::new("room-preview", &name);
    let empty = s.rooms.input.is_empty();
    let why = s.tr("Paste the link a friend sent, or type their code.");
    if looking || joining {
        of = of.can(Can::Busy);
    } else if empty {
        of = of.can(Can::No(&why));
    }
    let join = pills::pill(look, of, false, None)
        .h(40.)
        .radius(20.)
        .shrink_by(0.);
    let join = if looking || joining || empty {
        join
    } else {
        join.on_press(check_invite)
    };
    let wrong = wrong.map(|what| {
        let line = crate::ui::parts::setting::wrong(look, &what).pt(10.);
        motion::answers(line.key("room-wrong"), s.wheel.reduced.get()).on_mount(
            |_: &mut State, tx| {
                // The answer can come after someone has tabbed to another row.
                match tx.focused() {
                    None | Some("room-code" | "room-preview") => {
                        tx.scroll_into_view("room-invite-field");
                    }
                    Some(key) if tx.focus_visible() && tx.focus_within("room-page") => {
                        tx.scroll_into_view(key.to_owned());
                    }
                    _ => {}
                }
                tx.live_only();
            },
        )
    });
    let stop = looking.then(|| {
        let stop = text_button(s, "room-cancel", &s.tr("Cancel")).on_press(dismiss);
        let stop = row().pt(8.).ml(-8.).child(stop);
        motion::answers(stop.key("room-looking"), s.wheel.reduced.get())
    });
    let told = wrong.or(stop);
    let open = told.is_some();
    let told = col().key("room-told").w_full().children(told);
    col()
        .key("room-invite-field")
        .w_full()
        .child(row().w_full().gap(8.).child(input).child(join))
        .child(motion::opens(told, open, s.wheel.reduced.get()))
}

fn check_invite(s: &mut State) {
    if s.page != Page::Room || !matches!(s.rooms.entry, Entry::Ready) || s.rooms.view.is_some() {
        return;
    }
    if let Some(code) = s.rooms.input.expose_secret(RoomCode::parse) {
        lookup(s, code);
    } else {
        s.rooms.refuse();
    }
}

// What is asked over the page

/// Whether a question of the rooms stands over the page.
pub(crate) fn asks(s: &State) -> bool {
    s.rooms.view.is_none()
        && (matches!(s.rooms.entry, Entry::Confirm(_))
            || (s.rooms.name.is_some() && s.page == Page::Room))
}

/// Not now, or nothing changed.
pub(crate) fn leave_question(s: &mut State) {
    if matches!(s.rooms.entry, Entry::Confirm(_)) {
        dismiss(s);
    } else {
        s.rooms.name = None;
    }
}

pub(crate) fn question(s: &State, window: f32) -> El {
    match &s.rooms.entry {
        Entry::Confirm(peek) => join(s, peek, window),
        _ => rename(s, window),
    }
}

fn confirm(s: &mut State, tx: &mut Tx) {
    perform(s, Intent::Join);
    if s.page == Page::Room {
        tx.focus_when_shown("room-status", tx.focus_visible());
    } else {
        tx.focus_when_shown("room-copy", tx.focus_visible());
    }
}

fn name_field(s: &State, hint: &str, submit: fn(&mut State, &mut Tx)) -> El {
    let look = &s.look;
    let label = s.tr("Your name in the room");
    let empty = TextEdit::default();
    let edit = s.rooms.name.as_ref().unwrap_or(&empty);
    let field = choice::field(look, Say::new("room-name", &label), edit, "", None)
        .max_len(NAME_MAX)
        .on_edit_opt(|s: &mut State| s.rooms.name.as_mut())
        .on_submit(submit);
    col()
        .w_full()
        .gap(8.)
        .child(field)
        .child(words(hint, Type::SecondLine, look.ink2))
}

fn rename(s: &State, window: f32) -> El {
    let title = s.tr("Your name in the room");
    let (cancel, save) = (s.tr("Cancel"), s.tr("Save"));
    let face = seat_face(s, &s.settings.listen_together_name);
    let hint = s.tr("Left empty, friends see “Host”.");
    let keep = |s: &mut State, _: &mut Tx| {
        save_name(s);
    };
    let says = [
        dialog::head(s, face, &title, None),
        name_field(s, &hint, keep),
    ];
    let answers = dialog::answers(
        dialog::wide(window) - 2. * dialog::PAD,
        [
            (
                &cancel,
                dialog::answer(s, "room-cancel-name", &cancel, false)
                    .on_entry(|s, _| leave_question(s)),
            ),
            (
                &save,
                dialog::answer(s, "room-save-name", &save, true).on_entry(keep),
            ),
        ],
    );
    dialog::question(s, "room-name-dialog", &title, window, says, answers)
        .focus_return("room-edit-name")
        .on_mount(|s: &mut State, tx| {
            s.presses.opened();
            if let Some(edit) = &mut s.rooms.name {
                let all = edit.text.len();
                edit.set_selection(0, all);
            }
            tx.focus("room-name", true);
        })
}

fn seat_face(s: &State, name: &str) -> El {
    let name = if name.is_empty() { "Host" } else { name };
    crate::account::face(s, name, None, 56.)
}

fn join(s: &State, peek: &featherplay_integrations::together::socket::Peek, window: f32) -> El {
    let title = match &peek.host {
        Some(host) => tr!("Join {}'s room?", host),
        None => s.tr("Join a room"),
    };
    let count =
        (peek.members > 1).then(|| trn!("{n} listening" | "{n} listening" % peek.members as usize));
    let face = seat_face(s, peek.host.as_deref().unwrap_or_default());
    let line = s.tr("You'll hear what they play, at the same moment.");
    let hint = s.tr(
        // Only the relay knows the next number. Named guests don't count, and others may leave.
        "Optional. Leave it blank for a name like “Guest 2”.",
    );
    let (no, yes) = (s.tr("Not now"), s.tr("Join"));
    let revision = s.rooms.revision;
    let label = s.tr("Your name in the room");
    let named = col()
        .w_full()
        .gap(8.)
        .child(say(&label, Type::Button, s.look.ink).a11y_hidden())
        .child(name_field(s, &hint, confirm));
    let mut says = vec![
        dialog::head(s, face, &title, count.as_deref()),
        words(&line, Type::Text, s.look.ink2),
    ];
    says.extend(relay(s));
    says.push(named);
    let answers = dialog::answers(
        dialog::wide(window) - 2. * dialog::PAD,
        [
            (
                &no,
                dialog::answer(s, "room-cancel", &no, false).on_entry(|s, _| leave_question(s)),
            ),
            (
                &yes,
                dialog::answer(s, "room-join", &yes, true).on_entry(move |s, tx| {
                    if revision == s.rooms.revision {
                        confirm(s, tx);
                    }
                }),
            ),
        ],
    );
    dialog::question(s, "room-join-dialog", &title, window, says, answers).on_mount(
        |s: &mut State, tx| {
            s.presses.opened();
            tx.focus("room-name", true);
        },
    )
}

// The keyboard

fn remove_key(s: &State, index: usize) -> String {
    format!("{REMOVE}{}-{index}", s.rooms.roster)
}

// When a control disappears, the nearest remaining button can be Leave.
// Enter still activates it after a mouse click, even without a visible ring.
pub(crate) fn restore_focus(s: &State, tx: &mut Tx) {
    let Some(key) = tx.focused() else { return };
    let Some(v) = s.rooms.view.as_deref() else {
        if key == "room-status" && matches!(s.rooms.entry, Entry::Ready) {
            tx.focus("room-start", tx.focus_visible());
            tx.scroll_into_view("room-start");
        }
        return;
    };
    let open = v.phase == Phase::Open;
    let sharing = open && v.code.as_deref().and_then(RoomCode::parse).is_some();
    let gone = match key {
        "room-copy" | "room-reveal" => !sharing,
        "room-catch" => !open || v.host || v.following,
        "room-rejoin" => v.phase != Phase::Lost || v.code.is_none(),
        "room-host" | "room-everyone" | "room-skip" | "room-lock" => !open || !v.host,
        "room-start" | "room-code" | "room-preview" | "room-edit-name" | "room-cancel" => true,
        "room-remove" => s.rooms.seat.is_none(),
        _ => key.strip_prefix(REMOVE).is_some_and(|seat| {
            !open
                || !v.host
                || !seat
                    .split_once('-')
                    .is_some_and(|(n, _)| n.parse() == Ok(s.rooms.roster))
        }),
    };
    if !gone {
        return;
    }
    let target = if sharing { "room-copy" } else { "room-status" };
    tx.focus(target, tx.focus_visible());
    tx.scroll_into_view(target);
}

/// The arrows go through the seats and then what the room offers. Home and End
/// are the first of them and the way out.
fn room_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !event.mods.is_empty()
        || s.page != Page::Room
        || s.rooms.seat.is_some()
        || tx.text_focused()
        || !matches!(
            event.key,
            Key::Home | Key::End | Key::Up | Key::Down | Key::Left | Key::Right | Key::Escape
        )
    {
        return false;
    }
    if event.key == Key::Escape {
        if tx.key_repeat() {
            return false;
        }
        s.back();
        if s.page != Page::Room {
            tx.return_focus("room", true);
        }
        return true;
    }
    let Some(v) = s.rooms.view.as_deref() else {
        return false;
    };
    let mut keys = Vec::new();
    if v.phase == Phase::Open && v.host {
        for (i, m) in v.members.iter().enumerate() {
            if !m.host && v.you.as_ref() != Some(&m.id) {
                keys.push(remove_key(s, i));
            }
        }
    }
    let seats = keys.len();
    let open = v.phase == Phase::Open;
    let there = [
        ("room-catch", open && !v.host && !v.following),
        ("room-rejoin", v.phase == Phase::Lost && v.code.is_some()),
        ("room-copy", open && v.code.is_some()),
        ("room-reveal", open && v.code.is_some()),
        ("room-leave", true),
    ];
    keys.extend(
        there
            .iter()
            .filter(|(_, on)| *on)
            .map(|(k, _)| (*k).to_owned()),
    );
    let last = keys.len() - 1;
    let now = tx
        .focused()
        .and_then(|key| keys.iter().position(|k| k == key));
    let to = match (&event.key, now) {
        (Key::Home, _) => seats,
        (Key::End, _) => last,
        // Elsewhere on the page they are the page's own.
        (_, None) => return false,
        (Key::Up | Key::Left, Some(i)) => i.saturating_sub(1),
        (_, Some(i)) => (i + 1).min(last),
    };
    tx.focus(keys[to].as_str(), true);
    tx.scroll_into_view(keys[to].as_str());
    s.wheel.stop();
    true
}

// What it says

/// What goes on in the room, in one line.
fn summary(s: &State, cx: &Cx<State>, v: &TogetherView) -> String {
    let who = match (v.settings.control, v.host) {
        (Control::Everyone, _) => tr!("Everyone can pause and skip").to_owned(),
        (_, true) => tr!("Only you can pause and skip").to_owned(),
        _ => tr!("Only {} can pause and skip", host(v)),
    };
    match v.phase {
        Phase::Connecting => tr!("Connecting…").to_owned(),
        Phase::Reconnecting => tr!("Reconnecting…").to_owned(),
        Phase::Lost => tr!("Lost the room. Your music keeps playing.").to_owned(),
        Phase::Open if v.host_away => match v.host_due {
            Some(due) => tr!(
                "Waiting for {} to come back… {}",
                host(v),
                countdown(cx, due)
            ),
            None => tr!("Waiting for {} to come back…", host(v)),
        },
        Phase::Open if v.host && v.members.len() < 2 => {
            tr!(
                /* tr */ "Send the link. Friends hear what you play, at the same moment."
            )
            .to_owned()
        }
        Phase::Open => {
            let status = (!v.host && !s.hidden)
                .then(|| guest_status(cx, v))
                .flatten();
            status.unwrap_or_else(|| {
                let count = trn!("{n} listening" | "{n} listening" % v.members.len());
                format!("{count}. {who}.")
            })
        }
    }
}

fn guest_status(cx: &Cx<State>, v: &TogetherView) -> Option<String> {
    Some(match &v.sitting_out {
        _ if !v.following => tr!("Paused for you. The room plays on.").to_owned(),
        Some(status) => {
            let line = sit_out_text(cx, status, v.rejoin_due);
            if *status == SitOut::NoCopy {
                format!("{} {line}", no_copy_reason())
            } else {
                line
            }
        }
        None if v.catching_up => tr!("Catching up…").to_owned(),
        None if v.other_copy => tr!("Playing another copy of this song").to_owned(),
        None => return None,
    })
}

fn no_copy_reason() -> &'static str {
    tr!("Not available in your country, and no other copy found.")
}

fn sit_out_text(cx: &Cx<State>, status: &SitOut, due: Option<Instant>) -> String {
    match (status, due) {
        (SitOut::Looking, _) => {
            tr!("Not available in your country. Looking for another copy…").to_owned()
        }
        (SitOut::NoCopy, Some(due)) => {
            tr!("You'll rejoin at the next song, in {}.", countdown(cx, due))
        }
        (SitOut::NoCopy, None) => tr!("You'll rejoin at the next song.").to_owned(),
    }
}

fn sitting_out(s: &State) -> Option<&SitOut> {
    let v = s.rooms.view.as_deref()?;
    if s.page != Page::NowPlaying || s.hidden || v.phase != Phase::Open || v.host || !v.following {
        return None;
    }
    v.sitting_out.as_ref()
}

pub(crate) fn sit_out_line(s: &State, cx: &Cx<State>, t: &ui::Theme) -> Option<El> {
    let status = sitting_out(s)?;
    let line = sit_out_text(cx, status, s.rooms.view.as_deref()?.rejoin_due);
    let mut details = col().min_w(0.).grow(1.).gap(2.);
    let mut message = row().gap(4.).center_y().child(
        ui::line(&line, 12., 400., t.dim)
            .max_lines(0)
            .wrap_anywhere(),
    );
    let mark = match status {
        SitOut::Looking => {
            static SPINNER: rune::Icon = rune::Icon {
                name: "looking-for-copy",
                view: 24.,
                body: r#"<path fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" d="M12 4.5 A7.5 7.5 0 1 1 4.5 12"/>"#,
            };
            rune::icon(&SPINNER, 16.)
                .color(t.dim)
                .key("sit-out-looking")
                .looping(rune::LoopSpec::rotation(0.9).fps(30.))
        }
        SitOut::NoCopy => {
            static LOST: rune::Icon = rune::Icon {
                name: "room-unavailable",
                view: 24.,
                body: r#"<path fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" d="M4.5 9.5 A11 11 0 0 1 9 7 M12 6.6 A11 11 0 0 1 19.5 9.5 M7.3 12.6 A6.5 6.5 0 0 1 10.3 11.2 M14.2 11.5 A6.5 6.5 0 0 1 16.7 12.6 M12 17 V17.01 M4.5 4.5 L19.5 19.5"/>"#,
            };
            details = details
                .child(ui::line(tr!("Sitting this one out"), 12., 600., t.text).max_lines(0));
            let revision = s.rooms.revision;
            let why = tr!("Why?");
            let action = ui::hit(t, "sit-out-why", why)
                .child(ui::line(why, 12., 600., t.text))
                .on_press(move |s: &mut State| {
                    if revision == s.rooms.revision && sitting_out(s) == Some(&SitOut::NoCopy) {
                        s.notice(no_copy_reason());
                    }
                });
            message = message.child(action);
            rune::icon(&LOST, 16.).color(t.dim)
        }
    };
    Some(
        row()
            .key("sit-out-line")
            .w_full()
            .pt(12.)
            .gap(8.)
            .child(col().pt(1.).child(mark))
            .child(details.child(message)),
    )
}

// Schedule the next change of the displayed second only while the page is visible.
fn countdown(cx: &Cx<State>, due: Instant) -> String {
    let (label, wake) = time_left(due.saturating_duration_since(Instant::now()));
    if let Some(delay) = wake {
        cx.wake_at_wall_time(cx.wall_time() + delay);
    }
    label
}

fn time_left(left: Duration) -> (String, Option<Duration>) {
    let secs = left.as_secs() + u64::from(left.subsec_nanos() != 0);
    let delay = (secs > 0).then(|| left - Duration::from_secs(secs - 1));
    (format!("{}:{:02}", secs / 60, secs % 60), delay)
}

#[test]
fn countdown_wakes_at_the_next_visible_second_and_stops_at_zero() {
    for (ms, label, wake) in [
        (151_200, "2:32", Some(200)),
        (60_000, "1:00", Some(1_000)),
        (1, "0:01", Some(1)),
        (0, "0:00", None),
    ] {
        assert_eq!(
            time_left(Duration::from_millis(ms)),
            (label.to_owned(), wake.map(Duration::from_millis)),
        );
    }
}
