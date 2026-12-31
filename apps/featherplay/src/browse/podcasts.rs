//! A show requests one shelf at a time. A retry keeps both the rows and their cursor.
use super::*;
use featherplay_controller::controller::Action as ControllerAction;
use featherplay_core::model::TrackId;
use featherplay_core::player::ShowNeed;
use featherplay_core::queue::EntryId as QueueEntry;
use std::time::Duration;

/// Show membership belongs to the identity, not to the most recent page.
/// Removing a show does not turn its backing list into a music playlist.
#[derive(Clone, Default)]
pub(crate) struct Shows(Arc<HashMap<String, Arc<featherplay_ytm::PlaylistSummary>>>);

impl Shows {
    pub(crate) fn contains(&self, id: &str) -> bool {
        self.card(id).is_some()
    }

    /// Shortcuts and History can supply just the id after a restart.
    pub(crate) fn card(&self, id: &str) -> Option<&Arc<featherplay_ytm::PlaylistSummary>> {
        self.0.get(featherplay_ytm::convert::saved_playlist_id(id))
    }

    /// Whether the account's shows are known at all. Without any, they may just not be read.
    pub(crate) fn known(&self) -> bool {
        !self.0.is_empty()
    }

    fn learn(&mut self, card: &featherplay_ytm::PlaylistSummary) {
        if let Some(bare) = card.id.0.strip_prefix("MPSP")
            && self.0.get(bare).map(Arc::as_ref) != Some(card)
        {
            Arc::make_mut(&mut self.0).insert(bare.into(), Arc::new(card.clone()));
        }
    }

    pub(crate) fn from_disk(permit: &featherplay_store::LibraryCache, key: &str) -> Self {
        let mut shows = Self::default();
        if let Some(cards) = permit.load::<Vec<featherplay_ytm::PlaylistSummary>>(
            key,
            featherplay_store::LibraryList::Podcasts,
        ) {
            for card in cards {
                shows.learn(&card);
            }
        }
        shows
    }
}

impl Browse {
    pub(super) fn playlist_detail(&self, id: &PlaylistId) -> Detail {
        if let Some(card) = self.saved_shows.card(&id.0) {
            Detail::SavedShow(card.id.clone(), card.clone())
        } else {
            Detail::Playlist(id.clone())
        }
    }

    /// Whether the account has this show by the cards that were kept of them, which are all
    /// there is before Podcasts was read.
    pub(crate) fn show_known(&self, id: &str) -> Option<bool> {
        let shows = &self.saved_shows;
        let there = shows.contains(id).then_some(true);
        there.or_else(|| shows.known().then_some(false))
    }

    pub(crate) fn restore_shows(&mut self, shows: Shows, open: bool) {
        if self.saved_shows.0.is_empty() {
            self.saved_shows = shows;
        } else if !shows.0.is_empty() {
            let current = Arc::make_mut(&mut self.saved_shows.0);
            for (id, card) in &*shows.0 {
                current.entry(id.clone()).or_insert_with(|| card.clone());
            }
        }
        if self.hide_shows(open) {
            self.reorder();
        }
    }

    pub(super) fn show_changed(&mut self, item: &HomeItem, open: bool) {
        if let HomeItem::Playlist(card) = item {
            self.saved_shows.learn(card);
        }
        self.hide_shows(open);
    }

    pub(super) fn separate_shows(&mut self, data: &mut Content, podcasts: bool) {
        let Some(Rows::Cards(items)) = data.groups.first_mut().map(|g| &mut g.rows) else {
            return;
        };
        let tab = if podcasts {
            Tab::Podcasts
        } else {
            Tab::Playlists
        };
        // A missing second answer cannot remove a saved item from either list.
        if data.partial || self.web.pending(tab) && !data.preview {
            let previous = if self.content.all {
                Tab::SHELVES
                    .into_iter()
                    .zip(&self.content.groups)
                    .find(|(t, _)| *t == tab)
                    .map(|(_, g)| g)
            } else {
                self.content.groups.first()
            };
            if let Some(Rows::Cards(previous)) = previous.map(|group| &group.rows) {
                let key = |item: &HomeItem| bare_playlist_id(card_id(item)).to_owned();
                let mut ids: HashSet<_> = items.iter().map(key).collect();
                items.extend(
                    previous
                        .iter()
                        .filter(|item| ids.insert(key(item)))
                        .cloned(),
                );
            }
        }
        if podcasts {
            for item in &*items {
                if let HomeItem::Playlist(card) = item {
                    self.saved_shows.learn(card);
                }
            }
            self.hide_shows(true);
        } else {
            items.retain(|item| !self.saved_shows.contains(card_id(item)));
        }
    }

    fn hide_shows(&mut self, open: bool) -> bool {
        let mut removed = false;
        let keep = |item: &HomeItem| !self.saved_shows.contains(card_id(item));
        if open
            && (self.content.all || self.tab == Tab::Playlists)
            && let Some(Rows::Cards(cards)) = self.content.groups.first_mut().map(|g| &mut g.rows)
        {
            let count = cards.len();
            cards.retain(keep);
            removed = cards.len() != count;
        }
        for (tab, rows) in &mut self.kept {
            if let (Tab::Playlists, Rows::Cards(cards)) = (tab, rows) {
                cards.retain(keep);
            }
        }
        removed
    }
}

pub(crate) fn known(s: &mut State) {
    let shows = &s.browse.saved_shows;
    if shows.0.is_empty() {
        return;
    }
    s.home.hide_shows(shows);
    cache::prune_playlists(s, shows.clone());
}

/// Reuse only the offsets in the last few episode pages on this account.
/// Leaving a page keeps chapter sleep available.
#[derive(Default)]
pub(super) struct Chapters(Vec<(TrackId, Arc<[Duration]>)>);

impl Chapters {
    pub(super) fn remember(&mut self, id: &TrackId, notes: &featherplay_ytm::convert::Notes) {
        self.0.retain(|(known, _)| known != id);
        if notes.chapters {
            if self.0.len() == 8 {
                self.0.remove(0);
            }
            self.0
                .push((id.clone(), notes.times.iter().map(|cue| cue.0).collect()));
        }
    }
}

pub(crate) fn chapters(s: &State) -> Option<Arc<[Duration]>> {
    let t = s.current()?;
    if t.video_type != featherplay_core::model::VideoType::Episode || s.rooms.view.is_some() {
        return None;
    }
    s.browse
        .chapters
        .0
        .iter()
        .find(|(id, _)| id == &t.id)
        .map(|(_, cues)| cues.clone())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Read {
    More,
    Order(bool),
}

const MAX_PAGES: u8 = 5;

pub(super) fn read(s: &mut State, request: Read) {
    read_page(s, request, false);
}

fn read_page(s: &mut State, request: Read, automatic: bool) {
    let b = &s.browse;
    let Some(source) = b.writes(&s.transport.catalog) else {
        return;
    };
    let Some(p) = playlist_rows(s).filter(|_| b.content.podcast && !b.loading()) else {
        return;
    };
    let id = p.summary.id.clone();
    let first = p.tracks.len();
    enum Fetch {
        Page(Box<featherplay_ytm::PlaylistRest>),
        Sort(String, bool),
    }
    let fetch = match request {
        Read::More => {
            let Some(rest) = b
                .content
                .show_rest
                .as_deref()
                .filter(|rest| rest.id() == &id || bare_playlist_id(&rest.id().0) == id.0)
            else {
                return;
            };
            Fetch::Page(Box::new(rest.clone()))
        }
        Read::Order(oldest) => {
            let Some(order) = &p.show_order else { return };
            if order.oldest_first == oldest {
                s.browse.order.sort = PlaylistSort::Custom;
                s.browse.order.direction = SortDirection::Ascending;
                s.browse.content.show_retry = None;
                s.browse.reorder();
                return;
            }
            Fetch::Sort(
                if oldest {
                    order.oldest.clone()
                } else {
                    order.newest.clone()
                },
                oldest,
            )
        }
    };
    let join = match request {
        // A different show, even another visit to the same show, owns
        // its Load more request. It cannot supply the playing queue.
        Read::More => {
            ticket(s).filter(|_| b.show_queue.as_ref().is_some_and(|q| q.visit == b.visit))
        }
        Read::Order(_) => {
            if s.browse
                .show_queue
                .as_ref()
                .is_some_and(|q| q.visit == s.browse.visit)
            {
                s.browse.show_queue = None;
            }
            None
        }
    };
    let post = s.post();
    if join.is_some() {
        begin(s, automatic);
    }
    let b = &mut s.browse;
    b.finish_request();
    b.source = Some(source.clone());
    b.asked = Some(Instant::now());
    let generation = b.generation;
    if let Some(q) = &mut b.show_queue
        && join.is_some()
    {
        q.retry = false;
        q.page_read = Some(generation);
    }
    b.task = Some(task::boxed_on(&s.transport.runtime, async move {
        let answer = match fetch {
            Fetch::Sort(params, oldest) => source
                .show_sorted(&id, &params, oldest)
                .await
                .map(|(p, rest)| (PlaylistPart::First(Box::new(p)), rest)),
            Fetch::Page(rest) => source.show_more(*rest).await.map(|(r, rest)| {
                (
                    PlaylistPart::More {
                        tracks: r.tracks,
                        entries: r.entries,
                        added: r.added,
                        gone: r.gone,
                        gone_at: r.gone_at,
                    },
                    rest,
                )
            }),
        };
        post.send(move |s: &mut State| {
            let active = s.browse.generation == generation && s.browse.loading();
            let joined = join.is_some_and(|join| accepts(s, join, &source));
            if !s.transport.catalog.accepts_write(&source) {
                if active {
                    receive(
                        s,
                        generation,
                        source,
                        Update::End(Err(ApiError::AuthExpired)),
                    );
                }
                return;
            }
            // The queue can still use the reply after we leave. A later
            // visit to the same show must not receive the old page.
            if joined
                && s.browse
                    .show_queue
                    .as_ref()
                    .is_some_and(|q| q.page_read == Some(generation))
            {
                match &answer {
                    Ok((
                        PlaylistPart::More {
                            tracks, entries, ..
                        },
                        rest,
                    )) => {
                        extend(s, tracks, entries, rest.as_ref());
                    }
                    Err(_) if !active => failed(s),
                    Err(_) => page_failed(s),
                    _ => {}
                }
            }
            if active {
                let end = match answer {
                    Ok((part, rest)) => {
                        if matches!(part, PlaylistPart::First(_)) {
                            s.browse.order.sort = PlaylistSort::Custom;
                            s.browse.order.direction = SortDirection::Ascending;
                            crate::playlists::clear_selection(s);
                        }
                        receive(s, generation, source.clone(), Update::Part(part));
                        s.browse.content.show_rest = rest.map(Box::new);
                        s.browse.content.show_retry = None;
                        Ok(())
                    }
                    Err(e @ (ApiError::AuthExpired | ApiError::SignInRequired)) => Err(e),
                    Err(_) => {
                        s.browse.content.show_retry = Some(request);
                        Ok(())
                    }
                };
                s.browse.content.show_arrival = Some((request, first));
                receive(s, generation, source, Update::End(end));
            }
            if joined {
                next_page(s);
            }
        });
    }));
}

/// A single, ordered play. Use the same read as Load more while on the
/// show. After leaving it, the queue owns its copy of the cursor.
pub(super) struct Following {
    play: u64,
    asked: u64,
    visit: u64,
    order: Option<Arc<Vec<QueueEntry>>>,
    from: PlayingFrom,
    filter: String,
    hide: bool,
    oldest: Option<bool>,
    rest: featherplay_ytm::PlaylistRest,
    pages: std::collections::HashMap<QueueEntry, u8>,
    wait: Option<PageWait>,
    /// Failed or timed out on the open show page; only Retry on that visit continues.
    retry: bool,
    /// The page owns this read until it leaves. Then the queue takes its task.
    pub(super) page_read: Option<u64>,
    pub(super) task: Option<JoinHandle<()>>,
}

impl Following {
    pub(super) fn order_changed(&self, b: &Browse) -> bool {
        self.visit == b.visit
            && (!ordered(b)
                || self.oldest != oldest(b)
                || self.filter != b.order.find.text.as_str()
                || self.hide != b.order.hides_played())
    }
}

/// One wait spans page reads and the player's answers to Extend.
struct PageWait {
    last: QueueEntry,
    until: Instant,
    actions: tokio::sync::mpsc::UnboundedSender<ControllerAction>,
}

fn begin(s: &mut State, wait: bool) {
    let q = s.browse.show_queue.as_mut().unwrap();
    let p = s.player.as_ref().unwrap();
    let queue = &p.queue;
    if let Some(current) = queue.current {
        let count = q.pages.entry(current).or_insert(0);
        *count = count.saturating_add(1);
    }
    if !(wait || p.playing || p.loading || queue.show_need == ShowNeed::Continue) {
        return;
    }
    let until = Instant::now() + Duration::from_secs(60);
    if let Some(wait) = &mut q.wait {
        wait.until = until;
    } else if let Some(&last) = queue.show_order.as_ref().and_then(|ids| ids.last()) {
        let actions = s.transport.actions.clone();
        let _ = actions.send(ControllerAction::ShowPage {
            last,
            reading: true,
        });
        q.wait = Some(PageWait {
            last,
            actions,
            until,
        });
    }
}

/// A lost worker reply or queue acknowledgement must not strand playback.
pub(crate) fn poll(s: &mut State, tx: &mut rune::Tx) -> bool {
    const WAKE: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"showpage"));
    let Some(wait) = s.browse.show_queue.as_ref().and_then(|q| q.wait.as_ref()) else {
        tx.cancel_wake(WAKE);
        return false;
    };
    let left = wait.until.saturating_duration_since(Instant::now());
    if !left.is_zero() {
        tx.wake_after_key(WAKE, left);
        return false;
    }
    if s.browse.show_queue.as_ref().and_then(|q| q.page_read) == Some(s.browse.generation)
        && let Some(task) = s.browse.task.take()
    {
        task.abort();
        s.browse.content.show_retry = Some(Read::More);
        page_failed(s);
    } else {
        failed(s);
    }
    true
}

impl Drop for PageWait {
    fn drop(&mut self) {
        let _ = self.actions.send(ControllerAction::ShowPage {
            last: self.last,
            reading: false,
        });
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

fn oldest(b: &Browse) -> Option<bool> {
    Some(b.content.as_playlist()?.show_order.as_ref()?.oldest_first)
}

fn ordered(b: &Browse) -> bool {
    b.order.sort == PlaylistSort::Custom && b.order.direction == SortDirection::Ascending
}

pub(super) fn started(s: &mut State, from: &PlayingFrom) {
    let b = &mut s.browse;
    b.show_queue = b
        .content
        .show_rest
        .as_deref()
        .filter(|rest| bare_playlist_id(&rest.id().0).starts_with("MPSP") && ordered(b))
        .map(|rest| {
            Box::new(Following {
                play: s.transport.catalog.play_id(),
                asked: s.queue.asked,
                visit: b.visit,
                order: None,
                from: from.clone(),
                filter: b.order.find.text.to_string(),
                hide: b.order.hides_played(),
                oldest: oldest(b),
                rest: rest.clone(),
                pages: std::collections::HashMap::new(),
                wait: None,
                retry: false,
                page_read: None,
                task: None,
            })
        });
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Ticket {
    play: u64,
    asked: u64,
}

fn ticket(s: &State) -> Option<Ticket> {
    let b = &s.browse;
    let q = b.show_queue.as_ref()?;
    let p = s.player.as_ref()?;
    if q.play != s.transport.catalog.play_id()
        || s.queue.asked != q.asked
        || p.queue.answered != q.asked
        || p.queue.playing_from.page != q.from.page
        || p.queue.refused == Some(q.asked)
        || p.shuffle
        || s.rooms.view.is_some()
        || p.current.is_none()
        || p.queue.show_order.is_none()
        || q.order.is_some() && q.order != p.queue.show_order
    {
        return None;
    }
    if q.order_changed(b)
        || (b.visit == q.visit
            && b.content
                .show_rest
                .as_deref()
                .is_none_or(|r| r.id() != q.rest.id() || r.token() != q.rest.token()))
    {
        return None;
    }
    Some(Ticket {
        play: q.play,
        asked: q.asked,
    })
}

/// A stale reply can end its own wait, never a later play's.
fn accepts(s: &mut State, join: Ticket, source: &Source) -> bool {
    if !s
        .browse
        .show_queue
        .as_ref()
        .is_some_and(|q| q.play == join.play && q.asked == join.asked)
    {
        return false;
    }
    if ticket(s) != Some(join) || !s.transport.catalog.accepts_write(source) {
        s.browse.show_queue = None;
        return false;
    }
    true
}

/// One prefetch per entry. Every read counts, and only the player can
/// ask to continue, after it has answered any outstanding extension.
pub(crate) fn next_page(s: &mut State) {
    let (Some(q), Some(p)) = (&s.browse.show_queue, &s.player) else {
        return;
    };
    if s.queue.asked != q.asked
        || q.play != s.transport.catalog.play_id()
        || !s.transport.catalog.accepts_write(&s.source())
    {
        s.browse.show_queue = None;
        return;
    }
    if p.queue.answered < q.asked {
        return;
    }
    let Some(join) = ticket(s) else {
        s.browse.show_queue = None;
        return;
    };
    let active = q.visit == s.browse.visit;
    let busy = active && (s.browse.loading() || s.browse.content.show_retry.is_some());
    let q = s.browse.show_queue.as_mut().unwrap();
    q.order.clone_from(&p.queue.show_order);
    if q.task.is_some() || q.page_read.is_some() {
        return;
    }
    if q.retry {
        if active {
            q.wait = None;
        } else {
            s.browse.show_queue = None;
        }
        return;
    }
    let spent = p
        .queue
        .current
        .and_then(|id| q.pages.get(&id).copied())
        .unwrap_or(0);
    if busy
        || p.queue.show_need == ShowNeed::Enough
        || spent > 0 && (p.queue.show_need != ShowNeed::Continue || spent >= MAX_PAGES)
    {
        q.wait = None;
        return;
    }
    if active {
        read_page(s, Read::More, true);
        if !s.browse.loading() {
            s.browse.show_queue = None;
        }
        return;
    }
    let rest = q.rest.clone();
    begin(s, true);
    let post = s.post();
    let source = s.source();
    let task = task::boxed_on(&s.transport.runtime, async move {
        let page = source.show_more(rest).await;
        post.send(move |s: &mut State| {
            apply_background(s, join, &source, page);
        });
    });
    s.browse.show_queue.as_mut().unwrap().task = Some(task);
}

fn apply_background(
    s: &mut State,
    join: Ticket,
    source: &Source,
    page: Result<
        (
            featherplay_ytm::convert::PageRows,
            Option<featherplay_ytm::PlaylistRest>,
        ),
        ApiError,
    >,
) {
    if !accepts(s, join, source) {
        return;
    }
    if let Ok((rows, rest)) = page {
        extend(s, &rows.tracks, &rows.entries, rest.as_ref());
        next_page(s);
    } else {
        failed(s);
    }
}

fn page_failed(s: &mut State) {
    if let Some(q) = &mut s.browse.show_queue {
        q.wait = None;
        q.page_read = None;
        q.retry = true;
    }
}

fn failed(s: &mut State) {
    s.browse.show_queue = None;
    s.notice(s.tr("Couldn't load more episodes."));
}

fn extend(
    s: &mut State,
    tracks: &[Track],
    entries: &[Option<featherplay_ytm::EntryId>],
    rest: Option<&featherplay_ytm::PlaylistRest>,
) {
    let mut q = s.browse.show_queue.take().unwrap();
    let words = playlist_tools::words(&q.filter);
    let mut rows = Vec::new();
    let mut more = Vec::new();
    for (i, track) in tracks.iter().enumerate() {
        if !words.is_empty() && !data::episode_matches(track, &words) {
            continue;
        }
        if !q.hide || !s.browse.episodes.played(&track.id) {
            rows.push(entries.get(i).cloned().flatten());
            more.push(track.clone());
        }
    }
    if !more.is_empty() {
        let edit = QueueAction::Extend {
            tracks: more,
            mix: false,
            from: q.from.clone(),
            order: s.player.as_ref().and_then(|p| p.queue.show_order.clone()),
        };
        if !s.edit_queue_with_entries(edit, s.source(), rows) {
            return;
        }
        q.asked = s.queue.asked;
        q.order = None;
    }
    if let Some(rest) = rest {
        q.rest = rest.clone();
        q.page_read = None;
        q.task = None;
        s.browse.show_queue = Some(q);
    }
}

/// The playlist editor remains unavailable. A write needs a confirmed button
/// and the current source, even if a different show is opened while it runs.
pub(super) fn save(s: &mut State, expected: bool, tx: &mut rune::Tx) {
    let Some(p) = playlist_rows(s)
        .filter(|p| p.summary.id.0.starts_with("MPSP") && p.saved == Some(expected))
    else {
        return;
    };
    let list = p.summary.clone();
    let Some(source) = s.browse.writes(&s.transport.catalog) else {
        return;
    };
    if expected {
        view::remove(s, vec![HomeItem::Playlist(list)], tx);
        return;
    }
    if view::removes(s)
        || !crate::menus::account(s, &source, "Sign in to save playlists to your library")
        || !s.browse.saving.insert(list.id.clone())
    {
        return;
    }
    s.browse.content.saving = true;
    let id = list.id.clone();
    crate::menus::request(
        s,
        source,
        move |src| async move { src.save_to_library(&id).await },
        move |s, result| {
            s.browse.saving.remove(&list.id);
            let data = &mut s.browse.content;
            if let Some(Rows::Playlist(p)) = data.groups.first_mut().map(|g| &mut g.rows)
                && p.summary.id == list.id
            {
                data.saving = false;
                p.saved = result.as_ref().ok().map(|_| true);
            }
            match result {
                Ok(()) => changed(s, &HomeItem::Playlist(list.clone()), None, true),
                Err(e) => s.tell(crate::menus::failed(
                    s,
                    &list.title,
                    tr!("Couldn't update your library."),
                    &e,
                )),
            }
        },
    );
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_show_read_follows_playback_across_navigation_only_in_its_original_order() {
    use featherplay_controller::controller::Action as Sent;
    use featherplay_core::queue::EntryId;

    for change in [
        "home", "back", "answered", "away", "edit", "sort", "find", "hide",
    ] {
        let mut s = crate::probe::start("podcast", true).unwrap();
        let mut sent = s.transport.capture_actions();
        // Acknowledge playing the last episode of the first page.
        let episode = playlist_rows(&s).unwrap().tracks[3].clone();
        s.browse.pick(0, 3).activate(&mut s, Action::Play);
        let q = s.browse.show_queue.as_ref().unwrap();
        let p = s.player.as_mut().unwrap();
        p.current = Some(episode);
        p.queue.show_need = ShowNeed::Continue;
        p.upcoming = Default::default();
        p.queue.current = Some(EntryId(4));
        p.queue.show_order = Some(Arc::new((1..=4).map(EntryId).collect()));
        p.queue.playing_from = q.from.clone();
        p.queue.answered = q.asked;

        if change == "away" {
            s.navigate(Page::Home);
        }
        let reply = s
            .capture_replies(next_page)
            .recv_timeout(Duration::from_secs(2))
            .expect("the next two episodes");
        let read = s.browse.task.as_ref().map(JoinHandle::id);
        match change {
            "home" | "back" => {
                s.navigate(Page::Home);
                if change == "back" {
                    s.back();
                }
            }
            "sort" => s.browse.order.sort = PlaylistSort::Title,
            "edit" => s.queue.asked += 1,
            "find" => s.browse.order.find = TextEdit::new("seabirds"),
            "hide" => s.browse.order.hide_played = true,
            _ => {}
        }
        if matches!(change, "sort" | "find" | "hide") {
            s.browse.reorder();
            s.navigate(Page::Home);
        }
        next_page(&mut s);
        if matches!(change, "home" | "back") {
            let q = s.browse.show_queue.as_ref().unwrap();
            assert_eq!(
                q.task.as_ref().unwrap().id(),
                read.unwrap(),
                "reuse the same read"
            );
        }
        reply(&mut s);
        if change == "answered" {
            s.navigate(Page::Home);
        }
        next_page(&mut s);
        let page: Vec<_> = std::iter::from_fn(|| sent.try_recv().ok())
            .filter_map(|a| match a {
                Sent::ShowPage { last, reading } => {
                    assert_eq!(last, EntryId(4));
                    Some(if reading { "reading" } else { "done" })
                }
                Sent::QueueFrom(QueueAction::Extend { tracks, .. }, ..) => {
                    assert_eq!(tracks.len(), 2);
                    Some("extend")
                }
                _ => None,
            })
            .collect();
        if matches!(change, "home" | "back" | "answered" | "away") {
            assert_eq!(page, ["reading", "extend", "done"], "{change}");
        } else {
            assert_eq!(page, ["reading", "done"], "{change}");
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn hidden_show_pages_continue_up_to_five_in_a_row() {
    use featherplay_controller::controller::Action as Sent;
    use featherplay_core::player::{Input, PlaybackPrefs, Player, Status, StreamInfo};
    use featherplay_core::queue::EntryId;
    use featherplay_ytm::convert::PageRows;

    let setup = |hide: bool, filter: &str, away: bool| {
        let mut s = crate::probe::start("podcast", true).unwrap();
        let sent = s.transport.capture_actions();
        if hide {
            s.browse.order.hide_played = true;
        }
        if !filter.is_empty() {
            s.browse.order.find = TextEdit::new(filter);
        }
        s.browse.reorder();
        let rows = playlist_rows(&s).unwrap().tracks.clone();
        let hidden = rows[1].clone();
        let episode = rows[3].clone();
        if hide {
            assert!(s.browse.episodes.played(&hidden.id));
            assert!(!s.browse.episodes.played(&episode.id));
        }
        s.browse.pick(0, 3).activate(&mut s, Action::Play);
        let q = s.browse.show_queue.as_ref().unwrap();
        let rest = q.rest.clone();
        let join = Ticket {
            play: q.play,
            asked: q.asked,
        };
        let p = s.player.as_mut().unwrap();
        p.current = Some(episode.clone());
        p.queue.show_need = ShowNeed::Continue;
        p.upcoming = Default::default();
        p.playing = true;
        p.queue.current = Some(EntryId(4));
        p.queue.show_order = Some(Arc::new((1..=4).map(EntryId).collect()));
        p.queue.playing_from = q.from.clone();
        p.queue.answered = q.asked;
        if away {
            s.navigate(Page::Home);
        }
        let source = s.source();
        (s, sent, join, source, rest, hidden, episode)
    };

    let page_of = |track: Track| PageRows {
        tracks: vec![track],
        entries: vec![None],
        added: vec![],
        gone: 0,
        gone_at: vec![],
        token: None,
    };

    let drain = |sent: &mut tokio::sync::mpsc::UnboundedReceiver<Sent>| -> Vec<&'static str> {
        std::iter::from_fn(|| sent.try_recv().ok())
            .filter_map(|a| match a {
                Sent::ShowPage { last, reading } => {
                    assert_eq!(last, EntryId(4));
                    Some(if reading { "reading" } else { "done" })
                }
                Sent::QueueFrom(QueueAction::Extend { tracks, .. }, ..) => {
                    assert_eq!(tracks.len(), 1);
                    Some("extend")
                }
                _ => None,
            })
            .collect()
    };

    // Five hidden pages in a row stop after the fifth, one request at a time,
    // without ending the show wait in between.
    let (mut s, mut sent, join, source, rest, hidden, _) = setup(true, "", true);
    let _hold = s.capture_replies(next_page);
    assert_eq!(drain(&mut sent), ["reading"]);
    for n in 1..=5 {
        let _hold = s.capture_replies(|s| {
            apply_background(
                s,
                join,
                &source,
                Ok((page_of(hidden.clone()), Some(rest.clone()))),
            );
        });
        let q = s.browse.show_queue.as_ref().unwrap();
        if n < 5 {
            assert!(q.task.is_some(), "stopped early on hidden page {n}");
            assert!(drain(&mut sent).is_empty(), "ended wait early on page {n}");
        } else {
            assert!(q.task.is_none(), "fetched a sixth hidden page");
            assert_eq!(drain(&mut sent), ["done"]);
        }
    }
    let _hold = s.capture_replies(next_page);
    assert!(s.browse.show_queue.as_ref().unwrap().task.is_none());

    // Drive the real wait with the actions the window sends, including a
    // missing network reply or missing answer to an accepted queue edit.
    for end in [
        "last", "failed", "ticket", "edit", "sign out", "source", "lost", "left", "lost ack",
        "rejected", "fifth",
    ] {
        let active = matches!(end, "lost" | "left");
        let (mut s, mut sent, join, source, rest, hidden, a) = setup(true, "", !active);
        let mut player = Player::new(PlaybackPrefs {
            prefer_song_versions: false,
            skip_non_music_in_radio: false,
            scrobble_other_media: false,
            list_end: Default::default(),
            skip_disliked: true,
            crossfade: None,
            fade_on_skip: false,
            speed_percent: 100,
        });
        player.handle(Input::PlayTracks {
            tracks: vec![a.clone()],
            start: 0,
            radio: false,
        });
        player.handle(Input::Resolved {
            id: a.id.clone(),
            result: Ok(StreamInfo {
                expires_at: std::time::SystemTime::now() + Duration::from_secs(3600),
                duration: a.duration,
            }),
        });
        player.handle(Input::AudioStarted);
        let answer = |s: &mut State, player: &Player| {
            let p = s.player.as_mut().unwrap();
            p.queue.current = player.queue().current_id();
            p.queue.show_order = Some(player.queue().entry_ids());
            p.queue.show_need = player.show_need();
            p.queue.answered = s.queue.asked;
            let _hold = s.capture_replies(next_page);
        };
        let mut dispatch = |player: &mut Player| {
            while let Ok(action) = sent.try_recv() {
                match action {
                    Sent::ShowPage { last, reading } => {
                        player.handle(Input::ShowPage { last, reading })
                    }
                    Sent::QueueFrom(QueueAction::Extend { tracks, mix, .. }, ..) => {
                        player.handle(Input::ExtendList { tracks, mix })
                    }
                    _ => continue,
                };
            }
        };
        answer(&mut s, &player);
        dispatch(&mut player);
        player.handle(Input::AudioEnded);
        assert_eq!(player.status(), &Status::Loading);
        match end {
            "last" => apply_background(&mut s, join, &source, Ok((page_of(hidden), None))),
            "failed" => apply_background(&mut s, join, &source, Err(ApiError::AuthExpired)),
            "ticket" => s.transport.catalog.replace_queue(),
            "edit" => s.queue.asked += 1,
            "sign out" => super::reset(&mut s),
            "source" => {
                s.transport.catalog.set(Source::Unreachable);
                apply_background(&mut s, join, &source, Ok((page_of(hidden), Some(rest))));
            }
            "left" => s.navigate(Page::Home),
            "lost" => {}
            _ => {
                for n in 1..=5 {
                    let join = ticket(&s).unwrap();
                    let mut b = a.clone();
                    b.id = TrackId(format!("refused-{n}"));
                    player.handle(Input::SetRefused(b.id.clone(), true));
                    let _hold = s.capture_replies(|s| {
                        apply_background(s, join, &source, Ok((page_of(b), Some(rest.clone()))));
                    });
                    dispatch(&mut player);
                    assert_eq!(player.status(), &Status::Loading, "{end} read {n}");
                    if end == "lost ack" {
                        break;
                    }
                    if end == "rejected" {
                        s.player.as_mut().unwrap().queue.refused = Some(s.queue.asked);
                    }
                    answer(&mut s, &player);
                    if end == "rejected" {
                        break;
                    }
                    assert_eq!(s.browse.show_queue.as_ref().unwrap().task.is_some(), n < 5);
                }
            }
        }
        if matches!(end, "lost" | "left" | "lost ack") {
            let _scope = rune::tooling::HeadlessScopeGuard::enter();
            let mut rt =
                super::tests::still(crate::probe::start("podcast", true).unwrap(), (1100., 760.));
            rt.update(|_, tx| {
                assert!(!poll(&mut s, tx));
                s.browse
                    .show_queue
                    .as_mut()
                    .unwrap()
                    .wait
                    .as_mut()
                    .unwrap()
                    .until = Instant::now();
                assert!(poll(&mut s, tx));
            });
        }
        for _ in 0..3 {
            next_page(&mut s);
        }
        dispatch(&mut player);
        assert_ne!(player.status(), &Status::Loading, "{end}");
        assert!(!s.browse.loading(), "{end}");
        assert!(
            s.browse
                .show_queue
                .as_ref()
                .is_none_or(|q| q.task.is_none() && q.wait.is_none() && q.page_read.is_none()),
            "{end}"
        );
    }

    // A visible episode on page 3 after two filtered pages extends before done.
    let (mut s, mut sent, join, source, rest, _, visible) =
        setup(false, &setup(false, "", true).6.title, true);
    let mut nonmatch = visible.clone();
    nonmatch.title = "unrelated episode".into();
    let _hold = s.capture_replies(next_page);
    assert_eq!(drain(&mut sent), ["reading"]);
    for n in 1..=2 {
        let _hold = s.capture_replies(|s| {
            apply_background(
                s,
                join,
                &source,
                Ok((page_of(nonmatch.clone()), Some(rest.clone()))),
            );
        });
        assert!(
            s.browse.show_queue.as_ref().unwrap().task.is_some(),
            "stopped on filtered page {n}"
        );
        assert!(
            drain(&mut sent).is_empty(),
            "ended wait on filtered page {n}"
        );
    }
    let _hold = s.capture_replies(|s| {
        apply_background(
            s,
            join,
            &source,
            Ok((page_of(visible.clone()), Some(rest.clone()))),
        );
    });
    assert_eq!(drain(&mut sent), ["extend"]);
    let p = s.player.as_mut().unwrap();
    p.queue.answered = s.queue.asked;
    p.queue.show_need = ShowNeed::Prefetch;
    next_page(&mut s);
    assert_eq!(drain(&mut sent), ["done"]);
    assert!(s.browse.show_queue.as_ref().unwrap().task.is_none());

    // A visible match still needs the player's verdict. Include a late
    // refusal, after a playable answer has already closed the first wait.
    for late in [false, true] {
        let (mut s, mut sent, join, source, rest, hidden, visible) = setup(true, "", true);
        let _hold = s.capture_replies(next_page);
        assert_eq!(drain(&mut sent), ["reading"]);
        for row in [hidden, visible] {
            let _hold = s.capture_replies(|s| {
                apply_background(s, join, &source, Ok((page_of(row), Some(rest.clone()))));
            });
        }
        let _hold = s.capture_replies(next_page);
        assert_eq!(drain(&mut sent), ["extend"]);
        let p = s.player.as_mut().unwrap();
        p.queue.answered = s.queue.asked;
        p.queue.show_order = Some(Arc::new((1..=5).map(EntryId).collect()));
        if late {
            p.queue.show_need = ShowNeed::Prefetch;
            let _hold = s.capture_replies(next_page);
            assert_eq!(drain(&mut sent), ["done"]);
            s.player.as_mut().unwrap().queue.show_need = ShowNeed::Continue;
        }
        let _hold = s.capture_replies(next_page);
        let q = s.browse.show_queue.as_ref().unwrap();
        assert!(q.task.is_some());
        assert_eq!(q.pages.get(&EntryId(4)).copied(), Some(3));
        if late {
            assert!(matches!(
                sent.try_recv(),
                Ok(Sent::ShowPage {
                    last: EntryId(5),
                    reading: true
                })
            ));
        }
        assert!(sent.try_recv().is_err());
    }

    // B stays in Up next even when refused. If the page came first the
    // wait ended, so the new player state must start a fresh read.
    for late in [false, true] {
        let (mut s, mut sent, join, source, rest, hidden, mut b) = setup(true, "", true);
        b.id = TrackId("b".into());
        let p = s.player.as_mut().unwrap();
        p.upcoming = vec![b.clone(), hidden.clone()].into();
        p.queue.show_need = ShowNeed::Enough;
        let _hold = s.capture_replies(next_page);
        assert!(drain(&mut sent).is_empty());
        let p = s.player.as_mut().unwrap();
        p.upcoming = vec![b].into();
        p.queue.show_need = ShowNeed::Prefetch;
        let _hold = s.capture_replies(next_page);
        assert_eq!(drain(&mut sent), ["reading"]);
        if !late {
            s.player.as_mut().unwrap().queue.show_need = ShowNeed::Continue;
        }
        let _hold = s.capture_replies(|s| {
            apply_background(s, join, &source, Ok((page_of(hidden), Some(rest))));
        });
        if late {
            assert_eq!(drain(&mut sent), ["done"]);
            s.player.as_mut().unwrap().queue.show_need = ShowNeed::Continue;
            let _hold = s.capture_replies(next_page);
        }
        assert!(
            s.browse.show_queue.as_ref().unwrap().task.is_some(),
            "late={late}"
        );
        let _hold = s.capture_replies(next_page);
        assert_eq!(
            drain(&mut sent),
            if late { vec!["reading"] } else { vec![] }
        );
        apply_background(&mut s, join, &source, Err(ApiError::AuthExpired));
        let _hold = s.capture_replies(next_page);
        assert_eq!(drain(&mut sent), ["done"]);
    }

    // Do not continue when paused mid-episode or before the last episode;
    // do continue when the player is waiting for an episode even while paused.
    for (playing, waiting, has_upcoming, should_continue) in [
        (false, false, false, false),
        (true, false, true, false),
        (false, true, false, true),
    ] {
        let (mut s, mut sent, join, source, rest, hidden, episode) = setup(true, "", true);
        let p = s.player.as_mut().unwrap();
        p.playing = playing;
        p.queue.show_need = if waiting {
            ShowNeed::Continue
        } else {
            ShowNeed::Prefetch
        };
        if has_upcoming {
            p.upcoming = vec![episode].into();
        }
        let _hold = s.capture_replies(next_page);
        assert_eq!(drain(&mut sent), ["reading"]);
        let _hold = s.capture_replies(|s| {
            apply_background(
                s,
                join,
                &source,
                Ok((page_of(hidden.clone()), Some(rest.clone()))),
            );
        });
        let q = s.browse.show_queue.as_ref().unwrap();
        assert_eq!(
            q.task.is_some(),
            should_continue,
            "playing={playing} waiting={waiting} upcoming={has_upcoming}"
        );
        if should_continue {
            assert!(drain(&mut sent).is_empty());
        } else {
            assert_eq!(drain(&mut sent), ["done"]);
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn retry_after_the_page_safeguard_still_feeds_the_queue() {
    use featherplay_controller::controller::Action as Sent;
    use featherplay_core::queue::EntryId;

    let start_and_expire = || {
        let mut s = crate::probe::start("podcast", true).unwrap();
        let mut sent = s.transport.capture_actions();
        let rows = playlist_rows(&s).unwrap().tracks.clone();
        s.browse.pick(0, 2).activate(&mut s, Action::Play);
        let q = s.browse.show_queue.as_ref().unwrap();
        let p = s.player.as_mut().unwrap();
        p.current = Some(rows[2].clone());
        p.upcoming = vec![rows[3].clone()].into();
        p.playing = true;
        p.queue.show_need = ShowNeed::Prefetch;
        p.queue.current = Some(EntryId(3));
        p.queue.show_order = Some(Arc::new((1..=4).map(EntryId).collect()));
        p.queue.playing_from = q.from.clone();
        p.queue.answered = q.asked;

        let _lost = s.capture_replies(next_page);
        assert!(s.browse.loading());
        let _ = std::iter::from_fn(|| sent.try_recv().ok()).count();

        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut rt =
            super::tests::still(crate::probe::start("podcast", true).unwrap(), (1100., 760.));
        rt.update(|_, tx| {
            s.browse
                .show_queue
                .as_mut()
                .unwrap()
                .wait
                .as_mut()
                .unwrap()
                .until = Instant::now();
            assert!(poll(&mut s, tx));
        });
        assert!(!s.browse.loading());
        assert_eq!(s.browse.content.show_retry, Some(Read::More));
        let ended: Vec<_> = std::iter::from_fn(|| sent.try_recv().ok())
            .filter_map(|a| match a {
                Sent::ShowPage { reading: false, .. } => Some("done"),
                _ => None,
            })
            .collect();
        assert_eq!(ended, ["done"]);
        (s, sent, rows.len())
    };

    // Clicking Retry on the same visit loads the page and still feeds the queue.
    let (mut s, mut sent, before) = start_and_expire();
    let _hold = s.capture_replies(next_page);
    assert!(!s.browse.loading(), "should wait for Retry");
    let reply = s
        .capture_replies(|s| read(s, Read::More))
        .recv_timeout(Duration::from_secs(2))
        .expect("retried show page");
    reply(&mut s);
    assert_eq!(playlist_rows(&s).unwrap().tracks.len(), before + 2);
    let actions: Vec<_> = std::iter::from_fn(|| sent.try_recv().ok())
        .filter_map(|a| match a {
            Sent::ShowPage { last, reading } => {
                assert_eq!(last, EntryId(4));
                Some(if reading { "reading" } else { "done" })
            }
            Sent::QueueFrom(QueueAction::Extend { tracks, .. }, ..) => {
                assert_eq!(tracks.len(), 2);
                Some("extend")
            }
            _ => None,
        })
        .collect();
    assert_eq!(actions, ["reading", "extend", "done"]);

    // Leaving the show without retrying stops automatic additions.
    let (mut s, _, _) = start_and_expire();
    s.navigate(Page::Home);
    next_page(&mut s);
    assert!(s.browse.show_queue.is_none());
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn repeat_all_does_not_renew_an_episodes_page_allowance() {
    use featherplay_core::queue::EntryId;
    use featherplay_ytm::convert::PageRows;

    let mut s = crate::probe::start("podcast", true).unwrap();
    s.browse.order.hide_played = true;
    s.browse.reorder();
    let rows = playlist_rows(&s).unwrap().tracks.clone();
    let hidden = rows[1].clone();
    assert!(s.browse.episodes.played(&hidden.id));
    s.browse.pick(0, 2).activate(&mut s, Action::Play);
    let q = s.browse.show_queue.as_ref().unwrap();
    let rest = q.rest.clone();
    let join = Ticket {
        play: q.play,
        asked: q.asked,
    };
    let p = s.player.as_mut().unwrap();
    p.current = Some(rows[2].clone());
    p.upcoming = vec![rows[3].clone()].into();
    p.playing = true;
    p.repeat = featherplay_core::model::RepeatMode::All;
    p.queue.current = Some(EntryId(3));
    p.queue.show_order = Some(Arc::new((1..=4).map(EntryId).collect()));
    p.queue.playing_from = q.from.clone();
    p.queue.answered = q.asked;
    p.queue.show_need = ShowNeed::Prefetch;
    s.navigate(Page::Home);
    let source = s.source();

    let hidden_page = || PageRows {
        tracks: vec![hidden.clone()],
        entries: vec![None],
        added: vec![],
        gone: 0,
        gone_at: vec![],
        token: None,
    };

    let drain_reads = |s: &mut State| {
        let mut count = 0usize;
        let _hold = s.capture_replies(next_page);
        while s
            .browse
            .show_queue
            .as_ref()
            .is_some_and(|q| q.task.is_some())
        {
            count += 1;
            let _hold = s.capture_replies(|s| {
                apply_background(s, join, &source, Ok((hidden_page(), Some(rest.clone()))));
            });
            assert!(count <= 20, "unbounded reads on hidden pages");
        }
        count
    };

    // First pass: A prefetches 1 page, B checks 5 pages and stops.
    let mut reads = drain_reads(&mut s);
    assert_eq!(reads, 1, "first visit to A");

    let p = s.player.as_mut().unwrap();
    p.current = Some(rows[3].clone());
    p.upcoming = Default::default();
    p.queue.current = Some(EntryId(4));
    p.queue.show_need = ShowNeed::Continue;
    reads += drain_reads(&mut s);
    assert_eq!(reads, 6, "first visit to B");

    // Repeat All wraps to A, then back to B: neither gets a fresh allowance.
    let p = s.player.as_mut().unwrap();
    p.current = Some(rows[2].clone());
    p.upcoming = vec![rows[3].clone()].into();
    p.queue.current = Some(EntryId(3));
    p.queue.show_need = ShowNeed::Prefetch;
    reads += drain_reads(&mut s);
    assert_eq!(reads, 6, "second visit to A renewed prefetch");

    let p = s.player.as_mut().unwrap();
    p.current = Some(rows[3].clone());
    p.upcoming = Default::default();
    p.queue.current = Some(EntryId(4));
    p.queue.show_need = ShowNeed::Continue;
    reads += drain_reads(&mut s);
    assert_eq!(reads, 6, "second visit to B renewed the five-page budget");

    // If B is later refused while A plays, A still gets its remaining 4 reads (5 total).
    let p = s.player.as_mut().unwrap();
    p.current = Some(rows[2].clone());
    p.upcoming = Default::default();
    p.queue.current = Some(EntryId(3));
    p.queue.show_need = ShowNeed::Continue;
    reads += drain_reads(&mut s);
    assert_eq!(reads, 10, "A should use only its remaining 4 reads");
}
