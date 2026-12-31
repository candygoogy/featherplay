//! Whether the library has something. The notes of the rows, the menus and what these run
//! all go by the one answer of `has`.
use super::*;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Has {
    /// Their own playlist, which can be renamed and deleted.
    Own,
    Saved,
    No,
}

impl Has {
    pub(super) fn of(item: &HomeItem, on: bool) -> Self {
        match item {
            _ if !on => Self::No,
            HomeItem::Playlist(p) if p.owned => Self::Own,
            _ => Self::Saved,
        }
    }
}

/// The last complete answer for a part of a list: when it was asked for, and all it had.
type Part = Option<(Instant, HashSet<String>)>;

#[derive(Default)]
pub(super) struct Said {
    /// By key, from open pages, lists that broke off, and what was saved or removed here. The
    /// website doesn't say whose a playlist is.
    by_key: HashMap<String, (Option<Has>, Instant)>,
    /// By kind, Music's and the website's. Only playlists have a part that isn't in both.
    parts: [[Part; 2]; 3],
}

impl Said {
    /// Only the newest word counts. An answer can be late, and a page can be one that was
    /// kept. Whose it is can come from any that has it.
    pub(super) fn says(&mut self, key: String, has: Option<Has>, then: Instant) {
        let (last, at) = self.by_key.get(&key).copied().unwrap_or((None, then));
        let (new, old) = if at <= then { (has, last) } else { (last, has) };
        let has = new.or(old.filter(|has| *has != Has::No));
        self.by_key.insert(key, (has, at.max(then)));
    }

    /// A save the account confirmed in an earlier run, which its lists can still lack. What
    /// a page said in this one counts for more.
    pub(super) fn confirmed(&mut self, item: &HomeItem) {
        if let Some(entry) = Entry::card(item) {
            let word = (Some(Has::of(item, true)), Instant::now());
            self.by_key.entry(entry.key()).or_insert(word);
        }
    }

    /// When the part of a list that is held was asked for.
    pub(super) fn asked(&self, kind: Kind, website: bool) -> Option<Instant> {
        let part = self.parts[kind as usize][usize::from(website)].as_ref();
        part.map(|(asked, _)| *asked)
    }

    /// Since when everything is known that the library has of a kind: as long as the older
    /// one of its parts.
    pub(super) fn whole(&self, kind: Kind) -> Option<Instant> {
        self.asked(kind, false).min(self.asked(kind, true))
    }

    /// Takes in an answer, and gives which of its parts count. One that was asked for earlier
    /// than what is held says nothing at all, and what the disk had wasn't asked for.
    pub(super) fn listed(
        &mut self,
        kind: Kind,
        rows: &[Entry],
        complete: [bool; 2],
        asked: [Option<Instant>; 2],
        web: Option<&[PlaylistSummary]>,
    ) -> [bool; 2] {
        // What both have comes as a row of Music.
        let web = web.map(|web| web.iter().map(|p| bare_playlist_id(&p.id.0)));
        let web = web.map(Iterator::collect::<HashSet<_>>);
        let both = |id: &str| web.as_ref().is_none_or(|web| web.contains(id));
        let counts = [false, true].map(|web| {
            let held = self.asked(kind, web);
            held.is_none() || asked[usize::from(web)] >= held
        });
        for i in [0, 1] {
            let Some(asked) = asked[i].filter(|_| counts[i]) else {
                continue;
            };
            if complete[i] {
                let has = |row: &&Entry| match i {
                    0 => !row.web_only,
                    _ => row.web_only || both(&row.id),
                };
                let rows = rows.iter().filter(has);
                let ids = rows.map(|row| row.id.clone()).collect();
                self.parts[kind as usize][i] = Some((asked, ids));
                continue;
            }
            for row in rows.iter().filter(|row| usize::from(row.web_only) == i) {
                let has = if row.owned { Has::Own } else { Has::Saved };
                self.says(row.key(), (i == 0).then_some(has), asked);
            }
        }
        // The lists say the rest from now on.
        let (whole, parts) = (self.whole(kind), &self.parts[kind as usize]);
        self.by_key.retain(|key, (has, at)| {
            let (tag, id) = key.split_once(':').unwrap_or_default();
            tag != Entry::tag(kind)
                || podcast_playlist(id)
                || whole <= Some(*at)
                || *has != Some(Has::No) && parts.iter().flatten().any(|(_, ids)| ids.contains(id))
        });
        counts
    }

    /// The last that is known of it. `Some(None)` is in the library, but nobody said whose.
    fn last(&self, entry: &Entry) -> Option<Option<Has>> {
        let lists = self.parts[entry.kind as usize].iter().flatten();
        let there = lists.filter(|(_, ids)| ids.contains(&entry.id));
        let (there, whole) = (there.map(|(at, _)| *at).max(), self.whole(entry.kind));
        match self.by_key.get(&entry.key()) {
            Some((Some(Has::No), at)) if there < Some(*at) => Some(Some(Has::No)),
            Some((has, at)) if *has != Some(Has::No) && (there.is_some() || whole <= Some(*at)) => {
                Some(*has)
            }
            _ if there.is_some() => Some(None),
            _ => whole.map(|_| Some(Has::No)),
        }
    }

    #[cfg(all(test, feature = "probe"))]
    pub(super) fn len(&self) -> usize {
        self.by_key.len()
    }

    pub(super) fn canonicalize(&mut self, artists: &HashMap<String, String>) {
        for (channel, page) in artists {
            if let Some((has, at)) = self.by_key.remove(&format!("artist:{channel}")) {
                self.says(format!("artist:{page}"), has, at);
            }
            for (_, ids) in self.parts[Kind::Artist as usize].iter_mut().flatten() {
                if ids.remove(channel) {
                    ids.insert(page.clone());
                }
            }
        }
    }
}

/// What was said of it last, or None while that isn't known. A playlist that nobody named
/// the owner of isn't known either, since Remove would be wrong for one's own.
pub(super) fn has(s: &State, entry: &Entry) -> Option<Has> {
    let (sc, playlist) = (&s.home.shortcuts, entry.kind == Kind::Playlist);
    if playlist && account_playlist(&entry.id) {
        return None;
    }
    if playlist && podcast_playlist(&entry.id) {
        let of = |on| if on { Has::Saved } else { Has::No };
        let said = sc.said.by_key.get(&entry.key()).copied();
        let shows = s.browse.show_said(&entry.id);
        let shows = shows.map(|(on, at)| (Some(of(on)), at));
        let last = said.into_iter().chain(shows).max_by_key(|(_, at)| *at);
        return last
            .and_then(|(has, _)| has)
            .or_else(|| s.browse.show_known(&entry.id).map(of));
    }
    let owner = sc.playlists.get(&entry.id).filter(|_| playlist);
    if matches!(owner, Some((_, true))) {
        return Some(Has::Own);
    }
    match sc.said.last(entry)? {
        Some(has) => (has != Has::Own).then_some(has),
        None => (!playlist || owner.is_some()).then_some(Has::Saved),
    }
}

/// The page of this, which was asked for `then`, says whether the library has it.
pub(crate) fn page_says(home: &mut Home, item: &HomeItem, on: bool, then: Instant) {
    let sc = &mut home.shortcuts;
    if let Some(mut entry) = Entry::card(item) {
        canonical(&sc.artists, &mut entry);
        sc.said.says(entry.key(), Some(Has::of(item, on)), then);
        sc.sidebar_order += 1;
    }
}

/// The same for a playlist by its id.
pub(crate) fn has_list(s: &State, id: &str) -> Option<Has> {
    has(s, &Entry::new(Kind::Playlist, bare_playlist_id(id), ""))
}
