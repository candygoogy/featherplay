//! What is taken out of the sidebar's Recent by hand. Only this device's list changes:
//! Home, Stats, the pins and the library keep what they have.
use super::*;
use std::sync::Mutex;

/// So many removals are remembered of what nothing here would bring back. The others are
/// kept as long as the visits and the plays that would.
const MOST: usize = 200;

/// What was removed since the page was opened, and since the queue was started. The page
/// can be read again and the queue goes on, which is no new visit.
#[derive(Default)]
pub(super) struct Left {
    page: Vec<String>,
    queue: Vec<String>,
    /// What the disk doesn't have yet: a key, and whether it was taken out or is back. It
    /// goes there with the next save too if one failed, and is forgotten once it's written.
    waits: Arc<Mutex<Vec<(String, bool)>>>,
    /// What the Undo of the last message would bring back.
    undo: Vec<String>,
}

impl Left {
    pub(super) fn canonicalize(&mut self, artists: &HashMap<String, String>) {
        for keys in [&mut self.page, &mut self.queue, &mut self.undo] {
            canonical_keys(artists, keys);
        }
        for (key, _) in self.waits.lock().unwrap().iter_mut() {
            canonical_key(artists, key);
        }
    }

    pub(super) fn starts(&mut self) {
        self.queue.clear();
    }

    pub(super) fn goes_on(&self, entry: &Entry) -> bool {
        self.queue.iter().any(|key| entry.is(key))
    }
}

/// From here on a page that shows is opened anew.
pub(crate) fn page_left(home: &mut Home) {
    home.shortcuts.left.page.clear();
}

/// The open page has its rows, for the first time or again. `held` is what it says about
/// the library, and when it was asked.
pub(crate) fn page_shown(s: &mut State, item: &HomeItem, held: Option<(bool, Instant)>) {
    if let Some((on, then)) = held {
        said::page_says(&mut s.home, item, on, then);
    }
    let sc = &mut s.home.shortcuts;
    let Some(mut entry) = Entry::card(item) else {
        return;
    };
    canonical(&sc.artists, &mut entry);
    if !sc.left.page.iter().any(|key| entry.is(key)) {
        opened(s, item);
    }
}

pub(super) fn is_away(sc: &Shortcuts, entry: &Entry) -> bool {
    sc.stored.away.iter().any(|key| entry.is(key))
}

/// It was opened or played, so Recent has it again. The disk can hold more than was read yet.
pub(super) fn back(s: &mut State, source: &Source, entry: &Entry) {
    let sc = &mut s.home.shortcuts;
    sc.glide.restore(&entry.id);
    let left = &mut sc.left;
    let was = left.undo.len();
    for keys in [
        &mut sc.stored.away,
        &mut left.page,
        &mut left.queue,
        &mut left.undo,
    ] {
        keys.retain(|key| !entry.is(key));
    }
    // Once all of it is back there is nothing left to undo.
    if was > 0 && left.undo.is_empty() {
        s.withdraw_of(messages::Topic::Recent);
    }
    save(s, reading(s, source), [entry.key()], false);
}

/// The queue it was removed from goes on, and its play is about to be saved. That it's
/// away can have been dropped by then.
pub(super) fn stays(s: &mut State, source: &Source, entry: &Entry) {
    if !is_away(&s.home.shortcuts, entry) {
        s.home.shortcuts.stored.away.insert(0, entry.key());
        save(s, reading(s, source), [entry.key()], true);
    }
}

/// Before a row says that something isn't saved, the account is asked for that list.
pub(super) fn ensure(s: &mut State) {
    for kind in [Kind::Album, Kind::Artist] {
        let rows = &s.home.shortcuts.stored.library[kind as usize];
        let mut recent = s.home.shortcuts.recent.iter();
        if recent.any(|e| e.kind == kind && !rows.iter().any(|row| row.same(e))) {
            sidebar::ensure(s, kind);
        }
    }
}

/// Where the list of removals goes, or None while it can't be changed. A sign-in that isn't
/// kept has it in memory only, as the demo does.
fn backing(s: &State) -> Option<Option<(LibraryCache, String)>> {
    let source = s.source();
    if !same_login(s, &source) || crate::account::pending(s) {
        return None;
    }
    let backing = reading(s, &source);
    match &backing {
        Some((cache, _)) => (cache.active() && s.home.shortcuts.loaded).then_some(backing),
        None => (!matches!(&*source, Source::Unreachable)).then_some(None),
    }
}

/// Whether rows can be taken out now. Until the disk was read there is no ✕ and no Clear.
pub(super) fn editable(s: &State) -> bool {
    backing(s).is_some()
}

/// Makes these changes to the newest list of the disk, after those that still wait. What
/// else is there stays, also when it couldn't be read before.
fn save(
    s: &State,
    backing: Option<(LibraryCache, String)>,
    keys: impl IntoIterator<Item = String>,
    gone: bool,
) {
    let Some((cache, identity)) = backing else {
        return;
    };
    let waits = s.home.shortcuts.left.waits.clone();
    for key in keys {
        let mut waits = waits.lock().unwrap();
        waits.retain(|(other, _)| *other != key);
        waits.push((key, gone));
    }
    task::write_in_order(move || {
        let list = LibraryList::Dismissed;
        let changes = waits.lock().unwrap().clone();
        let wrote = update(&cache, &identity, list, |away: &mut Vec<String>| {
            let was = away.clone();
            for (key, gone) in &changes {
                away.retain(|other| other != key);
                if *gone {
                    away.insert(0, key.clone());
                }
            }
            if away.len() > MOST {
                let mut rows = Vec::new();
                let mut read = |list| {
                    update(&cache, &identity, list, |some: &mut Vec<Entry>| {
                        rows.append(some);
                        false
                    })
                };
                // Without one of them nobody knows what is still needed.
                if read(LibraryList::Recent) && read(LibraryList::Played) {
                    bound(away, &[&rows]);
                }
            }
            *away != was
        });
        if wrote {
            waits.lock().unwrap().retain(|one| !changes.contains(one));
        }
    });
}

/// The disk has what still waits before the app ends, if it can be written by then.
pub(crate) fn save_last(s: &State) {
    if !s.home.shortcuts.left.waits.lock().unwrap().is_empty() {
        save(s, reading(s, &s.source()), [], false);
    }
}

/// Drops the oldest removals that nothing in these lists would bring back.
fn bound(keys: &mut Vec<String>, lists: &[&[Entry]]) {
    let needed: HashSet<_> = lists
        .iter()
        .flat_map(|l| l.iter())
        .map(Entry::key)
        .collect();
    let mut others = 0;
    keys.retain(|key| {
        others += usize::from(!needed.contains(key));
        needed.contains(key) || others <= MOST
    });
}

/// Takes one row out, with a way back. It fades where it is before the others close up.
pub(super) fn remove(s: &mut State, entry: &Entry) {
    let message = messages::of_card(s, &entry.item(), tr!("Removed from Recent"));
    take(s, vec![entry.key()], message);
}

/// Takes every row out, also those that wait behind the ones in sight.
pub(super) fn clear(s: &mut State) {
    let sc = &s.home.shortcuts;
    let all = [
        &sc.recent,
        &sc.visits,
        &sc.stored.recent,
        &sc.stored.record.played,
        &sc.learned.played,
    ];
    let mut seen = HashSet::new();
    let keys = all.into_iter().flatten().map(Entry::key);
    let keys = keys.filter(|key| seen.insert(key.clone())).collect();
    let covers = sc.sidebar_rows[SHORT].iter().filter_map(|row| match row {
        SidebarRow::Recent(i) => Some(sc.recent[*i].thumbnail.as_deref()),
        _ => None,
    });
    let message = Message::of(
        tr!("Recent cleared"),
        tr!("Nothing in your library changed"),
    );
    take(s, keys, message.done().covers(s, covers));
}

fn take(s: &mut State, mut keys: Vec<String>, message: Message) {
    let Some(backing) = backing(s) else {
        return;
    };
    let sc = &mut s.home.shortcuts;
    // A row that is on its way out can still be pressed, and has no place among the others.
    keys.retain(|key| !sc.stored.away.contains(key));
    let rows = sc.recent.iter().filter(|e| !is_away(sc, e)).enumerate();
    let rows: Vec<_> = rows
        .filter(|(_, e)| keys.contains(&e.key()))
        .map(|(at, e)| (at, e.clone()))
        .collect();
    if rows.is_empty() {
        return;
    }
    let left = &mut sc.left;
    for list in [&mut sc.stored.away, &mut left.page, &mut left.queue] {
        list.retain(|key| !keys.contains(key));
        list.splice(..0, keys.iter().cloned());
    }
    // The page and the queue forget theirs when they end.
    bound(
        &mut sc.stored.away,
        &[
            &sc.visits,
            &sc.stored.recent,
            &sc.stored.record.played,
            &sc.learned.played,
        ],
    );
    // A pin can also have a visit. Only its visit goes away.
    let leaving = rows
        .iter()
        .filter(|(_, e)| !sc.pins.iter().any(|pin| pin.same(e)));
    sc.glide.leave(leaving.map(|(_, e)| e.id.clone()));
    sc.sidebar_order += 1;
    sc.slide.forget();
    sc.left.undo.clone_from(&keys);
    let visits: Vec<_> = sc.visits.iter().map(Entry::key).collect();
    // The newest of them is first on the disk too.
    save(s, backing, keys.iter().rev().cloned(), true);
    let source = s.source();
    let message = message.gone().topic(messages::Topic::Recent);
    s.tell(message.undo(s.tr("Undo"), move |s| {
        if Arc::ptr_eq(&s.source(), &source) {
            put_back(s, &keys, &rows, &visits);
        }
    }));
}

/// The rows are where they were. What was opened since then comes before them, as on the
/// next visit.
fn put_back(s: &mut State, keys: &[String], rows: &[(usize, Entry)], visits: &[String]) {
    let Some(backing) = backing(s) else {
        return;
    };
    let list = sidebar_list(s);
    let sc = &mut s.home.shortcuts;
    let stood = sc.stands(list);
    let mut keys = keys.to_vec();
    canonical_keys(&sc.artists, &mut keys);
    let left = &mut sc.left;
    for list in [&mut sc.stored.away, &mut left.page, &mut left.queue] {
        list.retain(|key| !keys.contains(key));
    }
    left.undo.clear();
    let gone = |e: &Entry| e.kind == Kind::Playlist && s.browse.saves.gone(&e.id);
    let mut rows = rows.to_vec();
    for (_, entry) in &mut rows {
        canonical(&sc.artists, entry);
        sc.glide.restore(&entry.id);
    }
    if sc.visits.iter().map(Entry::key).eq(visits.iter().cloned()) {
        for (at, entry) in rows {
            if !gone(&entry) && !sc.recent.iter().any(|e| e.same(&entry)) {
                sc.recent.insert(at.min(sc.recent.len()), entry);
            }
        }
        sc.recent.truncate(MAX_RECENT);
    } else {
        sc.follow_recent();
    }
    save(s, backing, keys, false);
    refresh(s);
    s.home.shortcuts.settles(stood, true);
}

/// So many cards of Home as if they had been opened, the first ones pinned.
#[cfg(feature = "probe")]
pub(crate) fn preview_recent(s: &mut State, pins: usize, count: usize) {
    s.settings.sidebar_short = true;
    let shelves = s.home.feed.shelves.iter();
    let cards: Vec<_> = shelves
        .flat_map(|shelf| shelf.items.iter().cloned())
        .collect();
    let mut entries: Vec<Entry> = Vec::new();
    for entry in cards.iter().filter_map(Entry::card) {
        if !entries.iter().any(|e| e.same(&entry)) {
            entries.push(entry);
        }
    }
    // Home has only so many cards. The others have made-up names.
    let known = entries.len();
    for i in 0..(pins + count).saturating_sub(known) {
        let mut entry = entries[i % known].clone();
        entry.id = format!("{}-{i}", entry.id);
        entry.title = format!("{} {}", entry.title, i + 2);
        entries.push(entry);
    }
    for entry in entries.iter().take(pins).rev() {
        change(s, entry.clone(), Command::Pin);
    }
    let sc = &mut s.home.shortcuts;
    sc.stored.recent.clear();
    sc.stored.record.played.clear();
    sc.visits = entries.into_iter().skip(pins).take(count).collect();
    visit(s);
}

impl Shortcuts {
    /// The rows that were removed have faded. The others take their places.
    pub(super) fn close_up(&mut self, list: usize) {
        let stood = self.stands(list);
        let away = &self.stored.away;
        self.recent.retain(|e| !away.iter().any(|key| e.is(key)));
        self.reorder(list);
        self.settles(stood, false);
    }
}

#[cfg(all(test, feature = "probe"))]
mod tests;
