//! A save can reach the playlist's own page well before any Library list.
//! Carry only those acknowledgements across starts, on the same login.
use super::*;
use featherplay_store::{LibraryCache, LibraryList};
use featherplay_ytm::convert::{saved_playlist_id, shaped_playlist};
use std::time::{Duration, SystemTime};

const LIMIT: usize = 32;
const RECHECK: Duration = Duration::from_secs(60 * 60);
// Even the playlist's own page can still say off just after Save.
const SETTLING: Duration = Duration::from_secs(60);
const FILE: LibraryList = LibraryList::ConfirmedPlaylists;

pub(crate) type Saved = Vec<(SystemTime, PlaylistSummary)>;

#[derive(Clone)]
pub(super) struct Receipt {
    saved: SystemTime,
    checked: bool,
}

pub(super) fn same(a: &str, b: &str) -> bool {
    let id = saved_playlist_id(a);
    id.starts_with("PL") && id == saved_playlist_id(b)
}

fn eligible(p: &PlaylistSummary) -> bool {
    let id = bare_playlist_id(&p.id.0);
    !p.owned && id.starts_with("PL") && shaped_playlist(id) && !p.title.trim().is_empty()
}

pub(crate) fn load(cache: &LibraryCache, key: &str) -> Saved {
    let mut rows = cache.load::<Saved>(key, FILE).unwrap_or_default();
    rows.retain(|(_, p)| eligible(p));
    rows.truncate(LIMIT);
    rows
}

/// Apply just this change, even if the startup read is still in flight.
fn update(cache: LibraryCache, key: String, remove: HashSet<String>, mut add: Saved) {
    task::write_in_order(move || {
        let changed = |rows: &mut Saved| {
            let before = rows.len();
            rows.retain(|(_, p)| !remove.contains(saved_playlist_id(&p.id.0)));
            if add.is_empty() && before == rows.len() {
                return false;
            }
            add.append(rows);
            add.truncate(LIMIT);
            *rows = add;
            true
        };
        if let Err(e) = cache.update(&key, FILE, changed) {
            log::warn!("saving playlist confirmations: {}", e.kind());
        }
    });
}

impl Saves {
    pub(in crate::browse) fn record<'a>(
        &mut self,
        cache: LibraryCache,
        key: String,
        items: impl Iterator<Item = &'a HomeItem>,
        now: SystemTime,
    ) {
        let remove: HashSet<_> = items
            .filter_map(|item| {
                let HomeItem::Playlist(p) = item else {
                    return None;
                };
                let id = saved_playlist_id(&p.id.0);
                (!p.owned && id.starts_with("PL")).then(|| id.to_owned())
            })
            .collect();
        if remove.is_empty() {
            return;
        }
        let mut add = Vec::new();
        for save in &mut self.changes {
            if let HomeItem::Playlist(p) = &save.item
                && save.on
                && eligible(p)
                && remove.contains(saved_playlist_id(&p.id.0))
            {
                save.receipt = Some(Receipt {
                    saved: now,
                    checked: false,
                });
                add.push((now, p.clone()));
                if add.len() == LIMIT {
                    break;
                }
            }
        }
        self.limit_receipts();
        update(cache, key, remove, add);
    }

    /// The sidebar and the first Library visit can both reach disk first.
    /// A newer action here, including a removal, always wins over either read.
    pub(crate) fn restore(&mut self, saved: Saved, before: Instant) {
        for (when, p) in saved {
            if self.changes.iter().any(|save| save.is(&p.id.0)) || self.gone(&p.id.0) {
                continue;
            }
            self.changes.push(Save {
                ids: vec![bare_playlist_id(&p.id.0).into()],
                item: HomeItem::Playlist(p),
                on: true,
                at: before,
                listed: None,
                rename: false,
                receipt: Some(Receipt {
                    saved: when,
                    checked: false,
                }),
            });
        }
        self.limit_receipts();
    }

    fn limit_receipts(&mut self) {
        for save in self
            .changes
            .iter_mut()
            .filter(|save| save.receipt.is_some())
            .skip(LIMIT)
        {
            save.receipt = None;
        }
    }

    pub(crate) fn playlist_changes(
        &self,
        then: Instant,
    ) -> impl Iterator<Item = (&HomeItem, &[String], bool)> {
        self.changes
            .iter()
            .rev()
            .filter(move |save| {
                save.receipt.is_some()
                    || !save.on && !save.known(then) && matches!(&save.item, HomeItem::Playlist(_))
            })
            .map(|save| (&save.item, save.ids.as_slice(), save.on))
    }

    #[cfg(test)]
    fn awaiting(&self) -> impl Iterator<Item = &Save> {
        self.changes.iter().filter(|save| save.receipt.is_some())
    }

    /// Only complete, unamended answers count. A stale list may contain our
    /// previous save, or omit one that was made while it was being read.
    fn listed<'a>(
        &mut self,
        ids: impl Iterator<Item = &'a str> + Clone,
        then: Instant,
    ) -> HashSet<String> {
        let mut listed = HashSet::new();
        for save in &mut self.changes {
            if save.receipt.is_some() && save.at <= then && ids.clone().any(|id| save.is(id)) {
                save.receipt = None;
                save.listed = Some(then);
                listed.insert(saved_playlist_id(data::card_id(&save.item)).to_owned());
            }
        }
        listed
    }

    fn due(&mut self, then: Instant, now: SystemTime) -> Vec<PlaylistId> {
        let mut ids = Vec::new();
        for save in &mut self.changes {
            if let Some(receipt) = &mut save.receipt
                && !receipt.checked
                && then >= save.at
                && now
                    .duration_since(receipt.saved)
                    .is_ok_and(|age| age >= RECHECK)
                && let HomeItem::Playlist(p) = &save.item
            {
                receipt.checked = true;
                ids.push(p.id.clone());
            }
        }
        ids
    }

    fn disproved(&self, id: &PlaylistId, then: Instant) -> Option<HomeItem> {
        let asked = SystemTime::now().checked_sub(then.elapsed())?;
        let save = self.changes.iter().find(|save| save.is(&id.0))?;
        let age = match (&save.receipt, &save.item) {
            (Some(receipt), _) => asked.duration_since(receipt.saved).ok()?,
            // A login that isn't kept has no receipts, and only so many are kept.
            (None, HomeItem::Playlist(p)) if save.on && save.listed.is_none() && eligible(p) => {
                then.checked_duration_since(save.at)?
            }
            _ => return None,
        };
        (save.at <= then && age >= SETTLING).then(|| save.item.clone())
    }
}

/// The original rows, before the sidebar has had a chance to fill in missing cards.
pub(crate) fn listed<'a>(s: &mut State, ids: impl Iterator<Item = &'a str> + Clone, then: Instant) {
    let listed = s.browse.saves.listed(ids, then);
    if !listed.is_empty()
        && let Some((cache, key)) = crate::home::storage(s, &s.source())
    {
        update(cache, key, listed, Vec::new());
    }
}

pub(crate) fn grid(s: &mut State, web: &featherplay_ytm::api::WebLists, then: Instant) {
    if web.complete {
        let ids = web
            .playlists
            .iter()
            .chain(&web.shows)
            .map(|p| p.id.0.as_str());
        listed(s, ids, then);
    }
}

/// Only a newer, explicit negative answer can undo an acknowledged save.
fn page(s: &mut State, id: &PlaylistId, then: Instant, saved: Option<bool>) {
    if saved == Some(false)
        && let Some(item) = s.browse.saves.disproved(id, then)
    {
        changed(s, &item, None, false);
    }
}

pub(in crate::browse) fn received(s: &mut State, library: Page, reply: &Update) {
    let b = &s.browse;
    let Some(then) = b.asked else { return };
    if let Update::Part(PlaylistPart::First(p)) = reply {
        // A playlist saved elsewhere may only be listed on its own page.
        // Never learn it again from a read that predates a local removal.
        let card = &p.summary;
        if p.saved == Some(true)
            && s.signed_in
            && !p.editable
            && eligible(card)
            && !b.saved_shows.contains(&card.id.0)
            && s.home.known(bare_playlist_id(&card.id.0)).is_none()
            && b.saves.on(&card.id.0, then).is_none()
            && !b.saves.gone(&card.id.0)
        {
            changed(s, &HomeItem::Playlist(card.clone()), None, true);
        } else {
            page(s, &card.id, then, p.saved);
        }
        return;
    }
    let (tab, data) = match reply {
        Update::Loaded(data) if library == Page::Library => (b.tab, data),
        Update::Shelf(i, data) if library == Page::Library && b.content.all => {
            (Tab::SHELVES[*i], data)
        }
        _ => return,
    };
    if !matches!(tab, Tab::Playlists | Tab::Podcasts)
        || data.preview
        || data.partial
        || b.web.pending(tab)
        || !b.saves.changes.iter().any(|save| save.receipt.is_some())
    {
        return;
    }
    let Some(Rows::Cards(items)) = data.groups.first().map(|g| &g.rows) else {
        return;
    };
    listed(s, items.iter().map(data::card_id), then);
    let source = s.source();
    if tab != Tab::Playlists || !matches!(&*source, Source::Live(_)) {
        return;
    }
    // A listener can have removed it elsewhere before any list caught up.
    // Ask once per session on an ordinary refresh, with no timer or retry.
    for id in s.browse.saves.due(then, SystemTime::now()) {
        let target = id.clone();
        crate::menus::request(
            s,
            source.clone(),
            move |source| async move {
                let Source::Live(api) = &*source else {
                    return Err(ApiError::SignInRequired);
                };
                api.playlist_saved(&target).await
            },
            move |s, result| {
                if let Ok(saved) = result {
                    page(s, &id, then, saved);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::tests::saved_card;

    const LIST: &str = "PLSoundings123";
    const BROWSE: &str = "VLPLSoundings123";
    const SHOW: &str = "MPSPPLSoundings123";

    #[test]
    fn only_a_later_read_can_settle_a_save_and_a_failed_check_waits_for_next_start() {
        let then = Instant::now();
        let before = then - Duration::from_secs(1);
        let saved = SystemTime::now();
        let mut changes = Saves::default();
        changes.restore(vec![(saved, saved_card(LIST))], then);
        let card = HomeItem::Playlist(saved_card(BROWSE));
        let id = PlaylistId(BROWSE.into());
        assert!(
            changes
                .listed([BROWSE, SHOW].into_iter(), before)
                .is_empty()
        );
        assert!(changes.disproved(&id, before).is_none());
        assert!(
            changes
                .due(then, saved + RECHECK - Duration::from_secs(1))
                .is_empty()
        );
        assert!(changes.due(before, saved + RECHECK).is_empty());
        assert_eq!(
            changes.due(then, saved + RECHECK),
            [PlaylistId(LIST.into())]
        );
        // A failed or inconclusive request leaves the item, with no second request.
        assert!(changes.due(then, saved + RECHECK * 2).is_empty());
        assert_eq!(changes.awaiting().count(), 1);
        changes.note(&card, None, false, then);
        changes.restore(vec![(saved, saved_card(LIST))], before);
        assert!(changes.awaiting().next().is_none());
        let mut rows = vec![card];
        changes.mend_kind(LibraryList::Playlists, &mut rows, before, false);
        assert!(rows.is_empty(), "a late disk result undid the removal");
    }

    #[cfg(feature = "probe")]
    #[tokio::test]
    async fn confirmations_are_bounded_and_belong_only_to_the_login_that_saved_them() {
        let home = std::env::var_os("FEATHERPLAY_HOME").unwrap();
        let dir = tempfile::TempDir::new_in(home).unwrap();
        let paths = featherplay_store::Paths::from_home(dir.path());
        let cache = LibraryCache::new(&paths);
        let key = "0/123";
        let other = "0/456";
        cache
            .save(key, LibraryList::Playlists, &vec![saved_card(LIST)])
            .unwrap();
        assert!(load(&cache, key).is_empty(), "old disk format");
        let mut saves = Saves::default();
        let mut cards: Vec<_> = (0..=LIMIT)
            .map(|n| HomeItem::Playlist(saved_card(&format!("PLSoundings{n:03}"))))
            .collect();
        let mut owned = saved_card("PLMyFirstCollection");
        owned.owned = true;
        cards.extend([
            HomeItem::Playlist(owned),
            HomeItem::Playlist(saved_card(SHOW)),
        ]);
        let now = Instant::now();
        for card in &cards {
            saves.note(card, None, true, now);
        }
        saves.record(cache.clone(), key.into(), cards.iter(), SystemTime::now());
        assert_eq!(saves.awaiting().count(), LIMIT);
        assert!(task::writes_done(Duration::from_secs(3)).await);
        assert!(load(&cache, other).is_empty());
        let rows = load(&cache, key);
        assert_eq!(rows.len(), LIMIT);
        assert_eq!(rows[0].1.id.0, data::card_id(&cards[LIMIT]));
        assert!(rows.iter().all(|(_, p)| eligible(p)));
        let id = rows[0].1.id.0.clone();
        let removed = HomeItem::Playlist(saved_card(&format!("MPSP{id}")));
        saves.note(&removed, None, false, Instant::now());
        saves.record(
            cache.clone(),
            key.into(),
            [&removed].into_iter(),
            SystemTime::now(),
        );
        assert!(task::writes_done(Duration::from_secs(3)).await);
        assert_eq!(load(&cache, key).len(), LIMIT - 1);
        assert!(!load(&cache, key).iter().any(|(_, p)| p.id.0 == id));
        cache.revoke();
        let next = LibraryCache::new(&paths);
        next.forget_fetched().unwrap();
        saves.record(cache, key.into(), cards.iter(), SystemTime::now());
        assert!(task::writes_done(Duration::from_secs(3)).await);
        assert!(
            load(&next, key).is_empty(),
            "revoked writer restored a save"
        );
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_confirmed_save_appears_once_in_all_and_the_sidebar_until_the_service_catches_up() {
        let mut s = crate::probe::start("library", true).unwrap();
        s.browse.task = Some(s.transport.runtime.spawn(std::future::pending()));
        let asked = Instant::now();
        s.browse.asked = Some(asked);
        let send = |s: &mut State, i, rows, partial| {
            let mut answer = Content::single(rows);
            answer.partial = partial;
            let (generation, source) = (s.browse.generation, s.source());
            receive(s, generation, source, Update::Shelf(i, answer));
        };
        s.browse.content = s.browse.shelves();
        s.browse
            .saves
            .restore(vec![(SystemTime::now(), saved_card(LIST))], asked);
        send(&mut s, 0, data::playlists(vec![]), false);
        assert!(s.home.known(LIST).is_some());
        assert_eq!(s.browse.content.groups[0].rows.len(), 1);
        send(&mut s, 0, data::playlists(vec![saved_card(BROWSE)]), true);
        assert_eq!(s.browse.saves.awaiting().count(), 1, "partial answer");
        send(&mut s, 0, data::playlists(vec![saved_card(BROWSE)]), false);
        assert_eq!(s.browse.content.groups[0].rows.len(), 1);
        assert!(s.browse.saves.awaiting().next().is_none());
        send(&mut s, 0, data::playlists(vec![]), false);
        assert_eq!(s.browse.content.groups[0].rows.len(), 0);
        assert!(s.home.known(LIST).is_none());
        for order in [[0, 3], [3, 0]] {
            s.browse.saves = Saves::default();
            s.browse
                .saves
                .restore(vec![(SystemTime::now(), saved_card(LIST))], asked);
            s.browse.content = s.browse.shelves();
            s.browse.saved_shows = Default::default();
            for index in order {
                if index == 0 {
                    send(&mut s, 0, data::playlists(vec![]), false);
                } else {
                    send(&mut s, 3, data::podcasts(vec![saved_card(SHOW)]), false);
                }
            }
            assert_eq!(s.browse.content.groups[0].rows.len(), 0);
            assert_eq!(s.browse.content.groups[3].rows.len(), 1);
            assert!(s.home.known(LIST).is_none());
            assert!(s.browse.saves.awaiting().next().is_none());
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn opening_a_save_made_elsewhere_teaches_the_library_but_cannot_reverse_a_removal() {
        let mut s = crate::probe::start("library", true).unwrap();
        let card = saved_card(LIST);
        let asked = Instant::now();
        let source = s.source();
        let Source::Fixtures(fixture) = &*source else {
            unreachable!()
        };
        let mut list = fixture.playlist(&card.id).unwrap();
        list.summary = card.clone();
        list.editable = false;
        let mut answer = |s: &mut State, saved| {
            list.saved = saved;
            let update = Update::Part(PlaylistPart::First(Box::new(list.clone())));
            received(s, Page::Library, &update);
        };
        s.browse.asked = Some(asked);
        s.browse.content = s.browse.shelves();
        let item = HomeItem::Playlist(card.clone());
        answer(&mut s, None);
        assert!(s.home.known(LIST).is_none());
        answer(&mut s, Some(true));
        answer(&mut s, Some(true));
        assert!(s.home.known(LIST).is_some());
        assert_eq!(s.browse.content.groups[0].rows.len(), 1);
        changed(&mut s, &item, None, false);
        answer(&mut s, Some(true));
        assert!(s.home.known(LIST).is_none());
        assert_eq!(s.browse.content.groups[0].rows.len(), 0);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_later_negative_header_retires_the_save_from_the_page_and_sidebar_together() {
        let mut s = crate::probe::start("library", true).unwrap();
        // A request sent immediately after Save can still say off, even if
        // its answer reaches this window much later.
        let at = Instant::now() - Duration::from_secs(120);
        let saved = SystemTime::now() - Duration::from_secs(120);
        let list = saved_card(LIST);
        s.browse.saves.restore(vec![(saved, list.clone())], at);
        s.browse.content = s.browse.shelves();
        s.browse.content.groups[0].rows = data::playlists(vec![list.clone()]);
        s.home
            .playlist_cards(&[HomeItem::Playlist(list)], true, Some(Instant::now()));
        let id = PlaylistId(BROWSE.into());
        page(&mut s, &id, at - Duration::from_secs(1), Some(false));
        page(&mut s, &id, at + Duration::from_millis(290), Some(false));
        page(&mut s, &id, at + Duration::from_secs(59), Some(false));
        let later = Instant::now();
        page(&mut s, &id, later, None);
        page(&mut s, &id, later, Some(true));
        assert!(s.home.known(LIST).is_some());
        assert_eq!(s.browse.content.groups[0].rows.len(), 1);
        page(&mut s, &id, later, Some(false));
        assert!(s.home.known(LIST).is_none());
        assert_eq!(s.browse.content.groups[0].rows.len(), 0);
        assert!(s.browse.saves.awaiting().next().is_none());
    }

    #[test]
    fn a_save_without_a_receipt_can_be_disproved_too() {
        let mut saves = Saves::default();
        let id = PlaylistId(BROWSE.into());
        let card = HomeItem::Playlist(saved_card(LIST));
        let later = Instant::now();
        let at = later - Duration::from_secs(120);
        saves.note(&card, None, true, at);
        assert!(saves.disproved(&id, at + Duration::from_secs(59)).is_none());
        assert!(saves.disproved(&id, later).is_some());
        saves.note(&card, None, false, at);
        assert!(saves.disproved(&id, later).is_none());
    }
}
