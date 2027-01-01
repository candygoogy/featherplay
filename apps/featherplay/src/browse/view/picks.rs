//! Cards or songs picked on the shelf, and what is done with all of them at once.
use std::collections::HashSet;
use std::sync::Arc;

use featherplay_controller::catalog::Source;
use featherplay_controller::playlist_tools::clicked;
use featherplay_core::model::{LikeStatus, Track};
use featherplay_core::trn;
use featherplay_ytm::HomeItem;
use rune::{El, Key, KeyEvent, LiveRegion, Mods, Tx, WakeKey, el, row};

use super::super::data::card_id;
use super::coming::Ink;
use super::library::{self, Measure};
use super::{Action, Page, Pick, State, removal};
use crate::carry::{self, Carry, Lifted};
use crate::menus::{self, Many};
use crate::ui::motion::speed;
use crate::ui::parts::list::tool;
use crate::ui::parts::{Can, Glyph, Say, button, say, slots};
use crate::ui::tokens::{Type, radius};

const OPENS: WakeKey = WakeKey::new(u64::from_be_bytes(*b"pickShut"));

/// A card's group, and its place among those shown of it.
pub(super) type At = (usize, usize);

#[derive(Default)]
pub(in crate::browse) struct Picks {
    ids: HashSet<String>,
    /// The card or the song where a range begins.
    from: Option<String>,
    ink: Ink,
    /// Until when the tools that come back under the pointer take no press.
    /// The second click of two would be on them.
    shut: Option<f64>,
    /// The list, its order and what All shows of a kind, when it was last
    /// looked at whether everything that is picked still stands there.
    seen: (u64, u64, usize),
    /// The field to find in stands in the place of the tools.
    pub(super) seeking: bool,
}

impl Picks {
    pub(super) fn any(&self) -> bool {
        !self.ids.is_empty()
    }

    #[cfg(all(test, feature = "probe"))]
    pub(super) fn count(&self) -> usize {
        self.ids.len()
    }

    /// Whether a card shows its mark, and whether that is on.
    pub(super) fn mark(&self, item: &HomeItem) -> Option<bool> {
        self.shown().then(|| self.ids.contains(card_id(item)))
    }

    pub(super) fn shown(&self) -> bool {
        self.any() || self.ink.value() > 0.
    }

    pub(super) fn shut(&self) -> bool {
        self.shut.is_some()
    }

    pub(super) fn ink(&self, el: El) -> El {
        if self.any() {
            self.ink.on(el)
        } else {
            self.ink.out(el)
        }
    }

    /// The focus has come from this card, where the next range begins.
    pub(super) fn focused(&mut self, last: Option<String>) {
        if !self.any() {
            self.from = last;
        }
    }
}

/// Walk the shown order without collecting the entire shelf for a single rating.
fn songs(s: &State) -> impl Iterator<Item = &Track> {
    (0..).map_while(|slot| s.browse_visible_song(slot))
}

/// What stands on the shelf in its order, by id.
fn ids(s: &State) -> Vec<String> {
    if s.browse.tab.songs() {
        return songs(s).map(|t| t.id.0.clone()).collect();
    }
    // One that is on its way out is not picked again.
    let cards = library::cards(s).into_iter().map(|(_, item)| card_id(item));
    let ids = cards.filter(|id| !removal::takes(s, id));
    ids.map(str::to_owned).collect()
}

fn say_count(s: &State, tx: &mut Tx) {
    let n = s.browse.shelf.picks.ids.len();
    let said = if n == 0 {
        s.tr("Nothing selected")
    } else {
        trn!("{n} selected" | "{n} selected" % n)
    };
    tx.announce(said, LiveRegion::Polite);
}

/// The same rule as in Up next and in a playlist: `range` is Shift, and
/// `toggle` is Ctrl or Space.
pub(super) fn choose(s: &mut State, id: &str, toggle: bool, range: bool, tx: &mut Tx) {
    let all = ids(s);
    let place = |id: &str| all.iter().position(|x| x == id);
    let Some(at) = place(id) else { return };
    let picks = &mut s.browse.shelf.picks;
    let before: Vec<_> = all.iter().map(|id| picks.ids.contains(id)).collect();
    let from = picks.from.as_deref().and_then(place);
    let (now, from) = clicked(&before, from, at, toggle, range);
    picks.from = from.map(|i| all[i].clone());
    let on = all.into_iter().zip(now).filter(|(_, on)| *on);
    picks.ids = on.map(|(id, _)| id).collect();
    say_count(s, tx);
}

/// A press on a card opens it, or picks it once others are picked.
pub(super) fn press(s: &mut State, id: &str, pick: Pick, tx: &mut Tx) {
    let Mods {
        shift, cmd, ctrl, ..
    } = tx.mods();
    if shift || cmd || ctrl {
        choose(s, id, cmd || ctrl, shift, tx);
    } else if s.browse.shelf.picks.any() {
        choose(s, id, true, false, tx);
    } else {
        pick.activate(s, Action::Play);
    }
}

/// A press on a song picks only that one, and the second of two plays it.
pub(crate) fn pick_song(s: &mut State, index: usize, tx: &mut Tx) {
    let Some(id) = s.browse_song(0, index).map(|t| t.id.0.clone()) else {
        return;
    };
    let mods = tx.mods();
    let toggle = mods.cmd || mods.ctrl;
    if toggle || mods.shift {
        choose(s, &id, toggle, mods.shift, tx);
    } else {
        let picks = &mut s.browse.shelf.picks;
        picks.from = Some(id.clone());
        picks.ids = HashSet::from([id]);
        say_count(s, tx);
    }
}

pub(crate) fn song_picked(s: &State, index: usize) -> bool {
    let song = s.browse_song(0, index);
    song.is_some_and(|t| s.browse.shelf.picks.ids.contains(&t.id.0))
}

/// Shift and an arrow pick from song to song, and Space only the one with the
/// focus.
pub(super) fn step_song(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let row = tx.focused().and_then(|key| key.strip_prefix(library::SONG));
    let Some(index) = row.and_then(|i| i.parse::<usize>().ok()) else {
        return false;
    };
    let by = match (&event.key, event.mods) {
        (Key::Text(text), mods) if text == " " && (mods.is_empty() || mods == Mods::SHIFT) => {
            // After a press with the mouse it still plays and pauses.
            let picks = tx.focus_visible() || s.browse.shelf.picks.any();
            if picks
                && !tx.key_repeat()
                && let Some(here) = s.browse_song(0, index).map(|t| t.id.0.clone())
            {
                let slot = format!("{}-0-{index}", s.browse.generation);
                crate::ui::parts::menu::focused(
                    tx,
                    &crate::scene::list(s),
                    Some(slot),
                    move |s, tx, _| {
                        choose(s, &here, true, mods.shift, tx);
                    },
                );
            }
            return picks;
        }
        (Key::Up, Mods::SHIFT) => -1,
        (Key::Down, Mods::SHIFT) => 1,
        _ => return false,
    };
    let order = &s.browse.order;
    let at = match &order.shown {
        Some(shown) => shown.iter().position(|&i| i == index),
        None => Some(index),
    };
    let Some(at) = at else { return false };
    if let Some(slot) = at.checked_add_signed(by)
        && let Some(next_index) = order.index(slot)
        && let Some(here) = s.browse_song(0, index)
        && let Some(next) = s.browse_song(0, next_index)
    {
        let (here, next) = (here.id.0.clone(), next.id.0.clone());
        s.browse.shelf.picks.focused(Some(here));
        choose(s, &next, false, true, tx);
        library::show_song(s, next_index, tx);
    }
    true
}

/// The tools go back to those of the page, and the focus from them to a card.
fn clear(s: &mut State, tx: &mut Tx) {
    let lost = tx.focused().is_some_and(|key| key.starts_with("picked-"));
    if lost && tx.focus_visible() && s.browse.tab.songs() {
        let picks = &s.browse.shelf.picks;
        let all = library::tracks(s);
        let last = all
            .iter()
            .find(|(_, t)| Some(&t.id.0) == picks.from.as_ref());
        let near = last.or_else(|| all.iter().find(|(_, t)| picks.ids.contains(&t.id.0)));
        if let Some(&(index, _)) = near {
            library::show_song(s, index, tx);
        }
    } else if lost && tx.focus_visible() {
        let near = library::here(s).or_else(|| {
            let picks = &s.browse.shelf.picks;
            let first = |(_, item): &(At, &HomeItem)| picks.ids.contains(card_id(item));
            library::cards(s).into_iter().find(first).map(|(at, _)| at)
        });
        if let Some(at) = near {
            library::show(s, at, tx);
        }
    }
    let picks = &mut s.browse.shelf.picks;
    picks.ids.clear();
    picks.seeking = false;
    if tx.press_clicks() > 0 {
        picks.shut = Some(tx.clock() + tx.double_click_interval());
    }
}

/// These go, and are not picked any more.
pub(super) fn release(s: &mut State, gone: &[String], tx: &mut Tx) {
    let picks = &mut s.browse.shelf.picks;
    if picks.ids.iter().any(|id| !gone.contains(id)) {
        picks.ids.retain(|id| !gone.contains(id));
    } else if picks.any() {
        clear(s, tx);
    }
}

/// Ctrl A picks what stands on the shelf, Escape lets go of it, and Delete takes
/// it out of the library, or else the card with the focus. In Up next that key is
/// for its songs, also where they cannot be taken out.
pub(crate) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.library() != Page::Library || !s.library_live() {
        return false;
    }
    if event.key == Key::Escape && event.mods.is_empty() {
        // A word that is being typed goes first.
        if s.browse.shelf.letters.forget() {
            return true;
        }
        if s.browse.shelf.picks.any() {
            clear(s, tx);
            say_count(s, tx);
            return true;
        }
        if library::leave_folder(s, tx) {
            return true;
        }
    }
    if crate::shell::primary(event) && event.is_command('a') {
        s.browse.shelf.picks.ids = ids(s).into_iter().collect();
        say_count(s, tx);
        return true;
    }
    let other = s.browse.order.open.is_some() || tx.focus_within("queue-panel");
    if event.key == Key::Delete && event.mods.is_empty() && !s.browse.tab.songs() && !other {
        let any = s.browse.shelf.picks.any();
        let focus = tx.focused().unwrap_or_default();
        let card = library::here(s).and_then(|(group, slot)| {
            let (_, item) = library::item_at(&s.browse, group, slot)?;
            (library::card_key(item) == focus).then(|| (format!("{group}-{focus}"), item.clone()))
        });
        if card.is_none() && !any {
            return false;
        }
        // A key that is held acts once.
        if tx.key_repeat() {
            return true;
        }
        if let Some((slot, item)) = card {
            crate::ui::parts::menu::focused(
                tx,
                &crate::scene::list(s),
                Some(slot),
                move |s, tx, _| {
                    let items = if any { picked(s) } else { vec![item] };
                    removal::remove(s, items, tx);
                },
            );
        } else {
            removal::remove(s, picked(s), tx);
        }
        return true;
    }
    false
}

/// The picked cards leave the library.
fn take_out(s: &mut State, tx: &mut Tx) {
    removal::remove(s, picked(s), tx);
}

/// The picked cards or songs in the order of the shelf.
fn picked(s: &State) -> Vec<HomeItem> {
    let picks = &s.browse.shelf.picks;
    if s.browse.tab.songs() {
        let on = songs(s).filter(|t| picks.ids.contains(&t.id.0));
        return on.cloned().map(HomeItem::Track).collect();
    }
    let all = library::cards(s).into_iter().map(|(_, item)| item);
    all.filter(|item| picks.ids.contains(card_id(item)))
        .cloned()
        .collect()
}

impl State {
    // Capture the selection when the menu opens, just as a drag does at lift.
    pub(crate) fn filing(&self, item: &HomeItem) -> Arc<[String]> {
        let b = &self.browse;
        if self.library() != Page::Library
            || !b.can_file(card_id(item))
            || !crate::folders::ready(self)
        {
            return Arc::default();
        }
        let picked = b.shelf.picks.ids.contains(card_id(item));
        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        let mut add = |it: &HomeItem| {
            if let Some(id) = crate::folders::eligible(it)
                && seen.insert(id.to_owned())
            {
                ids.push(id.to_owned());
            }
        };
        if picked {
            for (_, card) in library::cards(self) {
                if b.shelf.picks.ids.contains(card_id(card)) && !removal::takes(self, card_id(card))
                {
                    add(card);
                }
            }
        } else {
            add(item);
        }
        ids.into()
    }
}

impl super::super::Browse {
    pub(crate) fn picked_count(&self) -> usize {
        self.shelf.picks.ids.len()
    }

    pub(crate) fn filed(&mut self, ids: &[String]) {
        let picks = &mut self.shelf.picks;
        if picks.any() && !ids.is_empty() {
            let moved: HashSet<_> = ids.iter().map(String::as_str).collect();
            picks
                .ids
                .retain(|p| !moved.contains(featherplay_ytm::convert::bare_playlist_id(p)));
        }
    }
}

fn one(s: &State, id: &str) -> Option<HomeItem> {
    let mut all = library::cards(s).into_iter().map(|(_, item)| item);
    all.find(|item| card_id(item) == id && !removal::takes(s, id))
        .cloned()
}

fn source(s: &State) -> Option<Arc<Source>> {
    s.browse
        .source
        .clone()
        .filter(|src| s.transport.catalog.accepts_write(src))
}

fn act(s: &mut State, what: Many, tx: &mut Tx) {
    let (items, source) = (picked(s), source(s));
    clear(s, tx);
    if let Some(source) = source {
        menus::many(s, source, items, what);
    }
}

/// Whether the one song that is picked is liked, as far as is known.
fn liked(s: &State) -> bool {
    let picks = &s.browse.shelf.picks;
    let song = songs(s).find(|t| picks.ids.contains(&t.id.0));
    song.is_some_and(|t| menus::rating(s, t) == LikeStatus::Like)
}

/// The song stays picked, so the same button takes it back.
fn like(s: &mut State, on: bool) {
    if let (Some(source), Some(song)) = (source(s), carry::songs(&picked(s)).first()) {
        crate::album_actions::rate_song(s, source, song, on);
    }
}

/// A button of the tools. A click acts on what was picked as it went down, or
/// on nothing.
fn acts(button: El, id: &'static str, act: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let what = |s: &State| Some(Carry::new(picked(s), s.source(), Lifted::Shelf));
    carry::pressed(button, id, what, |_, _, _| ()).on_press(move |s: &mut State, tx: &mut Tx| {
        if what(s).is_some_and(|now| carry::meant(s, id, &now, tx)) {
            act(s, tx);
        }
    })
}

/// The songs of one card, or of all that are picked, to the end of Up next.
pub(super) fn enqueue(s: &mut State, id: &str, tx: &mut Tx) {
    if s.browse.shelf.picks.any() {
        act(s, Many::Enqueue, tx);
    } else if let (Some(item), Some(source)) = (one(s, id), source(s)) {
        menus::many(s, source, vec![item], Many::Enqueue);
    }
}

/// A button's word with what stands beside it.
fn worded(name: &str) -> f32 {
    slots::wide(name, Type::Button.style(), 14.) + 18. + 8.
}

/// How many of the buttons have room for their words: all of them, only the
/// first, or none.
fn words(room: f32, names: &[String]) -> usize {
    let wide = |words: usize| {
        let words = names.iter().take(words).map(|name| worded(name));
        let glyphs = names.len() - words.len();
        let gaps = 8. * names.len().saturating_sub(1) as f32;
        words.sum::<f32>() + 36. * glyphs as f32 + gaps
    };
    let mut fits = [names.len(), 1].into_iter();
    fits.find(|&n| wide(n) <= room).unwrap_or(0)
}

/// What a button of the tools does.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Songs(Many),
    Like(bool),
    Remove,
}

/// Whether something is picked that can be taken out of the library.
fn goes(s: &State) -> bool {
    let b = &s.browse;
    let cards = b.content.groups.iter().filter_map(|g| match &g.rows {
        super::super::data::Rows::Cards(items) => Some(items),
        _ => None,
    });
    let on = |item: &HomeItem| b.shelf.picks.ids.contains(card_id(item));
    s.signed_in && cards.flatten().any(|x| on(x) && removal::removable(s, x))
}

/// What can be done with the picked cards, in the place of the tools.
pub(super) fn tools(s: &State, m: &Measure) -> El {
    let look = &s.look;
    let picks = &s.browse.shelf.picks;
    let n = picks.ids.len();
    let clear_name = s.tr("Clear selection");
    let count = trn!("{n} selected" | "{n} selected" % n);
    let say_clear = Say::new("picked-clear", &clear_name).hint("Esc");
    let close = tool(look, say_clear, Glyph::Close, None, false);
    let left = row()
        .ml(-10.)
        .gap(6.)
        .center_y()
        .child(acts(close, "picked-clear", clear))
        .child(crate::ui::figures::label(&count, Type::RowTitle, look.ink));
    let mut tools = Vec::new();
    if !s.following() {
        tools.extend([
            ("picked-play", "Play", Glyph::Play, Does::Songs(Many::Play)),
            (
                "picked-next",
                "Play next",
                Glyph::PlayNext,
                Does::Songs(Many::Next),
            ),
            (
                "picked-queue",
                "Add to queue",
                Glyph::Queue,
                Does::Songs(Many::Enqueue),
            ),
        ]);
    }
    if s.signed_in {
        let add = Does::Songs(Many::Add);
        tools.push(("picked-add", "Add to playlist", Glyph::Plus, add));
    }
    // A song, as a drag onto Liked songs does it, and back.
    let songs = n == 1 && s.signed_in && s.browse.tab.songs();
    let on = songs && liked(s);
    if songs {
        let (name, glyph) = if on {
            ("Remove likes", Glyph::Liked)
        } else {
            ("Like", Glyph::Heart)
        };
        tools.push(("picked-like", name, glyph, Does::Like(!on)));
    }
    if goes(s) {
        tools.push(("picked-remove", "Remove", Glyph::Bin, Does::Remove));
    }
    let wait = removal::busy(s);
    let names: Vec<_> = tools.iter().map(|tool| s.tr(tool.1)).collect();
    let taken = 32. + crate::ui::figures::wide(&count, Type::RowTitle) + 16.;
    let words = words(m.grid - taken, &names);
    let mut right = row().gap(8.).center_y();
    for (i, (&(key, _, glyph, what), name)) in tools.iter().zip(&names).enumerate() {
        let can = match (what, &wait) {
            (Does::Like(_), _) if s.menus.rating_album.is_some() => Can::Busy,
            (Does::Remove, Some(why)) => Can::No(why),
            _ => Can::Yes,
        };
        let hint = if what == Does::Remove { "Del" } else { "" };
        let say = Say::new(key, name).hint(hint).can(can);
        let button = if i < words {
            button::pill(look, say, what == Does::Songs(Many::Play), Some(glyph))
        } else {
            tool(look, say, glyph, None, false)
        };
        right = right.child(match what {
            Does::Songs(what) => acts(button, key, move |s, tx| act(s, what, tx)),
            // One that has become the other under a press is not that.
            Does::Like(on) => acts(button, if on { "like" } else { "unlike" }, move |s, _| {
                like(s, on);
            }),
            Does::Remove => acts(button, key, take_out),
        });
    }
    let bar = row()
        .key("library-picked")
        .w_full()
        .center_y()
        .role("toolbar")
        .label(s.tr("Selected"))
        .child(left)
        .child(el().grow(1.))
        .child(right);
    picks.ink(bar)
}

/// What a drag of this card takes along: all that are picked, if it is one.
pub(super) fn carry(s: &State, id: &str) -> Option<Carry> {
    let items = if s.browse.shelf.picks.ids.contains(id) {
        picked(s)
    } else {
        vec![one(s, id)?]
    };
    Some(Carry::new(items, source(s)?, Lifted::Shelf))
}

/// The same for a song.
pub(crate) fn carry_song(s: &State, index: usize) -> Option<Carry> {
    let items = if song_picked(s, index) {
        picked(s)
    } else {
        vec![HomeItem::Track(s.browse_song(0, index)?.clone())]
    };
    Some(Carry::new(items, source(s)?, Lifted::Elsewhere))
}

/// What follows the pointer: the first cover, and what is carried.
pub(crate) fn carried(s: &State, carry: &Carry) -> El {
    let look = &s.look;
    let Some(first) = carry.items.first() else {
        return el();
    };
    let n = carry.items.len();
    let name = if n == 1 {
        featherplay_core::text::plain(super::data::card_name(first)).into_owned()
    } else {
        trn!("{n} selected" | "{n} selected" % n)
    };
    let frame = library::frame(first);
    let word = say(&name, Type::RowTitle, look.ink).shrink();
    // Solid: it moves with the pointer, and never stands still over the page.
    look.carried(row(), look.float)
        .h(56.)
        .max_w(260.)
        .pl(8.)
        .pr(16.)
        .gap(12.)
        .center_y()
        .radius(radius::ROW)
        .child(library::art(s, first, 40., frame))
        .child(word)
}

/// What the shelf no longer shows cannot stay picked.
fn hidden(s: &mut State, tx: &mut Tx) -> bool {
    if !s.browse.shelf.picks.any() {
        return false;
    }
    let b = &s.browse;
    let part = if b.content.all {
        Measure::of(s).part()
    } else {
        0
    };
    let seen = (b.generation, b.order.revision, part);
    if std::mem::replace(&mut s.browse.shelf.picks.seen, seen) == seen {
        return false;
    }
    let here: HashSet<_> = ids(s).into_iter().collect();
    let picks = &mut s.browse.shelf.picks;
    let n = picks.ids.len();
    picks.ids.retain(|id| here.contains(id));
    let fewer = n != picks.ids.len();
    if fewer {
        say_count(s, tx);
    }
    fewer
}

pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let still = s.hidden || s.library() != Page::Library;
    let reduced = s.wheel.reduced.get();
    if s.browse.shelf.glide.step((&*tx).into(), still, reduced).0 {
        tx.wake_after(std::time::Duration::ZERO);
    }
    let mut dirty = hidden(s, tx);
    let picks = &mut s.browse.shelf.picks;
    if let Some(until) = picks.shut {
        if tx.clock() >= until {
            picks.shut = None;
            dirty = true;
        } else {
            tx.wake_at_key(OPENS, until);
        }
    }
    let (on, was) = (picks.any(), picks.shown());
    if on == (picks.ink.value() == 1.) && !picks.ink.moving() {
        return dirty;
    }
    if still {
        picks.ink.jump(on);
    } else {
        let omega = if on { speed::MARK } else { speed::TOUCH };
        if picks.ink.go(on, omega, (&*tx).into()) {
            tx.wake_after(std::time::Duration::ZERO);
        }
    }
    // The marks are there until they can no longer be seen.
    dirty || was != picks.shown()
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use crate::browse::tests::{opened, type_key, wait_for};
    use featherplay_controller::controller::Action as PlayerAction;
    use rune::{Runtime, tooling::HeadlessScopeGuard};

    fn names(cards: Vec<(At, &HomeItem)>) -> Vec<String> {
        cards.iter().map(|(_, x)| card_id(x).to_owned()).collect()
    }

    #[test]
    fn a_library_song_behind_the_bar_takes_no_space() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = opened("songs");
        rt.update(|s, _| crate::browse::tests::long_songs(s));
        rt.frame(0.);
        let list = crate::scene::list(&rt.state);
        let name = "browse-row-0-20";
        let slot = format!("{}-0-20", rt.state.browse.generation);
        let bar = crate::browse::tests::behind_bar(&mut rt, &list, name, &slot);
        type_key(&mut rt, Key::Text(" ".into()), Mods::NONE);
        assert!(!rt.state.browse.shelf.picks.any());
        let [_, y, _, h] = rt.presented(name).unwrap().0;
        assert!(y + h <= bar);
        type_key(&mut rt, Key::Text(" ".into()), Mods::NONE);
        assert!(rt.state.browse.shelf.picks.any());
    }

    #[test]
    fn a_library_card_behind_the_bar_takes_no_command() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("library", true).unwrap();
        crate::browse::tests::open_albums(&mut s, 100);
        let mut rt = crate::browse::tests::still(s, (1100., 760.));
        let list = crate::scene::list(&rt.state);
        let ((group, _), item) = library::cards(&rt.state)[30];
        let name = library::card_key(item);
        let slot = format!("{group}-{name}");
        for key in [Key::Delete, Key::Text(" ".into()), Key::ContextMenu] {
            let bar = crate::browse::tests::behind_bar(&mut rt, &list, &name, &slot);
            type_key(&mut rt, key, Mods::NONE);
            assert!(!rt.state.browse.shelf.picks.any());
            assert!(rt.state.browse.removal.is_none());
            assert!(!crate::menus::visible(&rt.state));
            let [_, y, _, h] = rt.presented(&name).unwrap().0;
            assert!(y + h <= bar);
        }
        type_key(&mut rt, Key::Text(" ".into()), Mods::NONE);
        assert!(rt.state.browse.shelf.picks.any());
    }

    #[test]
    fn a_range_grows_and_shrinks_and_ends_with_what_is_done() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = opened("albums");
        let all = names(library::cards(&rt.state));
        assert!(all.len() > 3, "{all:?}");
        let press = |rt: &mut Runtime<State>, key: Key, mods: Mods| {
            type_key(rt, key, mods);
            names(picked(&rt.state).iter().map(|x| ((0, 0), x)).collect())
        };
        rt.update(|_, tx| tx.focus(format!("card-{}", all[0]), true));
        rt.frame(0.1);
        for (key, to) in [
            (Key::Right, 2),
            (Key::Right, 3),
            (Key::Right, 4),
            (Key::Left, 3),
        ] {
            assert_eq!(press(&mut rt, key, Mods::SHIFT), all[..to]);
        }
        let space = press(&mut rt, Key::Text(" ".into()), Mods::default());
        assert_eq!(space, all[..2], "Space lets go of the card it is on");

        // Nothing is gone through again while the list stays as it is.
        let walks = library::WALKS.get();
        for _ in 0..10 {
            rt.frame(1. / 60.);
        }
        assert_eq!(library::WALKS.get(), walks);

        // Find from the selection bar. Hidden cards are no longer picked.
        let focus = |rt: &Runtime<State>| {
            let mut all = rt.elements().into_iter();
            all.find(|e| e.focused).and_then(|e| e.key)
        };
        press(&mut rt, Key::Up, Mods::default());
        assert_eq!(focus(&rt).as_deref(), Some("picked-clear"));
        press(&mut rt, Key::Command('f'), crate::probe::PRIMARY);
        assert_eq!(focus(&rt).as_deref(), Some("browse-find"));
        assert_eq!(
            names(picked(&rt.state).iter().map(|x| ((0, 0), x)).collect()),
            all[..2]
        );
        let name = |s: &State, i: usize| {
            super::super::super::data::card_name(library::cards(s)[i].1).to_owned()
        };
        let second = name(&rt.state, 1);
        rt.update(|s, _| {
            s.browse.order.find = rune::TextEdit::new(second);
            s.browse.reorder();
        });
        rt.frame(0.1);
        rt.update(super::super::clear_filter);
        rt.frame(0.1);
        assert_eq!(
            names(picked(&rt.state).iter().map(|x| ((0, 0), x)).collect()),
            all[1..2]
        );

        // The second click of two on the last tool does not reach those of the
        // page that come back under it.
        let sent = std::cell::RefCell::new(rt.state.transport.capture_actions());
        let (x, y) = rt.find("picked-queue").unwrap();
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1. / 60.);
        }
        assert!(!rt.state.browse.shelf.picks.any());
        assert!(rt.find("browse-sort").is_some() && rt.state.browse.order.open.is_none());
        assert!(!crate::playlists::dialog_open(&rt.state));
        let queued = |_: &Runtime<State>| sent.borrow_mut().try_recv().is_ok();
        wait_for(&mut rt, "the songs", queued);
        rt.frame(0.1);
        assert!(!queued(&rt), "queued twice");
    }

    /// Every picked card goes along, and what is let go beside the pins is not
    /// pinned.
    #[test]
    fn cards_let_go_over_the_pins_are_pinned() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = opened("albums");
        rt.update(|s, _| crate::home::show_everything(s, false));
        rt.frame(0.25);
        let all = names(library::cards(&rt.state));
        let [x, y, _, h] = rt.presented("sidebar-list-name").unwrap().0;
        for (to, pinned) in [((640., 700.), false), ((x + 80., y + h + 40.), true)] {
            rt.update(|s, tx| {
                s.browse.shelf.picks.ids.clear();
                choose(s, &all[0], true, false, tx);
                choose(s, &all[1], true, false, tx);
            });
            rt.frame(0.1);
            let (x, y) = rt.find(&format!("card-{}", all[1])).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_move(x + 12., y);
            rt.pointer_move(to.0, to.1);
            rt.frame(1. / 60.);
            rt.pointer_up(to.0, to.1);
            rt.frame(0.1);
            let cards = library::cards(&rt.state).into_iter();
            let pins = cards.filter(|(_, x)| crate::home::card_pinned(&rt.state, x) == Some(true));
            let want = if pinned { &all[..2] } else { &all[..0] };
            assert_eq!(names(pins.collect()), want, "let go at {to:?}");
        }

        // Only the pins take one: no playlist, no button, and no list of another
        // kind. What left on the way is no pin either.
        let middle = |rt: &Runtime<State>, key: &str| {
            let [x, y, w, h] = rt.presented(key).unwrap().0;
            (x + w * 0.5, y + h * 0.5)
        };
        // Drop on the playlist last. Adding songs reloads the library and can
        // bring back the card we remove during the drag over the pins.
        let pins = crate::home::sidebar_key(&rt.state, 3, 0);
        let playlist = crate::home::sidebar_key(&rt.state, 0, 0);
        for (target, id) in [
            (pins.as_str(), &all[3]),
            ("sidebar-create", &all[2]),
            (playlist.as_str(), &all[2]),
        ] {
            let lost = target == pins;
            rt.update(move |s, _| crate::home::show_everything(s, !lost));
            rt.frame(0.25);
            let to = middle(&rt, target);
            let (x, y) = rt.find(&format!("card-{id}")).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_move(x + 12., y);
            rt.pointer_move(to.0, to.1);
            rt.frame(1. / 60.);
            let item = one(&rt.state, id).unwrap();
            if lost {
                assert!(rt.find("pin-line").is_some());
                rt.update(|s, _| s.browse.drop_card(id));
                rt.frame(1. / 60.);
                assert!(!rt.state.browse.cards_here().contains(id.as_str()));
            }
            rt.pointer_up(to.0, to.1);
            rt.frame(0.1);
            assert_eq!(
                crate::home::card_pinned(&rt.state, &item),
                Some(false),
                "dropped on {target}, gone: {lost}"
            );
            if target == "sidebar-create" {
                let open = |rt: &Runtime<State>| rt.find("playlist-submit").is_some();
                wait_for(&mut rt, "a new playlist", open);
                rt.update(|s, _| _ = menus::close(s));
                rt.frame(0.1);
            }
        }
    }

    #[test]
    fn songs_are_picked_like_the_rows_of_a_playlist() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = opened("songs");
        let all = ids(&rt.state);
        assert_eq!(all.len(), 4);
        let on = |rt: &Runtime<State>| {
            let songs = picked(&rt.state).into_iter();
            songs.map(|x| card_id(&x).to_owned()).collect::<Vec<_>>()
        };
        let key = type_key;
        // One press picks that one alone. That song may be read ahead, but it
        // does not play.
        let mut sent = rt.state.transport.capture_actions();
        for i in [0, 1] {
            let [x, y, _, h] = rt.presented(&format!("browse-row-0-{i}")).unwrap().0;
            rt.pointer_down(x + 130., y + h * 0.5);
            rt.pointer_up(x + 130., y + h * 0.5);
            rt.frame(1.);
            assert_eq!(on(&rt), all[i..=i]);
        }
        let sent = std::iter::from_fn(|| sent.try_recv().ok());
        let more = sent.into_iter().find(|a| {
            use PlayerAction::{Prefetch, Prepare, WakeOutput};
            !matches!(a, Prepare(_) | Prefetch { .. } | WakeOutput)
        });
        assert!(more.is_none(), "a press did more than pick: {more:?}");
        rt.state.transport.restore_actions();
        assert!(rt.find("picked-queue").is_some());
        assert!(rt.find("picked-remove").is_none());

        rt.update(|_, tx| tx.focus("browse-row-0-1", true));
        rt.frame(0.1);
        key(&mut rt, Key::Down, Mods::SHIFT);
        key(&mut rt, Key::Down, Mods::SHIFT);
        assert_eq!(on(&rt), all[1..4]);
        key(&mut rt, Key::Text(" ".into()), Mods::default());
        assert_eq!(on(&rt), all[1..3]);
        // All of them go along with one.
        let index = rt.state.browse.order.index(1).unwrap();
        assert_eq!(
            carry_song(&rt.state, index).unwrap().items,
            picked(&rt.state)
        );

        key(&mut rt, Key::Escape, Mods::default());
        assert!(on(&rt).is_empty());
        key(&mut rt, Key::Command('a'), crate::probe::PRIMARY);
        assert_eq!(on(&rt), all);
        rt.update(|_, tx| tx.focus("picked-clear", true));
        rt.frame(0.1);
        key(&mut rt, Key::Enter, Mods::default());
        rt.frame(0.1);
        let focus = rt.elements().into_iter().find(|e| e.focused);
        let focus = focus.and_then(|e| e.key).unwrap_or_default();
        assert!(
            focus.starts_with(library::SONG),
            "the focus went to {focus:?}"
        );
    }

    /// Keys act on the card that has the focus, also when the list was read
    /// again and it stands elsewhere.
    #[test]
    fn keys_stay_with_their_card() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = opened("albums");
        let all = names(library::cards(&rt.state));
        assert!(all.len() > 4, "{all:?}");
        let press = |rt: &mut Runtime<State>, key: Key, mods: Mods| {
            // A third of a second with the one that the key takes.
            type_key(rt, key, mods);
            (0..14).for_each(|_| _ = rt.frame(1. / 60.));
        };
        let focus = |rt: &Runtime<State>| {
            let mut all = rt.elements().into_iter();
            all.find(|e| e.focused).and_then(|e| e.key)
        };
        let card = |i: usize| Some(format!("card-{}", all[i]));
        rt.update(|_, tx| tx.focus(card(2).unwrap(), true));
        rt.frame(0.1);
        rt.update(|s, _| s.browse.drop_card(&all[0]));
        rt.frame(0.1);
        press(&mut rt, Key::Right, Mods::SHIFT);
        let on = |s: &State| names(picked(s).iter().map(|x| ((0, 0), x)).collect());
        assert_eq!(on(&rt.state), all[2..4]);
        press(&mut rt, Key::Escape, Mods::default());
        assert_eq!((on(&rt.state).len(), focus(&rt)), (0, card(3)));

        // Letting go of a word is not leaving the page, and Backspace takes
        // nothing off the shelf.
        for key in [
            Key::Text("/".into()),
            Key::Text("x".into()),
            Key::Escape,
            Key::Backspace,
        ] {
            press(&mut rt, key, Mods::default());
        }
        assert_eq!(rt.state.page, Page::Library);
        assert_eq!(names(library::cards(&rt.state)), all[1..]);
    }
}
