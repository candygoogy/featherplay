//! A show requests one shelf at a time. A retry keeps both the rows and their cursor.
use super::*;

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
            receive(s, generation, source, Update::End(end));
        });
    }));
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
