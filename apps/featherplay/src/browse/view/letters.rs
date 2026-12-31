//! Ways through a long shelf: typing the start of a name, and a rail beside
//! the grid that says where it is while it is dragged.
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use featherplay_core::text::folded;
use featherplay_ytm::HomeItem;
use rune::{El, Key, KeyEvent, Live, LiveRegion, Phase, Tx, WakeKey, el, row};

use super::super::data::{card_id, card_name, credits};
use super::library::{self, Measure, TOOLS};
use super::{Page, PlaylistSort, State, picks};
use crate::ui::motion::{Swell, speed};
use crate::ui::parts::say;
use crate::ui::tokens::Type;

/// Letters that come sooner after one another are one word.
const PAUSE: f64 = 1.1;
const CHIP: f32 = 44.;
/// The rail goes this long after the page stopped.
const LINGER: f64 = 0.9;
/// A rail that nobody sees waits this long for a view that something else asks for.
const LATE: f64 = 0.3;
const RAIL: f32 = 18.;
const LEAST: f32 = 36.;
const WAKE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"letters "));

#[derive(Default)]
pub(in crate::browse) struct Letters {
    /// What has been typed, also while that is nothing yet after a slash.
    word: Option<String>,
    miss: bool,
    /// When it is forgotten. An idle window's clock stands still, so the first
    /// poll after a key sets this.
    until: Option<f64>,
    rail: Rail,
}

struct Rail {
    /// The end of the scroll and the height of its window.
    size: Rc<Cell<[f32; 2]>>,
    /// The same when the rail was last built.
    built: Cell<[f32; 2]>,
    /// When it has waited long enough for that.
    late: Option<f64>,
    /// The thumb's place, as a share of its way.
    at: Rc<Cell<f32>>,
    offset: Live<[f32; 2]>,
    way: Rc<Cell<f32>>,
    scrolled: Rc<Cell<bool>>,
    over: bool,
    /// Where the thumb was taken hold of, and what the page shows there.
    held: Option<f32>,
    says: String,
    until: f64,
    swell: Swell,
    ink: Live<f32>,
}

impl Letters {
    /// Says whether there was a word to let go of.
    pub(super) fn forget(&mut self) -> bool {
        (self.until, self.miss) = (None, false);
        self.word.take().is_some()
    }
}

impl Default for Rail {
    fn default() -> Self {
        Self {
            size: Rc::default(),
            built: Cell::default(),
            late: None,
            at: Rc::default(),
            offset: Live::new([0.; 2]),
            way: Rc::default(),
            scrolled: Rc::default(),
            over: false,
            held: None,
            says: String::new(),
            until: 0.,
            swell: Swell::default(),
            ink: Live::new(0.),
        }
    }
}

fn without_article(name: &str) -> &str {
    name.strip_prefix("the ").unwrap_or(name)
}

/// The next card, from this one on, that answers the word: its name starts
/// with it, then who it is by, then a later word of the name.
fn find(cards: &[(picks::At, &HomeItem)], word: &str, from: usize) -> Option<usize> {
    let word: String = folded(word).collect();
    let around = |hit: &dyn Fn(&HomeItem) -> bool| {
        (0..cards.len())
            .map(|i| (from + i) % cards.len())
            .find(|&i| hit(cards[i].1))
    };
    let full = |item: &HomeItem| folded(card_name(item)).collect::<String>();
    around(&|item| {
        let name = full(item);
        name.starts_with(&word) || without_article(&name).starts_with(&word)
    })
    .or_else(|| {
        around(&|item| {
            folded(&credits(item).0)
                .collect::<String>()
                .starts_with(&word)
        })
    })
    .or_else(|| {
        let start = format!(" {word}");
        around(&|item| full(item).contains(&start))
    })
}

/// Keys on a card. A alone adds it to Up next, unless a word is being typed.
/// Space picks it when the ring is on it. After a press with the mouse it
/// still plays and pauses.
pub(super) fn key(s: &mut State, group: usize, id: &str, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == Key::Backspace && event.mods.is_empty() {
        let letters = &mut s.browse.shelf.letters;
        let Some(word) = &mut letters.word else {
            return false;
        };
        word.pop();
        if word.is_empty() {
            return letters.forget();
        }
        jump(s, id, false, tx);
        return true;
    }
    let Key::Text(text) = &event.key else {
        return false;
    };
    if event.mods.cmd || event.mods.alt || event.mods.ctrl || event.mods.logo {
        return false;
    }
    let typing = s.browse.shelf.letters.word.is_some();
    let space = text == " ";
    if !typing && (space || text.eq_ignore_ascii_case("a")) {
        if space && !tx.focus_visible() && !s.browse.shelf.picks.any() {
            return false;
        }
        if !tx.key_repeat() {
            let id = id.to_owned();
            let slot = format!("{group}-card-{id}");
            let shift = event.mods.shift;
            crate::ui::parts::menu::focused(
                tx,
                &crate::scene::list(s),
                Some(slot),
                move |s, tx, _| {
                    if space {
                        picks::choose(s, &id, true, shift, tx);
                    } else {
                        picks::enqueue(s, &id, tx);
                    }
                },
            );
        }
        return true;
    }
    if text.chars().any(char::is_control) {
        return false;
    }
    let letters = &mut s.browse.shelf.letters;
    if !typing && text == "/" {
        letters.word = Some(String::new());
        return true;
    }
    let word = letters.word.get_or_insert_default();
    let first = word.is_empty();
    word.push_str(text);
    jump(s, id, first, tx);
    true
}

fn jump(s: &mut State, id: &str, first: bool, tx: &mut Tx) {
    s.browse.shelf.letters.until = None;
    let Some(word) = s.browse.shelf.letters.word.as_ref() else {
        return;
    };
    let cards = library::cards(s);
    let here = cards
        .iter()
        .position(|(_, x)| card_id(x) == id)
        .unwrap_or(0);
    // Another letter may still be this card. The first one goes on.
    let from = here + usize::from(first);
    let hit = find(&cards, word, from);
    if let Some(i) = hit {
        library::show(s, cards[i].0, tx);
        tx.announce(card_name(cards[i].1).to_owned(), LiveRegion::Polite);
    }
    s.browse.shelf.letters.miss = hit.is_none();
}

/// The word that is being typed, over the foot of the grid.
pub(super) fn word(s: &State, m: &Measure) -> Option<El> {
    let look = &s.look;
    let letters = &s.browse.shelf.letters;
    let word = letters.word.as_ref().filter(|w| !w.is_empty())?;
    let y = m.tall - crate::chrome::HEIGHT - m.class.foot() - CHIP - 16.;
    let chip = row()
        .max_w(m.grid)
        .h(CHIP)
        .px(20.)
        .center()
        .radius(14.)
        .fill(look.solid)
        .opacity(if letters.miss { 0.55 } else { 1. })
        .child(say(word, Type::Section, look.on_solid));
    Some(
        row()
            .key("library-typed")
            .absolute(0., y)
            .w(m.grid)
            .justify_center()
            .inert()
            .a11y_hidden()
            .child(chip),
    )
}

/// Lets the page say how far it is scrolled.
pub(super) fn follow(s: &State, page: El) -> El {
    let rail = &s.browse.shelf.letters.rail;
    let (size, at, way) = (rail.size.clone(), rail.at.clone(), rail.way.clone());
    let (scrolled, offset) = (rail.scrolled.clone(), rail.offset.clone());
    page.chain_scroll_offset(move |pos| {
        size.set([pos.max[1], pos.viewport[1]]);
        let now = if pos.max[1] > 0. {
            (pos.offset[1] / pos.max[1]).clamp(0., 1.)
        } else {
            0.
        };
        if at.replace(now) != now {
            scrolled.set(true);
        }
        offset.set([0., way.get() * now]);
    })
}

/// The height of the rail, and that of its thumb.
fn sizes(s: &State, m: &Measure) -> Option<(f32, f32)> {
    let [max, view] = s.browse.shelf.letters.rail.size.get();
    if max <= view || view <= 0. {
        return None;
    }
    let tall = m.tall - crate::chrome::HEIGHT - m.class.foot() - 60. - 16.;
    let thumb = (tall * view / (max + view)).max(LEAST).round();
    (tall > 2. * thumb).then_some((tall, thumb))
}

pub(super) fn rail(s: &State, m: &Measure) -> Option<El> {
    let look = &s.look;
    let rail = &s.browse.shelf.letters.rail;
    rail.built.set(rail.size.get());
    let (tall, thumb) = sizes(s, m)?;
    rail.way.set(tall - thumb);
    rail.offset.set([0., (tall - thumb) * rail.at.get()]);
    let ink = if rail.held.is_some() || rail.over {
        look.ink3
    } else {
        look.tone_hover
    };
    let bar = el()
        .absolute(7., 0.)
        .size(5., thumb)
        .radius(2.5)
        .fill(ink)
        .live_offset(&rail.offset);
    let says = Some(&rail.says)
        .filter(|says| rail.held.is_some() && !says.is_empty())
        .map(|says| {
            let says = row()
                .key("library-place")
                .min_w(44.)
                .h(40.)
                .px(12.)
                .center()
                .radius(12.)
                .fill(look.solid)
                .child(say(says, Type::Section, look.on_solid));
            row()
                .absolute(-108., 0.)
                .w(100.)
                .justify_end()
                .live_offset(&rail.offset)
                .child(says)
        });
    let list = crate::scene::list(s);
    let base = el()
        .key("library-rail")
        .absolute(m.grid + 6., 60.)
        .size(RAIL, tall)
        .hit()
        .a11y_hidden()
        .live_opacity(&rail.ink)
        .child(bar)
        .children(says)
        .on_hover_change(|s: &mut State, on, _| s.browse.shelf.letters.rail.over = on)
        .on_drag(move |s: &mut State, drag, tx| {
            let rail = &mut s.browse.shelf.letters.rail;
            if drag.phase == Phase::Up {
                rail.held = None;
                return;
            }
            let way = tall - thumb;
            let top = way * rail.at.get();
            let grip = *rail.held.get_or_insert_with(|| {
                let on = (top..=top + thumb).contains(&drag.y);
                if on { drag.y - top } else { thumb * 0.5 }
            });
            let share = ((drag.y - grip) / way).clamp(0., 1.);
            let y = share * rail.size.get()[0];
            tx.scroll_to_instant(list.clone(), 0., y);
            let says = place(s, y);
            let rail = &mut s.browse.shelf.letters.rail;
            if rail.says == says && drag.phase != Phase::Down {
                tx.live_only();
            }
            rail.says = says;
        });
    Some(crate::wheel::over(base, crate::scene::list(s)))
}

/// What the middle of the page is about, by the order it is in.
fn place(s: &State, top: f32) -> String {
    if s.browse.content.all || s.browse.tab.songs() {
        return String::new();
    }
    let m = Measure::of(s);
    let b = &s.browse;
    let len = b.order.shown.as_ref().map_or_else(
        || b.content.groups.first().map_or(0, |g| g.rows.len()),
        Vec::len,
    );
    let len = len + library::prefix(b, 0);
    let into = (top + m.tall * 0.4 - m.body()).max(0.);
    let nth = ((into / m.down) as usize * m.cols).min(len.saturating_sub(1));
    if nth < library::prefix(b, 0) {
        return (nth + 1).to_string();
    }
    let Some((_, item)) = library::item_at(b, 0, nth) else {
        return String::new();
    };
    let first = |name: &str| match without_article(&folded(name).collect::<String>())
        .chars()
        .next()
    {
        Some(c) if c.is_alphabetic() => c.to_uppercase().collect(),
        _ => "#".to_owned(),
    };
    let (by, year) = credits(item);
    match s.browse.order.sort {
        PlaylistSort::Custom => (nth + 1).to_string(),
        PlaylistSort::DateAdded if year > 0 => year.to_string(),
        PlaylistSort::DateAdded => String::new(),
        PlaylistSort::Artist if !by.is_empty() => first(&by),
        _ => first(card_name(item)),
    }
}

/// The word is forgotten and the rail goes, each in its time.
pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let away = s.hidden || s.library() != Page::Library;
    let now = tx.clock();
    let letters = &mut s.browse.shelf.letters;
    let mut dirty = false;
    let mut next = f64::INFINITY;
    if letters.word.is_some() {
        let until = *letters.until.get_or_insert(now + PAUSE);
        if now >= until || away {
            letters.word = None;
            letters.until = None;
            dirty = true;
        } else {
            next = until;
        }
    }
    let rail = &mut letters.rail;
    if rail.scrolled.take() {
        rail.until = now + LINGER;
    }
    let on = !away && (rail.over || rail.held.is_some() || now < rail.until);
    let omega = if on { speed::MARK } else { speed::TOUCH };
    rail.swell.step(on, omega, (&*tx).into(), !away);
    rail.ink.set(rail.swell.value());
    if rail.swell.moving() {
        tx.wake_after(Duration::ZERO);
    } else if on && now < rail.until {
        next = next.min(rail.until);
    }
    // The rail is as long as the page asks, which it does once it is laid out.
    // While the page comes in it can't be seen, and needs no view of its own.
    let stale = !away && rail.built.get() != rail.size.get();
    let unseen = !on && !rail.swell.moving();
    let late = rail.late.unwrap_or(now + LATE);
    if stale && unseen && now < late {
        rail.late = Some(late);
        next = next.min(late);
    } else {
        rail.late = None;
        dirty |= stale;
    }
    if next.is_finite() {
        tx.wake_at_key(WAKE, next);
    }
    dirty
}

/// How far down the page a card may begin and still be read.
pub(super) fn window(s: &State, m: &Measure) -> (f32, f32) {
    let typing = s.browse.shelf.letters.word.is_some();
    let foot = m.class.foot() + if typing { CHIP } else { 0. };
    (TOOLS + 16., m.tall - crate::chrome::HEIGHT - foot - 24.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "probe")]
    #[test]
    fn the_rail_reads_only_the_card_at_its_position() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let rt = crate::browse::tests::opened("albums");
        let walks = library::WALKS.get();
        for top in [0., 200., 400., 600.] {
            assert!(!place(&rt.state, top).is_empty());
        }
        assert_eq!(library::WALKS.get(), walks);
    }

    /// Its length is known a frame after the page is there. Nobody sees it
    /// then, so it takes no view of its own until the page has come in.
    #[cfg(feature = "probe")]
    #[test]
    fn a_rail_that_nobody_sees_waits_for_the_page_to_come_in() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut rt = crate::browse::tests::opened("albums");
        crate::probe::ceilings::settle(&mut rt);
        let rail = |rt: &rune::Runtime<State>| {
            let rail = &rt.state.browse.shelf.letters.rail;
            (rail.built.get(), rail.size.get())
        };
        let (_, full) = rail(&rt);
        assert_eq!(rail(&rt).0, full);
        let shorter = [full[0] - 40., full[1]];
        rt.state.browse.shelf.letters.rail.built.set(shorter);
        let builds = rt.stats.rebuilds;
        for _ in 0..12 {
            rt.step_headless(1. / 60.);
        }
        assert_eq!(rt.stats.rebuilds, builds, "a view for a rail nobody sees");
        for _ in 0..12 {
            rt.step_headless(1. / 60.);
        }
        assert_eq!(rt.stats.rebuilds, builds + 1);
        assert_eq!(rail(&rt).0, full);

        // One that is seen takes it at once.
        rt.state.browse.shelf.letters.rail.over = true;
        rt.state.browse.shelf.letters.rail.built.set(shorter);
        rt.step_headless(1. / 60.);
        assert_eq!(rail(&rt).0, full);
    }

    /// A name counts from its start before the artist does, and "The" is no
    /// part of it. A word typed on goes on from where it is.
    #[test]
    fn a_typed_word_finds_the_next_name() {
        let names = ["Moss Garden", "The Neon Coast", "Neon Harbour", "Garden"];
        let items: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                HomeItem::Artist(featherplay_ytm::ArtistSummary {
                    id: featherplay_core::model::ArtistId(i.to_string()),
                    name: (*name).into(),
                    thumbnail: None,
                })
            })
            .collect();
        let cards: Vec<_> = items.iter().enumerate().map(|(i, x)| ((0, i), x)).collect();
        for (word, from, to) in [
            ("n", 0, Some(1)),
            ("n", 2, Some(2)),
            ("N", 3, Some(1)),
            ("neon h", 1, Some(2)),
            ("the", 0, Some(1)),
            ("g", 0, Some(3)),
            ("coast", 0, Some(1)),
            ("x", 0, None),
        ] {
            assert_eq!(find(&cards, word, from), to, "{word} from {from}");
        }
    }
}
