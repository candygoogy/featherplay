//! Taking cards out of the library, and putting them back. One such run at a
//! time: each card is asked for once, and only what the account answers changes
//! the shelf. Nothing is asked for again, or later.
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Instant;

use featherplay_controller::catalog::Source;
use featherplay_core::model::{ArtistId, PlaylistId};
use featherplay_core::text::plain;
use featherplay_core::{tr, trn};
use featherplay_ytm::convert::{account_playlist, bare_playlist_id};
use featherplay_ytm::{ApiError, HomeItem};
use rune::{Color, El, LiveRegion, LoopSpec, Tx, WakeKey, row};

use super::super::data::{Rows, card_id, card_name};
use super::super::{Tab, cache, saves};
use super::{Page, State, library, picks};
use crate::home;
use crate::menus;
use crate::messages::{Message, of_card};
use crate::ui::motion;

/// So many of them are asked for side by side.
const LANES: usize = 4;
/// An answer sooner than this needs no sign that it is waited for.
const PATIENCE: f64 = 0.4;
const DIM: f32 = 0.4;
const WAITS: WakeKey = WakeKey::new(u64::from_be_bytes(*b"remWaits"));

#[derive(Clone, Copy, Debug, PartialEq)]
enum Told {
    Waits,
    Asked,
    /// `shown` once the shelf has it too.
    Done {
        shown: bool,
    },
    /// The account said no, because of the login or not.
    Refused {
        login: bool,
    },
    Consent,
    /// It may have been done. A new list decides.
    Lost,
    Unsure,
}

#[cfg(feature = "probe")]
mod pretend;
#[cfg(feature = "probe")]
pub(crate) use pretend::Book;
#[cfg(feature = "probe")]
use pretend::Pretend;
#[cfg(all(test, feature = "probe"))]
mod tests;

struct Card {
    item: HomeItem,
    /// What a write names: an album's list, an artist's channel.
    target: Option<String>,
    told: Told,
    /// When the list was asked for that decided.
    listed: Option<Instant>,
}

/// One press on Remove, or on its Undo.
pub(in crate::browse) struct Removal {
    /// They come back.
    on: bool,
    /// Or come for the first time.
    first: bool,
    /// A late answer from before a change of the login is for another one.
    generation: u64,
    cards: Vec<Card>,
    source: Arc<Source>,
    /// Some of what was picked is the person's own, and stays.
    own: bool,
    /// Those that go out now.
    out: Vec<usize>,
    since: Option<f64>,
    /// It takes long enough to say so.
    late: bool,
    /// The lists are read once more, for what was lost.
    reads: bool,
}

/// A card and what its write names, for Undo.
pub(super) type Found = (HomeItem, Option<String>);

impl Removal {
    fn waits(&self, id: &str) -> bool {
        let stays = |told| matches!(told, Told::Refused { .. } | Told::Consent | Told::Unsure);
        let mut cards = self.cards.iter();
        !self.on && cards.any(|card| card_id(&card.item) == id && !stays(card.told))
    }

    fn all(&self, is: fn(&Told) -> bool) -> impl Iterator<Item = usize> {
        let cards = self.cards.iter().enumerate();
        cards.filter_map(move |(i, card)| is(&card.told).then_some(i))
    }
}

/// Whether a run is under way. No other change of the library begins then.
pub(crate) fn runs(s: &State) -> bool {
    s.browse.removal.is_some()
}

/// Why Remove cannot be used now. A page's own Save can still be on its way,
/// for the same thing.
pub(crate) fn busy(s: &State) -> Option<String> {
    let b = &s.browse;
    let saving = !b.saving.is_empty() || b.subscriptions.values().any(|x| x.1);
    (runs(s) || saving || crate::playlists::saves(s)).then(|| wait(s))
}

pub(crate) fn wait(s: &State) -> String {
    s.tr("Wait until the last change is done")
}

/// Whether this card is on its way out.
pub(super) fn takes(s: &State, id: &str) -> bool {
    let run = s.browse.removal.as_ref();
    run.is_some_and(|run| run.waits(id))
}

/// A song has its own entry for this, and one's own playlist would be deleted.
pub(super) fn removable(s: &State, item: &HomeItem) -> bool {
    match item {
        HomeItem::Track(_) => false,
        HomeItem::Playlist(p) => {
            let id = bare_playlist_id(&p.id.0);
            if p.owned
                || account_playlist(id)
                || matches!(s.home.sidebar_playlist(id), Some((_, true)))
            {
                return false;
            }
            !p.web_only || home::has_list(s, id) == Some(home::Has::Saved)
        }
        _ => true,
    }
}

// The web grid has no ownership information. Keep a disabled row in
// the menu until its page answers. Removal itself still requires proof.
fn unknown(s: &State, item: &HomeItem) -> bool {
    matches!(item, HomeItem::Playlist(p) if p.web_only && !p.owned
        && !account_playlist(&p.id.0)
        && home::has_list(s, &p.id.0).is_none())
}

pub(crate) fn waits(s: &State, item: &HomeItem) -> Option<String> {
    if unknown(s, item) && !removable(s, item) {
        Some(crate::browse::OwnerCheck::reason(s, s.menus.owner.as_ref()))
    } else {
        busy(s)
    }
}

/// Whether the menu of this card has Remove.
pub(crate) fn offered(s: &State, item: &HomeItem) -> bool {
    let here =
        s.library() == Page::Library && s.signed_in && (removable(s, item) || unknown(s, item));
    here && s
        .browse
        .cards_here()
        .contains(bare_playlist_id(card_id(item)))
}

/// Remove, from the button, the Delete key or a card's menu.
pub(crate) fn remove(s: &mut State, items: Vec<HomeItem>, tx: &mut Tx) {
    if let Some(why) = busy(s) {
        tx.announce(why, LiveRegion::Polite);
        return;
    }
    let source = s.source();
    if items.is_empty()
        || !menus::account(s, &source, /* tr */ "Sign in to change your library")
    {
        return;
    }
    let all: Vec<_> = items.iter().map(|x| card_id(x).to_owned()).collect();
    let cards: Vec<_> = items
        .into_iter()
        .filter(|item| removable(s, item))
        .collect();
    let (n, own) = (cards.len(), cards.len() < all.len());
    if n == 0 {
        s.tell(s.tr("Your own playlists stay"));
        return;
    }
    let found = cards.into_iter().map(|item| {
        let target = target(&item);
        (item, target)
    });
    let found = found.collect();
    picks::release(s, &all, tx);
    start(s, source, found, (false, false), own);
    tx.announce(
        trn!("Removing {n}" | "Removing {n}" % n),
        LiveRegion::Polite,
    );
}

/// Save to library, or Subscribe, for something that no page has to be open for.
pub(crate) fn save(s: &mut State, item: HomeItem, tx: &mut Tx) {
    if let Some(why) = busy(s) {
        tx.announce(why, LiveRegion::Polite);
        return;
    }
    let source = s.source();
    let reason = match &item {
        HomeItem::Artist(_) => "Sign in to subscribe to artists",
        HomeItem::Album(_) => "Sign in to save albums to your library",
        _ => "Sign in to save playlists to your library",
    };
    if menus::account(s, &source, reason) {
        let target = target(&item);
        start(s, source, vec![(item, target)], (true, true), false);
    }
}

/// What a write names, where the card has it.
fn target(item: &HomeItem) -> Option<String> {
    match item {
        HomeItem::Album(a) => a.list.as_ref().map(|list| list.0.clone()),
        HomeItem::Playlist(p) => Some(bare_playlist_id(&p.id.0).to_owned()),
        _ => None,
    }
}

fn start(
    s: &mut State,
    source: Arc<Source>,
    cards: Vec<Found>,
    (on, first): (bool, bool),
    own: bool,
) {
    let cards = cards.into_iter().map(|(item, target)| Card {
        item,
        target,
        told: Told::Waits,
        listed: None,
    });
    let mut cards: Vec<_> = cards.collect();
    if on {
        // What is saved last stands first.
        cards.reverse();
    }
    #[cfg(feature = "probe")]
    if let Some(account) = &s.browse.pretend {
        account.lock().unwrap().press += 1;
    }
    // What the last one could not do is tried again, or is not the news any more.
    if let Some(id) = s.browse.refused.take() {
        s.withdraw(id);
    }
    s.browse.removal = Some(Removal {
        on,
        first,
        generation: s.browse.generation,
        cards,
        source,
        own,
        out: Vec::new(),
        since: None,
        late: false,
        reads: false,
    });
    for _ in 0..LANES {
        ask(s);
    }
}

/// Ask for the next card that has not been asked for.
fn ask(s: &mut State) {
    #[cfg(feature = "probe")]
    let pretend = s.browse.pretend.clone();
    let Some(run) = &mut s.browse.removal else {
        return;
    };
    let Some(i) = run.all(|told| *told == Told::Waits).next() else {
        return;
    };
    run.cards[i].told = Told::Asked;
    let (on, source, generation) = (run.on, run.source.clone(), run.generation);
    let (item, target) = (run.cards[i].item.clone(), run.cards[i].target.clone());
    let catalog = s.transport.catalog.clone();
    let work = move |src: Arc<Source>| async move {
        let may = || catalog.accepts_write(&src);
        #[cfg(feature = "probe")]
        if let Some(account) = pretend {
            return Ok(tell(&Pretend::new(account), &item, target, on, may).await);
        }
        Ok(tell(&*src, &item, target, on, may).await)
    };
    menus::request(s, source, work, move |s, answer| {
        let run = s.browse.removal.as_mut();
        let run = run.filter(|run| run.generation == generation);
        if let (Ok((target, told)), Some(run)) = (answer, run) {
            (run.cards[i].target, run.cards[i].told) = (target, told);
            ask(s);
            (s.wake())();
        }
    });
}

/// Look up what the write names where that is not known, and write once. The
/// login can end during the look-up, so `may` is asked right before the write.
async fn tell(
    account: &impl Account,
    item: &HomeItem,
    target: Option<String>,
    on: bool,
    may: impl Fn() -> bool,
) -> (Option<String>, Told) {
    let login = |e: &ApiError| matches!(e, ApiError::AuthExpired | ApiError::SignInRequired);
    let target = match target {
        Some(target) => target,
        None => match account.look_up(item).await {
            Ok(Some(target)) => target,
            Ok(None) => return (None, Told::Refused { login: false }),
            Err(ApiError::ConsentRequired) => return (None, Told::Consent),
            Err(e) => return (None, Told::Refused { login: login(&e) }),
        },
    };
    if !may() {
        return (Some(target), Told::Refused { login: true });
    }
    let told = match account.write(item, &target, on).await {
        Ok(()) => Told::Done { shown: false },
        Err(ApiError::ConsentRequired) => Told::Consent,
        Err(e) if e.refused() => Told::Refused { login: login(&e) },
        // A refusal can read like a lost answer.
        Err(_) => Told::Lost,
    };
    (Some(target), told)
}

trait Account: Sync {
    /// None for an artist that nobody can subscribe to.
    fn look_up(
        &self,
        item: &HomeItem,
    ) -> impl Future<Output = Result<Option<String>, ApiError>> + Send;
    fn write(
        &self,
        item: &HomeItem,
        target: &str,
        on: bool,
    ) -> impl Future<Output = Result<(), ApiError>> + Send;
}

impl Account for Source {
    async fn look_up(&self, item: &HomeItem) -> Result<Option<String>, ApiError> {
        Ok(match item {
            HomeItem::Album(a) => self.album(&a.id).await?.playlist.map(|list| list.0),
            HomeItem::Artist(a) => {
                let page = self.artist(&a.id).await?;
                (!page.no_subscribe).then(|| page.subscribe_to().0.clone())
            }
            _ => None,
        })
    }

    async fn write(&self, item: &HomeItem, target: &str, on: bool) -> Result<(), ApiError> {
        let target = target.to_owned();
        if matches!(item, HomeItem::Artist(_)) {
            self.subscribe(&ArtistId(target), on).await
        } else if on {
            self.save_to_library(&PlaylistId(target)).await
        } else {
            self.remove_playlist_from_library(&PlaylistId(target)).await
        }
    }
}

/// Brings what was answered onto the shelf. Cards go out and the others close
/// up behind them before the next ones go.
pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let here = s.library() == Page::Library && !s.hidden;
    let b = &mut s.browse;
    let Some(run) = &mut b.removal else {
        return false;
    };
    let (mut dirty, mut slow) = (false, false);
    let since = *run.since.get_or_insert(tx.clock());
    if tx.clock() < since + PATIENCE {
        tx.wake_at_key(WAITS, since + PATIENCE);
    } else if !run.late {
        (run.late, dirty, slow) = (true, true, true);
    }
    let glide = &mut b.shelf.glide;
    let out = std::mem::take(&mut run.out);
    if !out.is_empty() {
        let goes = |&i: &usize| glide.leaves(card_id(&run.cards[i].item));
        if here && out.iter().any(goes) {
            run.out = out;
        } else {
            show(s, &out);
            (dirty, slow) = (true, true);
        }
    } else if !here || !glide.moving() {
        let mut done: Vec<_> = run
            .all(|told| *told == Told::Done { shown: false })
            .collect();
        if run.on {
            // Each comes before the one that came back last, in that order.
            let open = |told: &Told| matches!(told, Told::Waits | Told::Asked | Told::Lost);
            let first = run.all(open).next();
            done.retain(|&i| first.is_none_or(|first| i < first));
        }
        if done.is_empty() {
            say_back(s, slow);
            return settle(s) || dirty;
        }
        dirty = true;
        if here && !run.on {
            let ids = done.iter().map(|&i| card_id(&run.cards[i].item).to_owned());
            glide.leave(ids);
            run.out = done;
        } else {
            show(s, &done);
            slow = true;
        }
    }
    say_back(s, slow);
    tx.wake_after(std::time::Duration::ZERO);
    dirty
}

/// How far it has come, until it is over: what comes back has no card yet that
/// could show that it is waited for.
fn say_back(s: &mut State, news: bool) {
    let Some(run) = &s.browse.removal else { return };
    if !news || !run.on || run.first || !run.late {
        return;
    }
    let of = run.cards.len();
    let done = run.all(|told| *told == Told::Done { shown: true }).count();
    let message = Message::of(
        trn!("Putting {n} back" | "Putting {n} back" % of),
        tr!("{} of {}", done, of),
    );
    let message = pictures(s, message, run).part(done, of);
    s.tell(message);
}

/// The lists have these changes from now on.
fn show(s: &mut State, done: &[usize]) {
    let Some(run) = &mut s.browse.removal else {
        return;
    };
    let on = run.on;
    let (mut cards, mut listed) = (Vec::new(), Vec::new());
    for &i in done {
        let card = &mut run.cards[i];
        card.told = Told::Done { shown: true };
        cards.push((card.item.clone(), card.target.clone()));
        listed.extend(card.listed.map(|then| (i, then)));
    }
    // Only now is there something new to undo.
    if !on {
        for (told, _) in std::mem::take(&mut s.browse.undo) {
            s.withdraw(told);
        }
    }
    // What an artist's page did before is not the last word any more.
    for channel in cards.iter().filter_map(|(_, target)| target.clone()) {
        s.browse.subscriptions.remove(&ArtistId(channel));
    }
    library::changes(s, |s| saves::all_changed(s, cards, on));
    let b = &mut s.browse;
    if let Some(run) = &b.removal {
        for (i, then) in listed {
            b.saves.decide(card_id(&run.cards[i].item), None, then);
        }
    }
    // The page of one of them can be open.
    let mut content = std::mem::take(&mut s.browse.content);
    s.browse.settle(&mut content);
    s.browse.content = content;
}

/// Once every answer is there: what was lost is looked for in a new list, and
/// then the run is over.
fn settle(s: &mut State) -> bool {
    let Some(run) = &mut s.browse.removal else {
        return false;
    };
    let waits = |told: &Told| matches!(told, Told::Waits | Told::Asked);
    if run.reads || run.all(waits).next().is_some() {
        return false;
    }
    let lost: Vec<_> = run.all(|told| *told == Told::Lost).collect();
    if lost.is_empty() {
        finish(s);
        return true;
    }
    run.reads = true;
    let generation = run.generation;
    let source = run.source.clone();
    let mut tabs: Vec<Tab> = Vec::new();
    for &i in &lost {
        let tab = saves::tab(&run.cards[i].item);
        if !tabs.contains(&tab) {
            tabs.push(tab);
        }
    }
    let then = Instant::now();
    let work = move |src: Arc<Source>| async move {
        let mut lists = Vec::new();
        for tab in tabs {
            if let Ok(mut list) = cache::fetch(&src, tab, None).await
                && let Some(group) = list.groups.pop()
            {
                lists.push((tab, group.rows, !list.partial));
            }
        }
        Ok(lists)
    };
    menus::request(s, source, work, move |s, lists| {
        #[cfg(feature = "probe")]
        let lists = lists.map(|lists| match &s.browse.pretend {
            Some(account) => account.lock().unwrap().lists(lists),
            None => lists,
        });
        let run = s.browse.removal.as_ref();
        if run.is_some_and(|run| run.generation == generation) {
            decide(s, &lists.unwrap_or_default(), then);
            (s.wake())();
        }
    });
    false
}

fn decide(s: &mut State, lists: &[(Tab, Rows, bool)], then: Instant) {
    let b = &mut s.browse;
    let Some(run) = &mut b.removal else {
        return;
    };
    run.reads = false;
    for card in run.cards.iter_mut().filter(|card| card.told == Told::Lost) {
        let id = bare_playlist_id(card_id(&card.item));
        let is = |x: &str| x == id || Some(x) == card.target.as_deref();
        let list = lists.iter().find(|x| x.0 == saves::tab(&card.item));
        let there = list.and_then(|(_, rows, whole)| {
            let Rows::Cards(items) = rows else {
                return None;
            };
            let there = items.iter().any(|x| is(bare_playlist_id(card_id(x))));
            (there || *whole).then_some(there)
        });
        (card.told, card.listed) = if there == Some(run.on) {
            (Told::Done { shown: false }, Some(then))
        } else {
            (Told::Unsure, None)
        };
        // What was known of it before the write is no longer known.
        b.saves.decide(id, there, then);
    }
}

/// The run is over, and is told of in one message.
fn finish(s: &mut State) {
    let Some(run) = s.browse.removal.take() else {
        return;
    };
    s.worked();
    let (on, first, total) = (run.on, run.first, run.cards.len());
    let artist = matches!(
        run.cards.first().map(|card| &card.item),
        Some(HomeItem::Artist(_))
    );
    let count = |is: fn(&Told) -> bool| run.all(is).count();
    let done = count(|told| matches!(told, Told::Done { .. }));
    let consent = count(|told| *told == Told::Consent) > 0;
    let refused = count(|told| matches!(told, Told::Refused { .. } | Told::Consent));
    let login = count(|told| matches!(told, Told::Refused { login: true })) > 0;
    let unsure = count(|told| *told == Told::Unsure);
    let is = |card: &Card| matches!(card.told, Told::Done { .. });
    // The message has the name and the cover of one card.
    let one = total == 1;
    // What did not come back is on no shelf where it could be looked for.
    let mut away = run.cards.iter().filter(|card| on && !is(card));
    let away = away.next().filter(|_| !one && total - done == 1);
    let away = away.map(|card| format!("“{}”", plain(card_name(&card.item))));
    let mut said: Vec<String> = Vec::new();
    if done > 0 {
        said.push(match (one, on) {
            (true, true) if first && artist => tr!("Subscribed").into(),
            (true, true) if first => menus::in_library(true).into(),
            (true, true) => tr!("Back in your library").into(),
            (true, false) => menus::in_library(false).into(),
            (_, true) => {
                trn!("{n} is back in your library" | "{n} are back in your library" % done)
            }
            _ => trn!("Removed {n} from your library" | "Removed {n} from your library" % done),
        });
    }
    if refused > 0 {
        said.push(match (&away, one, on) {
            (Some(name), ..) => tr!("{} couldn't be put back", name),
            (_, true, true) if first && artist => tr!("Couldn't subscribe").into(),
            (_, true, true) if first => tr!("Couldn't be saved").into(),
            (_, true, true) => tr!("Couldn't be put back").into(),
            (_, true, _) => tr!("Couldn't be removed").into(),
            (.., true) => trn!("{n} couldn't be put back" | "{n} couldn't be put back" % refused),
            _ => trn!("{n} couldn't be removed" | "{n} couldn't be removed" % refused),
        });
    }
    if unsure > 0 {
        said.push(match (&away, one, on) {
            (Some(name), ..) => tr!("Couldn't confirm that {} is back", name),
            (_, true, true) if first => tr!("Couldn't confirm that it was saved").into(),
            (_, true, true) => tr!("Couldn't confirm that it is back").into(),
            (_, true, _) => tr!("Couldn't confirm that it was removed").into(),
            (.., true) => trn!(
                "Couldn't confirm that {n} is back" | "Couldn't confirm that {n} are back" % unsure
            ),
            _ => trn!(
                "Couldn't confirm that {n} was removed"
                    | "Couldn't confirm that {n} were removed" % unsure
            ),
        });
    }
    if login {
        said.push(tr!("Sign in again, then try once more").into());
    } else if consent {
        said.push(s.tr(crate::home::CONSENT));
    }
    if run.own {
        said.push(s.tr("Your own playlists stay"));
    }
    let message = if one {
        of_card(s, &run.cards[0].item, said.join(". "))
    } else {
        let more = said.split_off(1).join(". ");
        let first = said.remove(0);
        let message = if more.is_empty() {
            Message::line(first)
        } else {
            Message::of(first, more)
        };
        pictures(s, message, &run)
    };
    let message = match (done == total, on) {
        (false, _) => message.failed(),
        (true, true) => message.done(),
        (true, false) => message.gone(),
    };
    if done > 0 {
        cache::amend(
            s,
            &run.source,
            run.cards.iter().filter(|x| is(x)).map(|x| &x.item),
        );
    }
    // Undo is for what was taken out, or for what is still not back.
    let cards = run.cards.into_iter().filter(|card| is(card) != on);
    let mut cards: Vec<_> = cards.map(|card| (card.item, card.target)).collect();
    if on {
        cards.reverse();
    }
    if !cards.is_empty() {
        let name = s.tr(if on { "Try again" } else { "Undo" });
        offer(
            s,
            message,
            name,
            run.source,
            cards,
            move |s, source, cards| {
                start(s, source, cards, (true, first), false);
            },
        );
        return;
    }
    // Without a button it leaves the Undo of the removal before this one.
    s.tell(if login {
        menus::sign_in(s, message)
    } else if consent {
        menus::consent(s, message)
    } else {
        message
    });
    if done < total {
        s.browse.refused = Some(s.messages.last());
    }
}

/// With the covers of the first cards.
fn pictures(s: &State, message: Message, run: &Removal) -> Message {
    let urls = run.cards.iter().map(|card| match &card.item {
        HomeItem::Track(_) => None,
        HomeItem::Album(a) => a.thumbnail.as_deref(),
        HomeItem::Playlist(p) => p.thumbnail.as_deref(),
        HomeItem::Artist(a) => a.thumbnail.as_deref(),
    });
    let message = message.covers(s, urls);
    match run.cards.first().map(|card| &card.item) {
        Some(HomeItem::Artist(_)) => message.round(),
        _ => message,
    }
}

/// A message that offers to put cards into the library, and those it still can.
pub(in crate::browse) type Offer = (u64, Weak<RefCell<Vec<Found>>>);

/// After every change of the library: what has come back otherwise is not put back again.
pub(in crate::browse) fn put_back(s: &mut State) {
    let (saves, mut over) = (&s.browse.saves, Vec::new());
    s.browse.undo.retain(|(told, cards)| {
        let Some(cards) = cards.upgrade() else {
            return false;
        };
        let mut cards = cards.borrow_mut();
        cards.retain(|(item, _)| !saves.has(item));
        if cards.is_empty() {
            over.push(*told);
        }
        !cards.is_empty()
    });
    for told in over {
        s.withdraw(told);
    }
}

/// Says this, with a button that puts these back into the library. While another change is
/// under way that says so, and is there again after it.
pub(super) fn offer(
    s: &mut State,
    message: Message,
    name: String,
    source: Arc<Source>,
    cards: Vec<Found>,
    undo: impl Fn(&mut State, Arc<Source>, Vec<Found>) + Clone + 'static,
) {
    let again = (message.clone(), name.clone());
    let cards = Rc::new(RefCell::new(cards));
    let left = Rc::downgrade(&cards);
    let act = move |s: &mut State| {
        if !menus::current(s, &source) {
            return;
        }
        // A list that was read since can have some of them again.
        put_back(s);
        if cards.borrow().is_empty() {
            return;
        }
        let Some(why) = busy(s) else {
            return undo(s, source.clone(), cards.take());
        };
        let (message, name) = again.clone();
        offer(s, message, name, source.clone(), cards.take(), undo.clone());
        s.tell(why);
    };
    s.tell(message.act(name, act).lasts());
    s.browse.undo.push((s.messages.last(), left));
}

/// A card that is on its way out, or that stays after all.
pub(super) fn dims(card: El, out: bool) -> El {
    let fade = motion::fade(motion::HOVER);
    motion::moves(
        "taken",
        card.opacity(if out { DIM } else { 1. })
            .opacity_motion(fade),
    )
}

/// The sign over a card's cover that its answer takes a while.
pub(super) fn ring(s: &State, id: &str) -> Option<El> {
    static RING: rune::Icon = rune::Icon {
        name: "library-waits",
        view: 24.,
        body: r#"<path fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" d="M12 5 A7 7 0 1 1 5 12"/>"#,
    };
    // A ring that stands still reads as a letter.
    static CLOCK: rune::Icon = rune::Icon {
        name: "library-waits-still",
        view: 24.,
        body: r#"<path fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" d="M12 4 A8 8 0 1 1 11.9 4 M12 8 V12.4 L15 14"/>"#,
    };
    let run = s.browse.removal.as_ref()?;
    let mut cards = run.cards.iter();
    let card = cards.find(|card| card_id(&card.item) == id)?;
    let waits = matches!(card.told, Told::Waits | Told::Asked | Told::Lost);
    if !run.late || run.on || !waits {
        return None;
    }
    let mark = if s.wheel.reduced.get() {
        rune::icon(&CLOCK, 16.)
    } else {
        rune::icon(&RING, 16.).looping(LoopSpec::rotation(0.9).fps(30.))
    };
    let ring = row()
        .key("card-waits")
        .size(24., 24.)
        .radius(12.)
        .center()
        .fill(Color::BLACK.alpha(0.56))
        .inert()
        .a11y_hidden()
        .child(mark.color(Color::WHITE));
    Some(motion::answers(ring, s.wheel.reduced.get()))
}
