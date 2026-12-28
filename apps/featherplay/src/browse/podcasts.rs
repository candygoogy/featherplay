//! A show requests one shelf at a time. A retry keeps both the rows and their cursor.
use super::*;
use featherplay_core::model::TrackId;
use std::time::Duration;

/// Reuse only the offsets in the last few episode pages on this account.
/// Leaving a page keeps chapter sleep available. No notes request on play.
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

pub(super) fn read(s: &mut State, request: Read) {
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
    let b = &mut s.browse;
    b.finish_request();
    b.source = Some(source.clone());
    b.asked = Some(Instant::now());
    let generation = b.generation;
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
            if s.browse.generation != generation || !s.browse.loading() {
                return;
            }
            if !s.transport.catalog.accepts_write(&source) {
                receive(
                    s,
                    generation,
                    source,
                    Update::End(Err(ApiError::AuthExpired)),
                );
                return;
            }
            let end = match answer {
                Ok((part, rest)) => {
                    if matches!(part, PlaylistPart::First(_)) {
                        s.browse.order.sort = PlaylistSort::Custom;
                        s.browse.order.direction = SortDirection::Ascending;
                        crate::playlists::clear_selection(s);
                    }
                    if let Some(join) = join
                        && let PlaylistPart::More {
                            tracks, entries, ..
                        } = &part
                    {
                        extend(s, join, tracks, entries, rest.as_ref());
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
        });
    }));
}

/// A single, ordered play. Use the same read as Load more while on the
/// show. After leaving it, the queue owns its copy of the cursor.
pub(super) struct Following {
    play: u64,
    asked: u64,
    visit: u64,
    order: Option<Arc<Vec<featherplay_core::queue::EntryId>>>,
    from: PlayingFrom,
    filter: String,
    hide: bool,
    oldest: Option<bool>,
    rest: featherplay_ytm::PlaylistRest,
    requested: Option<featherplay_core::queue::EntryId>,
    task: Option<JoinHandle<()>>,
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
                hide: b.order.hide_played,
                oldest: oldest(b),
                rest: rest.clone(),
                requested: None,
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
    if b.visit == q.visit
        && (!ordered(b)
            || q.oldest != oldest(b)
            || q.filter != b.order.find.text.as_str()
            || q.hide != b.order.hide_played
            || b.content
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

/// Ask at most once per queue entry, even when a whole page is hidden.
/// Time ticks cannot chain requests or turn a failed request into a retry.
pub(crate) fn next_page(s: &mut State) {
    let Some(q) = &s.browse.show_queue else {
        return;
    };
    let Some(p) = s.player.as_ref() else {
        return;
    };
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
    if p.upcoming.len() > 1 || q.requested == p.queue.current || busy || q.task.is_some() {
        return;
    }
    q.requested = p.queue.current;
    if active {
        read(s, Read::More);
        return;
    }
    let rest = q.rest.clone();
    let post = s.post();
    let source = s.source();
    let task = task::boxed_on(&s.transport.runtime, async move {
        let page = source.show_more(rest).await;
        post.send(move |s: &mut State| {
            if ticket(s) != Some(join) || !s.transport.catalog.accepts_write(&source) {
                return;
            }
            if let Ok((rows, rest)) = page {
                extend(s, join, &rows.tracks, &rows.entries, rest.as_ref());
            } else {
                s.browse.show_queue = None;
                s.notice(s.tr("Couldn't load more episodes."));
            }
        });
    });
    s.browse.show_queue.as_mut().unwrap().task = Some(task);
}

fn extend(
    s: &mut State,
    join: Ticket,
    tracks: &[Track],
    entries: &[Option<featherplay_ytm::EntryId>],
    rest: Option<&featherplay_ytm::PlaylistRest>,
) {
    if ticket(s) != Some(join) {
        return;
    }
    let Some(mut q) = s.browse.show_queue.take() else {
        return;
    };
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
        q.task = None;
        s.browse.show_queue = Some(q);
    }
}

/// The playlist editor remains unavailable. A write needs a confirmed button
/// and the current source, even if a different show is opened while it runs.
pub(super) fn save(s: &mut State, expected: bool) {
    let Some(p) = playlist_rows(s)
        .filter(|p| p.summary.id.0.starts_with("MPSP") && p.saved == Some(expected))
    else {
        return;
    };
    let list = p.summary.clone();
    let Some(source) = s.browse.writes(&s.transport.catalog) else {
        return;
    };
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
        move |src| async move {
            if expected {
                src.remove_playlist_from_library(&id).await
            } else {
                src.save_to_library(&id).await
            }
        },
        move |s, result| {
            s.browse.saving.remove(&list.id);
            let data = &mut s.browse.content;
            if let Some(Rows::Playlist(p)) = data.groups.first_mut().map(|g| &mut g.rows)
                && p.summary.id == list.id
            {
                data.saving = false;
                p.saved = result.as_ref().ok().map(|_| !expected);
            }
            match result {
                Ok(()) => changed(s, &HomeItem::Playlist(list.clone()), None, !expected),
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
