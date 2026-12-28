use super::{Comment, Failure, Page, Read, State, Thread, current, pictures, request};
use crate::queue::Room;
use crate::ui::{
    motion,
    parts::{
        self, Glyph, Inks, Say,
        button::{self, On, Spot},
        list, say, tabs, words,
    },
    scroll,
    tokens::Type,
};
use featherplay_core::model::VideoType;
use featherplay_ytm::comments::Destination;
use rune::{El, GrowthSpec, Tx, col, el, row};
use std::rc::Rc;

pub(super) fn word(s: &State, key: &str, name: &str) -> El {
    button::words(Inks::lit(&s.look), &s.look, Say::new(key, name), false)
}
pub(super) fn icon(s: &State, key: &str, name: &str, glyph: Glyph, on: On) -> El {
    button::round(
        &s.look,
        Inks::lit(&s.look),
        Spot::Row,
        Say::new(key, name),
        glyph,
        on,
    )
}
pub(super) fn failure(s: &State, f: Failure) -> String {
    s.tr(match f {
        Failure::Offline =>
        /* tr */
        {
            "Offline. Check your connection."
        }
        Failure::Disabled =>
        /* tr */
        {
            "Comments are turned off."
        }
        Failure::Restricted =>
        /* tr */
        {
            "Comments are restricted."
        }
        Failure::Unavailable =>
        /* tr */
        {
            "Comments are unavailable for this recording."
        }
        Failure::Unverified =>
        /* tr */
        {
            "Couldn't verify your channel. Check your account."
        }
        Failure::Wait(_) =>
        /* tr */
        {
            "Please wait before trying again."
        }
        Failure::Invalid =>
        /* tr */
        {
            "Couldn't load comments."
        }
    })
}
fn retry(s: &State, read: Read) -> El {
    word(s, "comments-retry", &s.tr("Try again"))
        .on_press(move |s: &mut State| request(s, read.clone()))
}

pub(in crate::queue) fn view(s: &State, room: Room) -> El {
    let d = &s.queue.comments;
    let mut list = scroll("comments-scroll")
        .w_full()
        .scroll_margin(room.end + 8.)
        .clip_fade(0., 6., 0., room.fade);
    let Some(t) = d.thread.as_deref() else {
        return list.child(empty(
            s,
            &s.tr(/* tr */ "Play a song to see comments."),
            None,
        ));
    };
    if let Some(page) = &t.page {
        list = list.child(head(s, t, page));
        if let Some((read, reason)) = &t.failed
            && !matches!(read, Read::Replies(_))
        {
            list = list.child(empty(s, &failure(s, *reason), Some(retry(s, read.clone()))));
        }
        if !t.previous.is_empty() {
            list = list.child(
                word(s, "comments-previous", &s.tr(/* tr */ "Earlier comments"))
                    .on_press(|s: &mut State| request(s, Read::Earlier)),
            );
        }
        if page.rows.is_empty() {
            list = list.child(empty(s, &s.tr(/* tr */ "No comments yet."), None));
        } else {
            list = list.child(rows(s, t, page));
        }
        if page.more.is_some() {
            list = list.child(
                row().w_full().center().py(12.).child(
                    word(s, "comments-more", &s.tr("Load more"))
                        .on_press(|s: &mut State| request(s, Read::Next)),
                ),
            );
        }
    } else if let Some((_, f)) = &t.failed {
        let again = (!matches!(
            f,
            Failure::Disabled | Failure::Restricted | Failure::Unavailable
        ))
        .then(|| retry(s, Read::First));
        list = list.child(empty(s, &failure(s, *f), again));
    } else {
        list = list.child(motion::waiting(
            col()
                .key("comments-loading")
                .role("status")
                .label(s.tr("Loading…"))
                .w_full()
                .pt(16.)
                .children((0..4).map(|i| list::song_place(&s.look, i))),
        ));
    }
    list.child(el().w_full().h(room.end + 8.).a11y_hidden())
}

fn empty(s: &State, text: &str, action: Option<El>) -> El {
    col()
        .role("status")
        .label(text)
        .w_full()
        .center()
        .gap(12.)
        .py(28.)
        .px(12.)
        .child(Glyph::Chat.el(28., s.look.light.ink2))
        .child(words(text, Type::Text, s.look.light.ink2))
        .children(action)
}

// Only translate complete display phrases. WEB supplies these in English.
// No dates, ordering, counts or permissions are inferred from the captions.
fn caption(raw: &str, locale: &str) -> String {
    if locale == "pt-BR"
        && raw.len() <= 48
        && let Some(local) = portuguese(raw)
    {
        return local;
    }
    raw.to_owned()
}
fn portuguese(raw: &str) -> Option<String> {
    let (label, edited) = raw
        .strip_suffix(" (edited)")
        .map_or((raw, ""), |s| (s, " (editado)"));
    let text = match label {
        "just now" => "agora".to_owned(),
        "yesterday" => "ontem".to_owned(),
        "last week" => "semana passada".to_owned(),
        _ => {
            let (n, unit) = label.split_once(' ')?;
            if n.is_empty() || n.len() > 15 || !n.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                return None;
            }
            if matches!(unit, "comment" | "comments" | "Comment" | "Comments") && edited.is_empty()
            {
                let noun = if n == "1" {
                    "comentário"
                } else {
                    "comentários"
                };
                return Some(format!("{} {noun}", n.replace(',', ".")));
            }
            if n.len() > 6 || n.contains(',') {
                return None;
            }
            let unit = match unit.strip_suffix(" ago")? {
                "second" => "segundo",
                "seconds" => "segundos",
                "minute" => "minuto",
                "minutes" => "minutos",
                "hour" => "hora",
                "hours" => "horas",
                "day" => "dia",
                "days" => "dias",
                "week" => "semana",
                "weeks" => "semanas",
                "month" => "mês",
                "months" => "meses",
                "year" => "ano",
                "years" => "anos",
                _ => return None,
            };
            format!("há {n} {unit}")
        }
    };
    Some(format!("{text}{edited}"))
}

#[test]
fn only_known_service_captions_change_in_portuguese() {
    for (input, local) in [
        ("2 days ago", "há 2 dias"),
        ("1 month ago (edited)", "há 1 mês (editado)"),
        ("yesterday", "ontem"),
        ("1,234 comments", "1.234 comentários"),
        ("yesterday?", "yesterday?"),
        ("hours ago", "hours ago"),
        ("9999999 years ago", "9999999 years ago"),
    ] {
        assert_eq!(caption(input, "pt-BR"), local);
        assert_eq!(caption(input, "en"), input);
    }
}

fn head(s: &State, t: &Thread, page: &Page) -> El {
    let light = s.look.light;
    let mut head = col().key("discussion-head").w_full().gap(8.).px(8.).py(12.);
    let mut recording = None;
    if let Some(track) = s.current() {
        let kind = s.tr(match track.video_type {
            VideoType::Episode => "Episode",
            VideoType::MusicVideo | VideoType::UserVideo => "Video",
            _ => "Song",
        });
        let name = track.display_title();
        let title = if s.page.is_stage() {
            kind.as_str()
        } else {
            name.as_ref()
        };
        let mut line = row().w_full().center_y().gap(8.).child(
            say(title, Type::RowTitle, light.ink)
                .grow(1.)
                .min_w(0.)
                .help_when_truncated(format!("{kind} · {name}")),
        );
        let count = if t.reading.is_some() {
            s.tr("Loading…")
        } else {
            caption(&page.count, featherplay_core::i18n::selected())
        };
        if !count.is_empty() {
            line = line.child(
                say(&count, Type::Label, light.ink2)
                    .role("status")
                    .min_w(0.)
                    .shrink(),
            );
        }
        if !s.page.is_stage() {
            recording = Some(kind);
        }
        head = head.child(
            line.child(
                icon(
                    s,
                    "comments-refresh",
                    &s.tr("Refresh"),
                    Glyph::Refresh,
                    On::Never,
                )
                .on_press(|s: &mut State| request(s, Read::First)),
            ),
        );
    }
    if page.sorts.iter().any(Option::is_some) {
        let mut controls = parts::choice::filters(row())
            .label(s.tr("Sort by"))
            .gap(6.)
            .flex_wrap();
        for (i, key, label) in [
            (0, "comments-top", /* tr */ "Top"),
            (1, "comments-new", /* tr */ "Newest"),
        ] {
            let selected = page.newest == (i == 1);
            if !selected && page.sorts[i].is_none() {
                continue;
            }
            let name = s.tr(label);
            let base = parts::target(&s.look, Say::new(key, &name), false)
                .px(14.)
                .h(32.);
            controls = controls.child(
                tabs::item(
                    &s.look,
                    base,
                    &name,
                    selected,
                    tabs::Kind::Filter,
                    s.wheel.reduced.get(),
                )
                .on_press(move |s: &mut State| {
                    if !selected {
                        request(s, Read::Sort(i == 1))
                    }
                }),
            );
        }
        let mut line = row().w_full().center_y().gap(6.).child(controls);
        if let Some(kind) = recording {
            line = line
                .child(el().grow(1.))
                .child(say(&kind, Type::Label, light.ink2).min_w(0.).shrink());
        }
        head = head.child(line);
    }
    if s.rooms.view.is_some() && !crate::rooms::controls_hidden(s) {
        head = head.child(words(
            &s.tr(/* tr */ "Time links seek for everyone in the room."),
            Type::SecondLine,
            light.ink2,
        ));
    }
    if page.paused {
        head = head.child(words(
            &s.tr(/* tr */ "Comments are paused."),
            Type::Text,
            light.ink2,
        ))
    }
    head.child(super::compose::composer(s, t, page))
}

#[derive(Clone, Copy)]
enum Slot {
    Row(usize),
    More(usize),
}
fn branches(page: &Page, t: &Thread, parent: Option<&str>, out: &mut Vec<Slot>, depth: usize) {
    if depth > 16 {
        return;
    }
    for (i, r) in page
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.parent.as_deref() == parent)
    {
        out.push(Slot::Row(i));
        if t.expanded.contains(&r.id) {
            branches(page, t, Some(&r.id), out, depth + 1);
            if r.more.is_some() {
                out.push(Slot::More(i))
            }
        }
    }
}

fn rows(s: &State, t: &Thread, page: &Page) -> El {
    let mut order = vec![];
    branches(page, t, None, &mut order, 0);
    let keys = Rc::new(order);
    let slots = keys.clone();
    let count = keys.len();
    let generation = s.queue.comments.generation;
    col()
        .key("discussion-rows")
        .w_full()
        .role("list")
        .label(s.tr("Comments"))
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            120.,
            move |_: &State, i| match keys[i] {
                Slot::Row(n) => format!("comment-{generation}-{n}").into(),
                Slot::More(n) => format!("replies-{generation}-{n}").into(),
            },
            move |s: &State, i| {
                let Some(t) = s
                    .queue
                    .comments
                    .thread
                    .as_deref()
                    .filter(|_| s.queue.comments.generation == generation)
                else {
                    return el();
                };
                let Some(page) = &t.page else { return el() };
                match slots[i] {
                    Slot::Row(n) => comment(s, t, page, n, generation),
                    Slot::More(n) => {
                        let id = page.rows[n].id.clone();
                        row().w_full().pl(52.).child(
                            word(
                                s,
                                &format!("more-replies-{n}"),
                                &s.tr(/* tr */ "More replies"),
                            )
                            .on_press(move |s: &mut State| request(s, Read::Replies(id.clone()))),
                        )
                    }
                }
            },
        )
        .virtual_row_set_pos(move |i| Some((i + 1, Some(count))))
        .virtual_overscan(0.6, 0.2)
}

fn comment(s: &State, t: &Thread, page: &Page, n: usize, generation: u64) -> El {
    let r = &page.rows[n];
    let reply = r.parent.is_some();
    let light = s.look.light;
    let mut header = row()
        .center_y()
        .w_full()
        .gap(6.)
        .child(
            say(&r.author, Type::RowTitle, light.ink)
                .min_w(0.)
                .shrink()
                .help_when_truncated(&r.author),
        )
        .child(
            say(
                &caption(&r.when, featherplay_core::i18n::selected()),
                Type::SecondLine,
                light.ink2,
            )
            .min_w(0.)
            .shrink(),
        )
        .child(el().grow(1.));
    let id = r.id.clone();
    header = header.child(
        icon(
            s,
            &format!("comment-menu-{n}"),
            &s.tr("More"),
            Glyph::More,
            On::Never,
        )
        .on_press(move |s: &mut State| {
            if current(s, generation)
                && let Some(t) = s.queue.comments.thread.as_mut()
            {
                t.menu = (t.menu.as_ref() != Some(&id)).then(|| id.clone());
                t.open = None;
            }
        }),
    );
    let mut content = col().grow(1.).min_w(0.).gap(3.).child(header);
    if r.pinned {
        content = content.child(say(
            featherplay_core::tr!("comment" => "Pinned"),
            Type::SecondLine,
            light.ink2,
        ))
    }
    for (show, label) in [
        (r.creator, /* tr */ "Creator"),
        (r.verified, /* tr */ "Verified"),
        (r.heart, /* tr */ "Hearted by the creator"),
    ] {
        if show {
            content = content.child(say(&s.tr(label), Type::SecondLine, light.ink2))
        }
    }
    if !super::compose::editing(s, t, page, r) {
        let long = r.text.chars().count() > 220 || r.text.lines().count() > 5;
        let expanded = t.long.contains(&r.id);
        let mut text = words(&r.text, Type::Text, light.ink)
            .wrap_anywhere()
            .link_menu(false);
        if long && !expanded {
            text = text.max_lines(5)
        }
        let mut spans = Vec::new();
        for (i, link) in r.links.iter().enumerate() {
            if let Destination::Seek(ms) = link.to
                && !can_seek(s, t, ms)
            {
                continue;
            }
            spans.push(rune::Span::new(link.range.start, link.range.end).weight(600.));
            text = text.link(rune::Link::new(link.range.clone(), i.to_string()));
        }
        content = content.child(text.spans(spans).on_link(move |s: &mut State, index, _| {
            if current(s, generation)
                && let Ok(i) = index.parse::<usize>()
            {
                follow(s, n, i)
            }
        }));
        if long {
            let id = r.id.clone();
            let label = if expanded {
                /* tr */
                "Show less"
            } else {
                /* tr */
                "Show more"
            };
            content = content.child(
                word(s, &format!("comment-long-{n}"), &s.tr(label)).on_press(
                    move |s: &mut State| {
                        if current(s, generation)
                            && let Some(t) = s.queue.comments.thread.as_mut()
                            && !t.long.remove(&id)
                        {
                            t.long.insert(id.clone());
                        }
                    },
                ),
            );
        }
        let mut actions = super::compose::actions(s, page, r, n, generation);
        if r.more.is_some()
            || page
                .rows
                .iter()
                .any(|child| child.parent.as_ref() == Some(&r.id))
        {
            let id = r.id.clone();
            let expanded = t.expanded.contains(&id);
            let label = if expanded {
                s.tr(/* tr */ "Hide replies")
            } else if r.replies == "1" {
                s.tr(/* tr */ "1 reply")
            } else if r.replies.is_empty() {
                s.tr(/* tr */ "Replies")
            } else {
                s.tr(/* tr */ "{} replies").replace("{}", &r.replies)
            };
            actions = actions.child(
                word(s, &format!("comment-replies-{n}"), &label)
                    .expanded(expanded)
                    .on_press(move |s: &mut State| {
                        if !current(s, generation) {
                            return;
                        }
                        let Some(t) = s.queue.comments.thread.as_mut() else {
                            return;
                        };
                        if t.expanded.remove(&id) {
                            return;
                        }
                        if t.page
                            .as_ref()
                            .is_some_and(|p| p.rows.iter().any(|c| c.parent.as_ref() == Some(&id)))
                        {
                            t.expanded.insert(id.clone());
                        } else {
                            request(s, Read::Replies(id.clone()))
                        }
                    }),
            );
        }
        content = content.child(actions);
    }
    content = content.child(super::compose::editor(s, t, page, Some(n)));
    if let Some(Read::Replies(id)) = &t.reading
        && id == &r.id
    {
        content =
            content.child(say(&s.tr("Loading…"), Type::SecondLine, light.ink2).role("status"));
    }
    if let Some((read @ Read::Replies(id), reason)) = &t.failed
        && id == &r.id
    {
        content = content
            .child(words(&failure(s, *reason), Type::Text, light.ink2))
            .child(retry(s, read.clone()));
    }
    if t.menu.as_ref() == Some(&r.id) {
        content = content.child(options(s, t, r, n, generation))
    }
    let mut line = row().w_full().gap(10.).px(8.).py(10.);
    if reply {
        line = line.pl(22.).child(el().w(2.).fill(s.look.still))
    }
    let line = line
        .child(pictures::avatar(
            s,
            r.avatar.as_deref(),
            &r.author,
            if reply { 24. } else { 32. },
        ))
        .child(content);
    if reply {
        motion::answers(line, s.wheel.reduced.get())
    } else {
        line
    }
}

fn can_seek(s: &State, t: &Thread, ms: u64) -> bool {
    !crate::rooms::controls_hidden(s)
        && s.rooms
            .view
            .as_ref()
            .is_none_or(|v| v.sitting_out.is_none())
        && !s.crosses()
        && s.lands().is_some_and(|track| track.id == t.target.0)
        && s.landing().is_some_and(|end| ms < end)
}

fn follow(s: &mut State, n: usize, i: usize) {
    let Some(t) = s.queue.comments.thread.as_deref() else {
        return;
    };
    let Some(row) = t.page.as_ref().and_then(|p| p.rows.get(n)) else {
        return;
    };
    let Some(link) = row.links.get(i) else { return };
    match &link.to {
        Destination::Seek(ms) if can_seek(s, t, *ms) => s.seek(*ms),
        Destination::Web(url) => {
            let id = row.id.clone();
            let url = url.to_string();
            if let Some(t) = s.queue.comments.thread.as_mut() {
                t.menu = Some(id);
                t.open = Some(url)
            }
        }
        _ => {}
    }
}

fn options(s: &State, t: &Thread, r: &Comment, n: usize, generation: u64) -> El {
    let mut menu = col()
        .key(format!("comment-options-{n}"))
        .w_full()
        .items_start()
        .gap(8.)
        .py(6.);
    if let Some(url) = t.open.as_deref().and_then(featherplay_ytm::comments::web) {
        let label = s
            .tr(/* tr */ "Open {} in your browser?")
            .replace("{}", url.host_str().unwrap_or_default());
        return menu
            .child(words(&label, Type::Text, s.look.light.ink))
            .child(
                row()
                    .gap(14.)
                    .child(
                        word(s, "cancel-link", &s.tr("Cancel")).on_press(|s: &mut State| {
                            if let Some(t) = s.queue.comments.thread.as_mut() {
                                t.open = None;
                                t.menu = None
                            }
                        }),
                    )
                    .child(
                        word(s, "open-link", &s.tr("Open")).on_press(move |s: &mut State| {
                            if current(s, generation)
                                && let Some(t) = s.queue.comments.thread.as_mut()
                            {
                                t.open = None;
                                t.menu = None;
                                if !cfg!(feature = "probe") {
                                    let _ = featherplay_platform::open::url(url.as_str());
                                }
                            }
                        }),
                    ),
            );
    }
    let link = format!(
        "https://www.youtube.com/watch?v={}&lc={}",
        t.target.0.0, r.id
    );
    for (key, label, value) in [
        ("copy-comment", /* tr */ "Copy text", r.text.clone()),
        ("copy-comment-link", "Copy link", link.clone()),
    ] {
        menu = menu.child(word(s, key, &s.tr(label)).on_press(
            move |s: &mut State, tx: &mut Tx| {
                if current(s, generation) && !cfg!(feature = "probe") {
                    tx.copy_then(value.clone(), |_: &mut State, _, _| {});
                }
            },
        ));
    }
    for (key, label, url) in [
        (
            "show-comment",
            /* tr */ "Open comment on YouTube",
            Some(link.clone()),
        ),
        (
            "report-comment",
            /* tr */ "Report on YouTube",
            Some(link),
        ),
        (
            "show-author",
            /* tr */ "Open channel on YouTube",
            r.channel
                .as_ref()
                .map(|id| format!("https://www.youtube.com/channel/{id}")),
        ),
    ] {
        if let Some(url) = url {
            menu = menu.child(word(s, key, &s.tr(label)).on_press(move |s: &mut State| {
                if current(s, generation)
                    && let Some(t) = s.queue.comments.thread.as_mut()
                {
                    t.open = Some(url.clone())
                }
            }));
        }
    }
    super::compose::own(s, t, r, generation, menu)
}
