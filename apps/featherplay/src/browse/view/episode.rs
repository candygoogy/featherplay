//! An episode uses the same cover, heading and action sizes as a collection.
use super::super::podcasts::{self, Read};
use super::*;
use crate::ui::{figures, hit, parts::list, times};
use featherplay_controller::controller::QueueAction;
use featherplay_ytm::convert::Notes;

pub(super) fn header(s: &State, layout: Layout) -> El {
    let b = &s.browse;
    let Some(t) = s.browse_song(0, 0) else {
        return el();
    };
    let art = s.image_in(t.square_thumbnail(), layout.side, 8.);
    let mut info = layout.info(s, &s.tr("Episode"), &plain(&t.title), "");
    let episode = t.episode.as_deref();
    if let Some(show) = episode.and_then(|e| e.show.as_ref()) {
        let id = show.id.clone();
        let name = plain(&show.title);
        info = info.child(
            hit(&s.theme, "episode-show", &name)
                .h(32.)
                .self_start()
                .mx(-space::ROW_REACH)
                .px(space::ROW_REACH)
                .max_w(layout.text_width() + 2. * space::ROW_REACH)
                .child(
                    parts::say(&name, Type::RowTitle, s.theme.text)
                        .min_w(0.)
                        .help_when_truncated(name.as_ref()),
                )
                .on_press(move |s: &mut State| {
                    super::super::open_place(
                        s,
                        featherplay_controller::place::Place::Playlist(id.clone()),
                    )
                }),
        );
    }
    let date = episode.and_then(|e| e.date.clone());
    let progress = if s.browse.episodes.played(&t.id) {
        Some(s.tr("Played"))
    } else {
        rows::episode_left(s, t)
    };
    let by = [date, t.duration.map(times::length), progress]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    if !by.is_empty() {
        info = info.child(muted(&s.theme, &by).w_full().help_when_truncated(&by));
    }
    let pick = b.pick(0, 0);
    let mut actions = row().gap(4.).center_y().w_full().flex_wrap();
    if !s.following() {
        let playing = rows::current(s, t) && s.player.as_ref().is_some_and(|p| p.playing);
        let (word, glyph) = if playing {
            ("Pause", Icon::Pause)
        } else {
            ("Play", Icon::Play)
        };
        actions = actions.child(
            collection::pill(&s.theme, "browse-play-0", &s.tr(word), glyph, true).on_press(
                move |s: &mut State| {
                    if s.browse.current(pick)
                        && s.browse_song(0, 0).is_some_and(|t| rows::current(s, t))
                    {
                        s.send(PlayerAction::Toggle);
                    } else {
                        pick.activate(s, Action::Play);
                    }
                },
            ),
        );
    }
    let more = list::tool(
        &s.look,
        Say::new("episode-more", &s.tr("More")),
        Glyph::More,
        None,
        false,
    )
    .fill(s.theme.selected())
    .on_press(menus::opener::button(move |s| {
        pick.activate(s, Action::Menu)
    }));
    layout.head(art.a11y_hidden(), info, actions.child(more))
}

pub(super) fn body(s: &State, notes: &Notes) -> El {
    let t = &s.theme;
    let mut page = col().w_full().gap(12.);
    let generation = s.browse.generation;
    if let Some(last) = notes.times.iter().map(|(at, _)| *at).max() {
        // All clocks share a column. Only make room for hours when they appear.
        let wide = figures::wide(&times::length(last), Type::Text) + 2.;
        let label = if notes.chapters {
            s.tr("Chapters")
        } else {
            s.tr("Timestamps")
        };
        let mut list = col().w_full().child(section(t, &label).mb(8.));
        for (i, (at, name)) in notes.times.iter().enumerate() {
            let at = *at;
            let clock = times::length(at);
            let name = plain(name);
            let label = format!("{clock} {name}");
            let item = hit(t, &format!("episode-time-{i}"), &label)
                .mx(-space::ROW_REACH)
                .px(space::ROW_REACH)
                .min_h(42.)
                .gap(12.)
                .child(figures::label(&clock, Type::Text, t.dim).w(wide))
                .child(
                    parts::words(&name, Type::RowTitle, t.text)
                        .grow(1.)
                        .min_w(0.)
                        .wrap_anywhere(),
                )
                .disabled(s.following())
                .on_press(move |s: &mut State| {
                    if s.following() || s.browse.generation != generation {
                        return;
                    }
                    let Some(source) = s.browse.writes(&s.transport.catalog) else {
                        return;
                    };
                    if let Some(track) = s.browse_song(0, 0).cloned() {
                        s.edit_queue(QueueAction::Chapter(Box::new(track), at), source);
                    }
                });
            list = list.child(item);
        }
        page = page.child(list.mb(12.));
    }
    page = page.child(section(t, &s.tr("Episode notes")));
    let text = if notes.text.trim().is_empty() {
        s.tr("No notes for this episode")
    } else {
        notes.text.clone()
    };
    page = page.child(
        parts::words(&text, Type::Text, t.text)
            .max_w(520.)
            .wrap_anywhere(),
    );
    if !notes.links.is_empty() {
        page = page.child(section(t, &s.tr("Links")).mt(12.));
        for (i, url) in notes.links.iter().enumerate() {
            let link = hit(t, &format!("episode-link-{i}"), url)
                .role("link")
                .mx(-space::ROW_REACH)
                .px(space::ROW_REACH)
                .min_h(36.)
                .gap(8.)
                .child(Icon::Link.element(18., t.dim))
                .child(
                    parts::words(url, Type::Text, t.text)
                        .grow(1.)
                        .min_w(0.)
                        .wrap_anywhere(),
                )
                .on_press(move |s: &mut State| {
                    if s.browse.generation == generation
                        && let Some(url) = s
                            .browse
                            .content
                            .notes
                            .as_ref()
                            .and_then(|n| n.links.get(i))
                            .cloned()
                    {
                        crate::preferences::open_link(s, &url);
                    }
                });
            page = page.child(link);
        }
    }
    motion::answers(page.key("episode-notes"), s.wheel.reduced.get())
}

/// The footer may disappear just as an answer comes in. Move only a
/// listener who is still on the button, and respect the current Find text.
pub(super) fn focus(s: &mut State, tx: &mut Tx) {
    let Some((read, first)) = s.browse.content.show_arrival.take() else {
        return;
    };
    if s.library() != Page::List || !matches!(tx.focused(), Some("show-more" | "show-retry")) {
        return;
    }
    let b = &s.browse;
    let data = &b.content;
    let ring = tx.focus_visible();
    let target = if data.show_retry.is_some() {
        "show-retry"
    } else if matches!(read, Read::Order(_)) {
        "browse-sort"
    } else {
        let len = data.as_playlist().map_or(0, |p| p.tracks.len());
        let next = match b.order.shown.as_deref() {
            Some(order) => order.iter().copied().find(|&index| index >= first),
            None => (first < len).then_some(first),
        };
        if let Some(index) = next {
            tx.scroll_into_view(format!("{}-0-{index}", b.generation));
            tx.focus_when_shown(format!("browse-row-0-{index}"), ring);
            return;
        }
        if data.show_rest.is_some() {
            "show-more"
        } else if b.order.finding {
            "browse-find"
        } else {
            "browse-sort"
        }
    };
    tx.focus_when_shown(target, ring);
}

pub(super) fn footer(s: &State, mut page: El) -> El {
    let data = &s.browse.content;
    if data.show_rest.is_none() && data.show_retry.is_none() {
        return page;
    }
    let read = data.show_retry.unwrap_or(Read::More);
    if data.show_retry.is_some() {
        let message = match read {
            Read::Order(_) => s.tr("Couldn't change the episode order."),
            Read::More => s.tr("Couldn't load more episodes."),
        };
        page = page.child(parts::words(&message, Type::Text, s.look.ink2).mt(12.));
    }
    let busy = s.browse.loading();
    let button = |key: &str, label: &'static str, request| {
        parts::button::pill(
            &s.look,
            Say::new(key, &s.tr(if busy { "Loading" } else { label })),
            false,
            None,
        )
        .aria_disabled(busy)
        .busy(busy)
        .on_press(move |s: &mut State| podcasts::read(s, request))
    };
    let mut buttons = row().w_full().py(12.).gap(8.).flex_wrap();
    if data.show_retry.is_some() {
        buttons = buttons.child(button("show-retry", "Try again", read));
    }
    if data.show_rest.is_some() && data.show_retry != Some(Read::More) {
        buttons = buttons.child(button("show-more", "Load more", Read::More));
    }
    page.child(buttons)
}
