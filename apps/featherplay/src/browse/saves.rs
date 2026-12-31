//! What was saved here or taken out of the library. The service can take a
//! moment to know it, so its older lists and pages are shown with the change.
pub(crate) mod confirmed;

use super::*;
use featherplay_ytm::{AlbumSummary, PlaylistSummary};

#[derive(Clone)]
pub(super) struct Save {
    item: HomeItem,
    /// Every id that it goes by. An artist's page and channel can have their own.
    ids: Vec<String>,
    on: bool,
    at: Instant,
    /// When the newest list was asked for, from the first that had the change
    /// on. `on` is what it says, and later answers are right.
    listed: Option<Instant>,
    /// Only the title changes, including in an existing row on disk.
    rename: bool,
    /// A playlist save still waiting for its first complete listing.
    receipt: Option<confirmed::Receipt>,
}

/// The newest one first. No two of them have an id in common.
#[derive(Default)]
pub(crate) struct Saves {
    changes: Vec<Save>,
    /// Newest complete Podcasts answer, before any changes made here.
    podcasts: Option<(Instant, HashSet<String>)>,
    /// Bare playlist id to its confirmed name, or None for a permanent deletion.
    edits: HashMap<String, Option<Rename>>,
    /// Bare playlist ids a live read disproved as owned (even on a partial list).
    denied: HashSet<String>,
}

struct Rename {
    at: Instant,
    title: String,
    previous: String,
}

impl Save {
    fn is(&self, id: &str) -> bool {
        let id = bare_playlist_id(id);
        self.ids.iter().any(|x| x == id)
            || matches!(&self.item, HomeItem::Playlist(p)
                if confirmed::same(&p.id.0, id))
    }

    fn known(&self, then: Instant) -> bool {
        self.listed.is_some_and(|at| then >= at)
    }
}

/// A row of a list on the page or on the disk.
pub(super) trait Listed: Sized {
    fn id(&self) -> &str;
    fn of(card: &HomeItem) -> Option<Self>;
}

impl Listed for HomeItem {
    fn id(&self) -> &str {
        data::card_id(self)
    }

    fn of(card: &HomeItem) -> Option<Self> {
        Some(card.clone())
    }
}

macro_rules! listed {
    ($($row:ty => $card:ident),*) => {$(
        impl Listed for $row {
            fn id(&self) -> &str {
                &self.id.0
            }

            fn of(card: &HomeItem) -> Option<Self> {
                match card {
                    HomeItem::$card(row) => Some(row.clone()),
                    _ => None,
                }
            }
        }
    )*};
}

listed!(AlbumSummary => Album, ArtistSummary => Artist, PlaylistSummary => Playlist, Track => Track);

/// Puts into a list what it lacks.
pub(super) fn lay<T: Listed>(missing: &[Save], rows: &mut Vec<T>) {
    for save in missing {
        if save.rename {
            if let Some(at) = rows.iter().position(|row| save.is(row.id()))
                && let Some(row) = T::of(&save.item)
            {
                rows[at] = row;
            }
        } else if !save.on {
            rows.retain(|row| !save.is(row.id()));
        } else if !rows.iter().any(|row| save.is(row.id()))
            && let Some(row) = T::of(&save.item)
        {
            rows.insert(0, row);
        }
    }
}

pub(super) fn tab(item: &HomeItem) -> Tab {
    match item {
        HomeItem::Album(_) => Tab::Albums,
        HomeItem::Artist(_) => Tab::Artists,
        HomeItem::Playlist(p) if podcast_playlist(&p.id.0) => Tab::Podcasts,
        HomeItem::Playlist(_) => Tab::Playlists,
        HomeItem::Track(_) => Tab::Songs,
    }
}

impl Saves {
    pub(crate) fn edit(&mut self, id: &str, title: Option<&str>) {
        let name = title.map(|name| Rename {
            at: Instant::now(),
            title: name.to_owned(),
            previous: String::new(),
        });
        self.edits.insert(bare_playlist_id(id).into(), name);
    }

    pub(crate) fn gone(&self, id: &str) -> bool {
        matches!(self.edits.get(bare_playlist_id(id)), Some(None))
    }

    /// A live playlist read showed this id as not owned.
    pub(crate) fn denied(&self, id: &str) -> bool {
        self.denied.contains(bare_playlist_id(id))
    }

    /// Play requests and player snapshots can both predate a confirmed edit.
    pub(crate) fn mend_source(&self, from: &mut PlayingFrom) {
        if let Some(Place::Playlist(id)) = &from.page
            && !self.keep(&id.0, &mut from.label, Instant::now())
        {
            *from = PlayingFrom::default();
        }
    }

    pub(crate) fn forget_creation(&mut self, id: &PlaylistId) {
        let bare = bare_playlist_id(&id.0);
        self.denied.remove(bare);
        self.changes.retain(|save| {
            !(save.is(bare) && matches!(&save.item, HomeItem::Playlist(p) if p.owned))
        });
    }

    /// Reads started before the service caught up include pages kept for Back.
    pub(crate) fn title(&self, id: &str, asked: Instant) -> Option<&str> {
        Some(&self.recent(id, asked)?.title)
    }

    fn recent(&self, id: &str, asked: Instant) -> Option<&Rename> {
        let edit = self.edits.get(bare_playlist_id(id))?.as_ref()?;
        (asked.saturating_duration_since(edit.at) < crate::playlists::marks::LATE).then_some(edit)
    }

    /// The one stale title we recognise during a confirmation is the one
    /// replaced by our last acknowledged rename to the name in the question.
    pub(crate) fn lags(&self, id: &str, shown: &str, read: &str) -> bool {
        self.recent(id, Instant::now())
            .is_some_and(|edit| edit.title == shown && edit.previous == read)
    }

    /// An older write or play history entry can still carry the original name.
    pub(crate) fn local_title(&self, id: &str) -> Option<&str> {
        Some(&self.edits.get(bare_playlist_id(id))?.as_ref()?.title)
    }

    /// Apply to every occurrence, keeping the picture and other metadata of that read.
    pub(crate) fn keep(&self, id: &str, name: &mut String, asked: Instant) -> bool {
        if let Some(title) = self.title(id, asked)
            && name.as_str() != title
        {
            title.clone_into(name);
        }
        !self.gone(id)
    }

    pub(crate) fn card(&self, item: &mut HomeItem, asked: Instant) -> bool {
        match item {
            HomeItem::Playlist(p) => self.keep(&p.id.0, &mut p.title, asked),
            _ => true,
        }
    }

    pub(crate) fn shelves(&self, shelves: &mut Vec<featherplay_ytm::HomeShelf>, asked: Instant) {
        shelves.retain_mut(|shelf| {
            shelf.items.retain_mut(|item| self.card(item, asked));
            !shelf.items.is_empty()
        });
    }

    pub(crate) fn suggestions(&self, rows: &mut Vec<featherplay_ytm::SuggestedResult>) {
        let now = Instant::now();
        rows.retain_mut(|r| self.card(&mut r.item, now));
    }

    fn renamed(&mut self, id: &PlaylistId, previous: &str, title: &str) {
        let edit = Rename {
            at: Instant::now(),
            title: title.into(),
            previous: previous.into(),
        };
        self.edits
            .insert(bare_playlist_id(&id.0).into(), Some(edit));
        if let Some(save) = self.changes.iter_mut().find(|save| save.is(&id.0))
            && let HomeItem::Playlist(list) = &mut save.item
        {
            title.clone_into(&mut list.title);
        }
    }

    /// Takes the place of what was done with it before, and has its ids.
    pub(super) fn note(
        &mut self,
        item: &HomeItem,
        channel: Option<String>,
        on: bool,
        at: Instant,
    ) -> &Save {
        if on
            && let HomeItem::Playlist(p) = item
            && p.owned
        {
            self.denied.remove(bare_playlist_id(&p.id.0));
        }
        let mut ids = vec![bare_playlist_id(data::card_id(item)).to_owned()];
        ids.extend(channel);
        let (old, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.changes)
            .into_iter()
            .partition(|save| ids.iter().any(|id| save.is(id)));
        self.changes = others;
        ids.extend(old.into_iter().flat_map(|save| save.ids));
        ids.sort_unstable();
        ids.dedup();
        let save = Save {
            item: item.clone(),
            ids,
            on,
            at,
            listed: None,
            rename: false,
            receipt: None,
        };
        self.changes.insert(0, save);
        &self.changes[0]
    }

    /// Whether the last that was done with it was to save it.
    pub(super) fn has(&self, item: &HomeItem) -> bool {
        let id = data::card_id(item);
        self.changes.iter().any(|save| save.on && save.is(id))
    }

    /// What was done with these, the oldest first.
    pub(super) fn of<'a>(&self, items: impl Iterator<Item = &'a HomeItem>) -> Vec<Save> {
        let ids: Vec<_> = items.map(data::card_id).collect();
        let these = self.changes.iter().rev();
        let these = these.filter(|save| ids.iter().any(|id| save.is(id)));
        these.cloned().collect()
    }

    /// What a list lacks that was asked for `then`. `whole` is all of it as the
    /// service has it.
    fn missing(&mut self, of: Tab, rows: &[HomeItem], then: Instant, whole: bool) -> Vec<Save> {
        let mut missing = Vec::new();
        if of == Tab::Playlists && !self.edits.is_empty() {
            for row in rows {
                if let HomeItem::Playlist(p) = row
                    && let Some(title) = self.title(&p.id.0, then).filter(|t| *t != p.title)
                {
                    // Keep the new read's picture, count and ownership, on disk too.
                    let mut fixed = p.clone();
                    title.clone_into(&mut fixed.title);
                    missing.push(Save {
                        item: HomeItem::Playlist(fixed),
                        ids: vec![bare_playlist_id(&p.id.0).to_owned()],
                        on: true,
                        at: then,
                        listed: None,
                        rename: true,
                        receipt: None,
                    });
                }
            }
        }
        for save in self.changes.iter_mut().rev().filter(|x| tab(&x.item) == of) {
            let there = rows.iter().any(|row| save.is(row.id()));
            if of == Tab::Playlists && matches!(self.edits.get(&save.ids[0]), Some(None)) {
                if there {
                    missing.push(save.clone());
                }
                continue;
            }
            let newest = match save.listed {
                None => there == save.on && then >= save.at,
                Some(at) => then >= at,
            };
            // The sidebar's combined list can already contain our own overlay.
            // Only a fresh source row can settle a pending receipt.
            if whole && newest && save.receipt.is_none() {
                (save.on, save.listed) = (there, Some(then));
            }
            if there != save.on && !save.known(then) {
                missing.push(save.clone());
            }
        }
        missing
    }

    /// The answer to a write was lost, and a list that was asked for `then` says
    /// whether it is there. Later answers are right.
    pub(super) fn decide(&mut self, id: &str, there: Option<bool>, then: Instant) {
        if let Some(save) = self.changes.iter_mut().find(|save| save.is(id)) {
            save.on = there.unwrap_or(save.on);
            save.listed = Some(then);
        }
    }

    /// Whether this is in the library, if a page that was asked for `then` can
    /// not know it yet.
    fn on(&self, id: &str, then: Instant) -> Option<bool> {
        let save = self.changes.iter().find(|save| save.is(id))?;
        (!save.known(then)).then_some(save.on)
    }

    /// A retained show card supplies a title even after the show leaves Podcasts.
    fn show_saved(&self, id: &str) -> bool {
        self.show_said(id).is_none_or(|(on, _)| on)
    }

    /// What the newest list of Podcasts or a change made here says of a show, and since when.
    fn show_said(&self, id: &str) -> Option<(bool, Instant)> {
        let list = self.podcasts.as_ref();
        if let Some(save) = self.changes.iter().find(|save| save.is(id))
            && (!save.on || list.is_none_or(|(then, _)| save.at >= *then))
        {
            return Some((save.on, save.at));
        }
        list.map(|(then, ids)| (ids.contains(id), *then))
    }

    /// Even a partial live answer can disprove a creation. As in the
    /// sidebar, the first row for an id wins across overlapping pages.
    fn ownership(&mut self, rows: &[HomeItem]) {
        let first = |id: &str| {
            rows.iter().find_map(|row| match row {
                HomeItem::Playlist(p) if confirmed::same(&p.id.0, id) => Some(p),
                _ => None,
            })
        };
        self.denied.retain(|id| !first(id).is_some_and(|p| p.owned));
        let denied = &mut self.denied;
        let edits = &self.edits;
        self.changes.retain(|save| {
            let HomeItem::Playlist(p) = &save.item else {
                return true;
            };
            if !p.owned {
                return true;
            }
            if first(&p.id.0).is_some_and(|row| !row.owned && !row.web_only) {
                let bare = bare_playlist_id(&p.id.0);
                if !matches!(edits.get(bare), Some(None)) {
                    denied.insert(bare.to_owned());
                }
                return !save.on;
            }
            true
        });
    }

    /// An answer for a list that the sidebar or the picker reads.
    pub(crate) fn mend_kind(
        &mut self,
        list: featherplay_store::LibraryList,
        items: &mut Vec<HomeItem>,
        then: Instant,
        whole: bool,
    ) {
        use featherplay_store::LibraryList as List;
        let of = match list {
            List::Albums => Tab::Albums,
            List::Artists => Tab::Artists,
            _ => Tab::Playlists,
        };
        if of == Tab::Playlists {
            self.ownership(items);
        }
        lay(&self.missing(of, items, then, whole), items);
    }
}

impl Browse {
    pub(crate) fn show_said(&self, id: &str) -> Option<(bool, Instant)> {
        self.saves.show_said(id)
    }

    /// An answer for the Library's page. Gives what it lacked, for the disk.
    pub(super) fn mend(&mut self, of: Tab, data: &mut Content, whole: bool) -> Vec<Save> {
        let (Some(then), Some(group)) = (self.asked, data.groups.first_mut()) else {
            return Vec::new();
        };
        let Rows::Cards(items) = &mut group.rows else {
            return Vec::new();
        };
        if of == Tab::Playlists && !data.preview {
            self.saves.ownership(items);
        }
        if of == Tab::Podcasts
            && whole
            && self
                .saves
                .podcasts
                .as_ref()
                .is_none_or(|(last, _)| then >= *last)
        {
            let ids = items
                .iter()
                .map(|item| data::card_id(item).to_owned())
                .collect();
            self.saves.podcasts = Some((then, ids));
        }
        let missing = self.saves.missing(of, items, then, whole);
        lay(&missing, items);
        missing
    }

    /// An answer for the page of one thing, or that page as it was kept.
    pub(super) fn settle(&self, data: &mut Content) {
        let now = |id: &str, on: &mut bool| {
            if let Some(now) = self.asked.and_then(|then| self.saves.on(id, then)) {
                *on = now;
            }
        };
        match &mut data.toggle {
            Some(Toggle::Artist(id, on)) => {
                if let Some(&(next, busy)) = self.subscriptions.get(id) {
                    *on = next;
                    data.saving = busy;
                }
                if !data.saving {
                    now(&id.0, on);
                }
            }
            Some(Toggle::Album(list, on)) => {
                data.saving = self.saving.contains(list);
                if let Some(album) = &data.album {
                    now(&album.id.0, on);
                }
            }
            None => {}
        }
        if let Some(Rows::Playlist(p)) = data.groups.first_mut().map(|g| &mut g.rows)
            && let Some(on) = &mut p.saved
        {
            if data.podcast {
                data.saving = self.saving.contains(&p.summary.id);
            }
            if p.from_show_card {
                *on = self.saves.show_saved(&p.summary.id.0);
            } else {
                now(&p.summary.id.0, on);
            }
        }
        self.saves
            .content(data, self.asked.unwrap_or_else(Instant::now));
    }

    pub(crate) fn renamed(&mut self, id: &PlaylistId, previous: &str, title: &str) {
        self.saves.renamed(id, previous, title);
        self.playlists_changed();
    }

    pub(super) fn playlists_changed(&mut self) {
        let now = Instant::now();
        self.saves.content(&mut self.content, now);
        for (_, rows) in &mut self.kept {
            self.saves.cards(rows, now);
        }
        for (_, data) in self.search_tabs.iter_mut().chain(self.ahead.search_tabs()) {
            self.saves.content(data, now);
        }
        self.reorder();
    }
}

impl Saves {
    fn cards(&self, rows: &mut Rows, asked: Instant) {
        if let Rows::Cards(items) = rows {
            items.retain_mut(|item| self.card(item, asked));
        }
    }

    fn content(&self, data: &mut Content, asked: Instant) {
        if self.edits.is_empty() {
            return;
        }
        data.top.take_if(|item| !self.card(item, asked));
        for group in &mut data.groups {
            self.cards(&mut group.rows, asked);
            if let Rows::Playlist(p) = &mut group.rows
                && let Some(title) = self.title(&p.summary.id.0, asked)
            {
                title.clone_into(&mut p.summary.title);
                title.clone_into(&mut data.title);
            }
        }
    }
}

/// The account has done this. Every list here has it from now on.
pub(crate) fn changed(s: &mut State, item: &HomeItem, channel: Option<String>, on: bool) {
    all_changed(s, vec![(item.clone(), channel)], on);
    if matches!(item, HomeItem::Playlist(p) if !p.owned) {
        cache::amend(s, &s.source(), std::iter::once(item));
    }
}

/// The same for several at once, in the order in which they were done.
pub(super) fn all_changed(s: &mut State, items: Vec<(HomeItem, Option<String>)>, on: bool) {
    let open = s.library() == Page::Library;
    let b = &mut s.browse;
    let now = Instant::now();
    let mut of = Vec::new();
    let items = items.into_iter().map(|(item, channel)| {
        if tab(&item) == Tab::Podcasts {
            b.show_changed(&item, open);
        }
        of.push(tab(&item));
        let ids = b.saves.note(&item, channel, on, now).ids.clone();
        (item, ids)
    });
    let items: Vec<_> = items.collect();
    let own = [b.tab];
    let tabs = if b.content.all {
        &Tab::SHELVES[..]
    } else {
        &own
    };
    let here = open.then_some(&mut b.content.groups);
    let here = here.into_iter().flatten().zip(tabs);
    let here = here.map(|(group, tab)| (*tab, &mut group.rows));
    let kept = b.kept.iter_mut().map(|(tab, rows)| (*tab, rows));
    for (tab, rows) in here.chain(kept) {
        if let Rows::Cards(items) = rows
            && of.contains(&tab)
        {
            lay(&b.saves.missing(tab, items, now, false), items);
        }
    }
    if open {
        b.reorder();
    }
    if of.contains(&Tab::Podcasts) {
        podcasts::known(s);
    }
    if (of.contains(&Tab::Playlists) || of.contains(&Tab::Podcasts))
        && let Some((cache, key)) = crate::home::storage(s, &s.source())
    {
        s.browse.saves.record(
            cache,
            key,
            items.iter().map(|(item, _)| item),
            std::time::SystemTime::now(),
        );
    }
    crate::home::changed(s, &items, on);
    view::put_back(s);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn up_next_and_the_page_accept_the_same_later_rename() {
        let mut saves = Saves::default();
        let now = Instant::now();
        let at = now - crate::playlists::marks::LATE - Duration::from_secs(1);
        saves.edits.insert(
            "PL1".into(),
            Some(Rename {
                at,
                title: "Here".into(),
                previous: "Before".into(),
            }),
        );
        assert!(!saves.lags("PL1", "Here", "Before"));
        let mut page = "On my phone".to_owned();
        assert!(saves.keep("PL1", &mut page, now));
        assert_eq!(page, "On my phone");
        let mut from = PlayingFrom::on_page(&page, Place::Playlist(PlaylistId("VLPL1".into())));
        saves.mend_source(&mut from);
        assert_eq!(from.label, page);
    }

    #[test]
    fn ownership_denials_stay_bounded_to_local_creations_and_keep_first_row_and_web_only_rules() {
        let row = |id: &str, owned: bool, web_only: bool| {
            HomeItem::Playlist(PlaylistSummary {
                id: PlaylistId(id.into()),
                title: id.into(),
                author: None,
                count: None,
                views: None,
                avatar: None,
                thumbnail: None,
                owned,
                web_only,
            })
        };

        // Repeated unowned reads with no local creations must not accumulate denied ids.
        let mut saves = Saves::default();
        for i in 0..1_000 {
            saves.ownership(&[row(&format!("PLother{i}"), false, false)]);
        }
        saves.ownership(&[]);
        assert!(
            saves.denied.is_empty(),
            "left {} denied ids",
            saves.denied.len()
        );

        // First-row and web-only rules on an active local creation.
        let now = Instant::now();
        saves.note(&row("PLmine", true, false), None, true, now);
        // First row owned beats a trailing unowned row.
        saves.ownership(&[row("PLmine", true, false), row("PLmine", false, false)]);
        assert!(!saves.denied("PLmine"));
        // First row web_only unowned does not deny, even before a non-web unowned row.
        saves.ownership(&[row("PLmine", false, true), row("PLmine", false, false)]);
        assert!(!saves.denied("PLmine"));
        // First row non-web unowned denies the creation, even before an owned row.
        saves.ownership(&[row("PLmine", false, false), row("PLmine", true, false)]);
        assert!(saves.denied("PLmine"));
        // A later owned first row clears the denial; forgetting a creation clears it too.
        saves.ownership(&[row("PLmine", true, false)]);
        assert!(!saves.denied("PLmine"));
        saves.note(&row("PLmine", true, false), None, true, now);
        saves.ownership(&[row("PLmine", false, false)]);
        assert!(saves.denied("PLmine"));
        saves.forget_creation(&PlaylistId("PLmine".into()));
        assert!(!saves.denied("PLmine"));
        assert!(saves.denied.is_empty());
    }

    fn artist(id: &str) -> HomeItem {
        HomeItem::Artist(ArtistSummary {
            id: ArtistId(id.into()),
            name: id.into(),
            thumbnail: None,
        })
    }

    /// A list that lags has the change in it, by either id. From the first that
    /// has it by itself on, the lists are right, whatever they say.
    #[test]
    fn a_list_from_before_the_change_does_not_bring_it_back() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let shown = |saves: &mut Saves, ids: &[&str], then: u64, whole: bool| {
            let mut items: Vec<_> = ids.iter().map(|id| artist(id)).collect();
            lay(
                &saves.missing(Tab::Artists, &items, at(then), whole),
                &mut items,
            );
            let ids = items.iter().map(|item| data::card_id(item).to_owned());
            ids.collect::<Vec<_>>()
        };
        for on in [true, false] {
            let mut saves = Saves::default();
            saves.note(&artist("page"), Some("channel".into()), on, at(10));
            let has: &[&str] = &["channel", "other"];
            let (old, new) = if on {
                (&has[1..], has)
            } else {
                (has, &has[1..])
            };
            let mended: &[&str] = if on { &["page", "other"] } else { &["other"] };
            assert_eq!(shown(&mut saves, old, 5, true), mended);
            assert_eq!(shown(&mut saves, old, 11, true), mended, "it lags");
            // Neither one from before nor half of one says that it is there.
            assert_eq!(shown(&mut saves, new, 6, true), new);
            assert_eq!(shown(&mut saves, new, 12, false), new);
            assert_eq!(shown(&mut saves, old, 13, true), mended);
            assert_eq!(saves.on("channel", at(20)), Some(on));
            assert_eq!(shown(&mut saves, new, 14, true), new);
            assert_eq!(saves.on("channel", at(13)), Some(on), "its page is late");
            assert_eq!(saves.on("channel", at(15)), None, "its page knows");
            assert_eq!(shown(&mut saves, old, 12, true), mended, "it is late");
            assert_eq!(shown(&mut saves, old, 15, true), old, "changed elsewhere");
            // Everything from before that follows, and nothing late undoes it.
            assert_eq!(saves.on("channel", at(13)), Some(!on));
            let undone: &[&str] = if on { &["other"] } else { &["page", "other"] };
            assert_eq!(shown(&mut saves, new, 14, true), undone);
            assert_eq!(saves.on("channel", at(13)), Some(!on));
        }
        // Done and undone, once from a page that goes by the channel's id.
        let channel = || Some("channel".to_owned());
        for (first, then) in [("page", "channel"), ("channel", "page")] {
            for on in [true, false] {
                let mut saves = Saves::default();
                saves.note(&artist(first), channel(), !on, at(5));
                saves.note(&artist(then), channel(), on, at(10));
                let card: &[&str] = if on { &[then] } else { &[] };
                assert_eq!(shown(&mut saves, &[], 6, true), card);
                let page: &[&str] = if on { &["page"] } else { &[] };
                assert_eq!(shown(&mut saves, &["page"], 11, true), page);
                // It has been listed by now, and what a phone does later is right.
                assert!(shown(&mut saves, &[], 12, true).is_empty());
                assert_eq!(shown(&mut saves, &["channel"], 13, true), ["channel"]);
            }
        }
    }

    /// The fixtures take every write and never list it, as a service that lags.
    #[cfg(feature = "probe")]
    #[test]
    fn an_album_that_is_taken_out_stays_out_of_every_list() {
        use crate::browse::{
            perf_ready,
            tests::{opened, wait_for},
        };
        use rune::tooling::HeadlessScopeGuard;

        let _scope = HeadlessScopeGuard::enter();
        let mut rt = opened("albums");
        let all = |s: &State| s.browse.cards_here().len();
        let whole = all(&rt.state);
        let album = match &rt.state.browse.content.groups[0].rows {
            Rows::Cards(items) => match &items[1] {
                HomeItem::Album(album) => album.clone(),
                _ => panic!("not an album"),
            },
            _ => panic!("not cards"),
        };
        assert!(!album.artists.is_empty() && album.year.is_some());
        let page = Detail::Album(album.id.clone());
        rt.update(|s, _| super::super::open(s, page));
        wait_for(&mut rt, "the album", |rt| rt.find("browse-save").is_some());
        let saved = |s: &State| match &s.browse.content.toggle {
            Some(Toggle::Album(_, on)) => *on,
            _ => panic!("no album"),
        };
        for on in [true, false] {
            if on {
                rt.click("browse-save");
            } else {
                rt.update(|s, _| {
                    let page = s.browse.generation;
                    view::toggle_saved(s, page);
                    assert!(s.browse.content.saving);
                    // Pressed again on its page read anew, with the write under way.
                    s.browse.content.saving = false;
                    view::toggle_saved(s, page);
                    assert!(!s.browse.content.saving, "a second write");
                });
            }
            wait_for(&mut rt, "the write", |rt| rt.state.browse.saving.is_empty());
            assert_eq!(saved(&rt.state), on);
            // Its card says as much as one that the service lists.
            let card = HomeItem::Album(album.clone());
            assert!(rt.state.browse.saves.changes[0].item == card);
            assert_eq!(rt.state.home.sidebar_albums().contains(&album.id.0), on);
            // Its page does not know it either, and the next press goes on from it.
            let read = |rt: &mut rune::Runtime<State>| {
                rt.update(|s, _| super::super::refresh(s));
                wait_for(rt, "the page", |rt| perf_ready(&rt.state) == Ok(true));
                rt.frame(0.25);
                saved(&rt.state)
            };
            assert_eq!(read(&mut rt), on);
            // Once a list has had it, the page is right. It says no here.
            rt.state.browse.saves.changes[0].listed = Some(Instant::now());
            assert!(!read(&mut rt));
            rt.state.browse.saves.changes[0].listed = None;
            assert_eq!(read(&mut rt), on);
            if on {
                // The Library has it, and then no longer: a phone took it out.
                rt.update(|s, _| s.back());
                wait_for(&mut rt, "albums", |rt| perf_ready(&rt.state) == Ok(true));
                let saves = &mut rt.state.browse.saves;
                assert!(saves.changes[0].listed.is_some());
                saves.missing(Tab::Albums, &[], Instant::now(), true);
                rt.update(|s, _| s.forward());
                rt.frame(0.25);
                assert!(!saved(&rt.state), "the page was kept as it was");
                rt.click("browse-save");
                wait_for(&mut rt, "the write", |rt| rt.state.browse.saving.is_empty());
                assert!(saved(&rt.state), "it was taken out once more");
            }
        }
        rt.update(|s, _| s.back());
        let here = |rt: &rune::Runtime<State>| {
            let shown = rt.state.browse.cards_here().contains(&*album.id.0);
            shown || rt.state.home.sidebar_albums().contains(&album.id.0)
        };
        assert!(!here(&rt), "it was still there at first");
        wait_for(&mut rt, "albums", |rt| perf_ready(&rt.state) == Ok(true));
        assert!(!here(&rt), "an older list brought it back");
        assert_eq!(all(&rt.state), whole - 1);

        // A playlist's page is read again by itself once it is saved.
        let lists = rt.state.transport.catalog.fixtures().unwrap();
        let lists = lists.library_playlists().unwrap();
        let id = lists.into_iter().find(|p| !p.owned).unwrap().id;
        let page = Detail::Playlist(id.clone());
        rt.update(|s, _| super::super::open(s, page));
        for on in [true, false] {
            wait_for(&mut rt, "the list", |rt| {
                perf_ready(&rt.state) == Ok(true) && rt.find("browse-save").is_some()
            });
            rt.click("browse-save");
            wait_for(&mut rt, "the write", |rt| {
                rt.state.browse.saves.on(&id.0, Instant::now()) == Some(on)
            });
            rt.frame(0.25);
        }
    }
}
