use super::{Failure, Page, Read, State, Thread, current, pictures, request};
use crate::queue::Room;
use crate::ui::{
    motion,
    parts::{
        self, Glyph, Inks, Say,
        button::{self, On, Spot},
        list, say, tabs, words,
    },
    scroll,
    tokens::{Type, height, space},
};
use featherplay_core::model::VideoType;
use featherplay_ytm::comments::{Comment, Destination};
use rune::{El, GrowthSpec, Tx, col, el, row};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

pub(super) fn word(s: &State, key: &str, name: &str) -> El {
    word_button(s, Say::new(key, name))
}
pub(super) fn word_button(s: &State, say: Say<'_>) -> El {
    button::words(Inks::lit(&s.look), &s.look, say, false).focus_ring(2., 4., s.look.light.ink)
}

pub(super) fn action(s: &State, say: Say<'_>) -> El {
    let light = s.look.light;
    button::quiet(&s.look, say)
        .h(height::TAB)
        .focus_ring(2., 2., light.ink)
        .child(parts::say(say.name, Type::Button, light.ink2).group_color(light.ink))
}

pub(super) fn disclosure(s: &State, say: Say<'_>, expanded: bool) -> El {
    action(s, say)
        .pr(button::ARROW_END)
        .fill(if expanded {
            s.look.tone
        } else {
            rune::Color::TRANSPARENT
        })
        .child(motion::Arrow::new(16.).turn(
            s.look.light.ink2,
            expanded,
            s.wheel.reduced.get(),
            motion::TURN,
        ))
        .expanded(expanded)
}

pub(super) fn icon(s: &State, say: Say<'_>, glyph: Glyph, on: On) -> El {
    button::marked(
        &s.look,
        Inks::lit(&s.look),
        Spot::Row,
        say,
        on,
        |size, ink| {
            let (outline, fill) = match glyph {
                Glyph::ThumbUp | Glyph::Approved => (Glyph::ThumbUp, Glyph::Approved),
                Glyph::ThumbDown | Glyph::Disliked => (Glyph::ThumbDown, Glyph::Disliked),
                _ => return glyph.el(size, ink),
            };
            let mark = fill
                .el(size, if say.live() { s.look.light.ink } else { ink })
                .absolute(0., 0.);
            outline
                .el(size, ink)
                .child(motion::lit(mark, on == On::Icon, s.wheel.reduced.get()))
        },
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
    word(s, "comments-retry", &s.tr("Try again")).on_press(move |s: &mut State| {
        if matches!(&*s.source(), super::Source::Unreachable) {
            // Account recovery replaces the source and sync reads the visible thread.
            s.send(featherplay_controller::controller::Action::Reconnect);
        } else {
            request(s, read.clone());
        }
    })
}

fn retry_for(s: &State, read: &Read, reason: Failure) -> Option<El> {
    (!matches!(
        reason,
        Failure::Disabled | Failure::Restricted | Failure::Unavailable
    ))
    .then(|| retry(s, read.clone()))
}

pub(in crate::queue) fn view(s: &State, room: Room) -> El {
    let d = &s.queue.comments;
    let panel = room.width + 2. * room.margin;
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
        list = list.child(motion::answers(
            head(s, t, Some(page), panel),
            s.wheel.reduced.get(),
        ));
        if let Some((read, reason)) = &t.failed
            && !matches!(read, Read::Replies(_))
            && !crate::menus::comment_question(s).is_some_and(|q| q.defer_error())
        {
            list = list.child(
                empty(s, &failure(s, *reason), retry_for(s, read, *reason))
                    .key("comments-read-error"),
            );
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
                row().w_full().center().py(8.).child(
                    action(s, Say::new("comments-more", &s.tr("Load more")))
                        .on_press(|s: &mut State| request(s, Read::Next)),
                ),
            );
        }
    } else if let Some((_, f)) = &t.failed {
        let again = retry_for(s, &Read::First, *f);
        list = list.child(empty(s, &failure(s, *f), again));
    } else {
        list = list.child(loading(s, t, panel));
    }
    let list = list.child(
        el().key("comments-end")
            .w_full()
            .h(room.end + 8.)
            .a11y_hidden(),
    );
    let place = if d.compose.alternate_place {
        "discussion-b"
    } else {
        "discussion-a"
    };
    let list = col().key(place).w_full().grow(1.).min_h(0.).child(list);
    if s.wheel.reduced.get() {
        list
    } else {
        motion::swap(list)
    }
}

const FACE: f32 = 32.;
const GAP: f32 = 10.;
const INSET: f32 = 8.;
pub(super) const TEXT_EDGE: f32 = FACE + GAP;
const BODY: f32 = INSET + TEXT_EDGE;

fn entry(reply: bool) -> El {
    row()
        .w_full()
        .gap(GAP)
        .padding(INSET)
        .pl(if reply { BODY } else { INSET })
}

fn loading(s: &State, t: &Thread, width: f32) -> El {
    let bar = |w, h| list::bar(&s.look, w, h).max_w_full();
    // An unknown paragraph can wrap differently. Keep the first baseline and
    // reserve a full line for actions, whatever the length of the estimate.
    let rows = [
        (82., 2, 112.),
        (62., 4, 225.),
        (74., 1, 198.),
        (90., 2, 152.),
    ]
    .map(|(author, lines, end)| {
        let text = col()
            .grow(1.)
            .min_w(0.)
            .pt(11.)
            .pb(43.)
            .child(
                row()
                    .gap(6.)
                    .child(bar(author, 10.))
                    .child(bar(60., 10.).shrink()),
            )
            .child(
                col()
                    .w_full()
                    .pt(18.)
                    .gap(9.)
                    .children((1..lines).map(|_| bar(0., 11.).w_full()))
                    .child(bar(end, 11.)),
            );
        entry(false)
            .child(bar(FACE, FACE).radius(FACE / 2.))
            .child(text)
    });
    let content = col()
        .w_full()
        .inert()
        .a11y_hidden()
        .child(head(s, t, None, width))
        .children(rows);
    motion::placeholder(
        col()
            .key("comments-loading")
            .role("status")
            .label(s.tr("Loading…"))
            .w_full()
            .child(content),
        s.wheel.reduced.get(),
    )
}
fn empty(s: &State, text: &str, action: Option<El>) -> El {
    let status = col()
        .key("comments-status")
        .role("status")
        .label(text)
        .w_full()
        .center()
        .gap(12.)
        .py(28.)
        .px(12.)
        .child(words(text, Type::Text, s.look.light.ink2).align(rune::Align::Center))
        .children(action);
    motion::answers(status, s.wheel.reduced.get())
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
    if let Some((count, unit @ ("Comment" | "Comments"))) = raw.split_once(' ')
        && count.starts_with(|c: char| c.is_ascii_digit())
        && count.bytes().all(|c| c.is_ascii_digit() || c == b',')
    {
        return format!("{count} {}", unit.to_ascii_lowercase());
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

/// How many replies the button under a comment names. The service's own number is
/// from before a change made here, so a whole conversation is counted then.
fn replies(page: &Page, to: &Comment, changed: bool) -> String {
    let below = || {
        page.rows
            .iter()
            .filter(|r| r.parent.as_ref() == Some(&to.id))
    };
    if changed && to.more.is_none() && below().all(|r| r.more.is_none()) {
        return below().count().to_string();
    }
    to.replies.clone()
}

#[test]
fn a_conversation_changed_here_is_counted_again() {
    let row = |id: &str, parent: Option<&str>| Comment {
        id: id.into(),
        parent: parent.map(str::to_owned),
        replies: if parent.is_none() { "2" } else { "" }.into(),
        ..Comment::default()
    };
    let rows = vec![row("a", None), row("b", Some("a")), row("c", None)];
    let page = Page {
        rows,
        ..Page::default()
    };
    assert_eq!(replies(&page, &page.rows[0], false), "2");
    assert_eq!(replies(&page, &page.rows[0], true), "1");
}

#[test]
fn only_known_service_captions_change_in_portuguese() {
    assert_eq!(caption("8,708 Comments", "en"), "8,708 comments");
    assert_eq!(caption("1 Comment", "en"), "1 comment");
    assert_eq!(caption("New Comments", "en"), "New Comments");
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

fn total(t: &Thread, page: &Page, locale: &str) -> String {
    // A confirmed change can precede the next header. Only count a complete
    // discussion locally. A page or a collapsed thread may hide other rows.
    if (!t.posted.is_empty() || !t.removed.is_empty())
        && t.previous.is_empty()
        && page.more.is_none()
        && page.rows.iter().all(|r| r.more.is_none())
    {
        return match page.rows.len() {
            1 => caption("1 comment", locale),
            n => caption(&format!("{n} comments"), locale),
        };
    }
    caption(&page.count, locale)
}

fn head(s: &State, t: &Thread, page: Option<&Page>, width: f32) -> El {
    let light = s.look.light;
    let narrow = width < 390.;
    let resting = |item: El| {
        if page.is_some() {
            item
        } else {
            item.opacity(0.68)
        }
    };
    let mut line = row().w_full().center_y().gap(6.).h(32.);
    if page.is_none_or(|p| p.sorts.iter().any(Option::is_some)) {
        let mut controls = parts::choice::filters(row()).label(s.tr("Sort by")).gap(6.);
        for (i, key, label) in [
            (0, "comments-top", /* tr */ "Top"),
            (1, "comments-new", /* tr */ "Newest"),
        ] {
            let newest = i == 1;
            let showing = page.is_some_and(|p| p.newest) == newest;
            if !showing && page.is_some_and(|p| p.sorts[i].is_none()) {
                continue;
            }
            // The choice moves with the press. A failed read moves it back.
            let selected = match t.reading {
                Some(Read::Sort(order)) => order == newest,
                _ => showing,
            };
            let name = s.tr(label);
            let base = parts::target(&s.look, Say::new(key, &name), false)
                .px(if width < 326. {
                    6.
                } else if narrow {
                    9.
                } else {
                    14.
                })
                .h(32.);
            let chip = tabs::filter(&s.look, base, &name, selected, s.wheel.reduced.get());
            controls = controls.child(chip.on_press(move |s: &mut State| {
                if !selected {
                    request(s, Read::Sort(newest))
                }
            }));
        }
        line = line.child(resting(controls));
    }
    line = line.child(el().grow(1.));
    if let Some(page) = page {
        let count = total(t, page, featherplay_core::i18n::selected());
        if let Some(track) = s.current() {
            let kind = s.tr(match track.video_type {
                VideoType::Episode => "Episode",
                VideoType::MusicVideo | VideoType::UserVideo => "Video",
                _ => "Song",
            });
            let recording = format!("{kind} · {}", track.display_title());
            let short = count
                .split_whitespace()
                .next()
                .filter(|n| n.starts_with(|c: char| c.is_ascii_digit()));
            let label = if narrow {
                short.unwrap_or(&count)
            } else {
                &count
            };
            if !page.rows.is_empty() && !label.is_empty() {
                line = line.child(
                    crate::ui::figures::label(label, Type::Label, light.ink2)
                        .key("comments-count")
                        .role("status")
                        .label(&count)
                        .description(&recording)
                        .help(&recording)
                        .focusable(true)
                        .focus_ring(2., 4., light.ink)
                        .min_w(0.)
                        .shrink(),
                );
            }
        }
    } else {
        line = line.child(list::bar(&s.look, if narrow { 24. } else { 82. }, 10.).shrink());
    }
    let refresh = icon(
        s,
        Say::new("comments-refresh", &s.tr("Refresh")),
        Glyph::Refresh,
        On::Never,
    )
    .busy(t.reading.is_some())
    .on_press(|s: &mut State| request(s, Read::Refresh));
    let mut head = col()
        .key("discussion-head")
        .w_full()
        .gap(12.)
        .px(INSET)
        .pt(10.)
        .pb(4.)
        .child(line.child(resting(refresh)));
    let Some(page) = page else {
        return head.child(super::compose::rest(s, None));
    };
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
    head.child(super::compose::composer(s, t, page, narrow))
}

#[derive(Clone, Copy)]
enum Slot {
    Row(usize, u64),
    More(usize, u64),
}
// Keep surviving rows and their editor heights mounted through a post or
// deletion, without putting service IDs in the tree.
pub(super) fn identity(video: &str, id: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    (video, id).hash(&mut hash);
    hash.finish()
}
pub(super) fn body_key(video: &str, id: &str) -> String {
    format!("comment-body-{}", identity(video, id))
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
        let id = identity(&t.target.0.0, &r.id);
        out.push(Slot::Row(i, id));
        if t.expanded.contains(&r.id) {
            branches(page, t, Some(&r.id), out, depth + 1);
            if r.more.is_some() {
                out.push(Slot::More(i, id))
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
    // Virtual rows may appear several frames after a sort. Keep their ink
    // together until an edit changes the count. Zero denotes individual edits
    // for the rest of this order (an empty page never calls rows).
    let reveal = &t.reveal;
    if reveal.get().is_none_or(|(newest, _)| newest != page.newest) {
        reveal.set(Some((page.newest, count)));
    }
    let replacing = reveal.get() == Some((page.newest, count));
    if !replacing {
        reveal.set(Some((page.newest, 0)));
    }
    let rows = col()
        .key(if page.newest {
            "discussion-newest"
        } else {
            "discussion-top"
        })
        .w_full()
        .role("list")
        .label(s.tr("Comments"))
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            120.,
            move |_: &State, i| match keys[i] {
                Slot::Row(_, id) => format!("comment-{id}").into(),
                Slot::More(_, id) => format!("replies-{id}").into(),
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
                    Slot::Row(n, id) => motion::discussion_row(
                        comment(s, t, page, n, id, generation),
                        replacing,
                        s.wheel.reduced.get(),
                    ),
                    Slot::More(n, _) => {
                        let id = page.rows[n].id.clone();
                        let label = s.tr(/* tr */ "More replies");
                        row().w_full().pl(BODY - space::ROW_REACH).child(
                            action(s, Say::new(&format!("more-replies-{n}"), &label))
                                .label(format!("{label} · {}", page.rows[n].author))
                                .on_press(move |s: &mut State| {
                                    request(s, Read::Replies(id.clone()))
                                }),
                        )
                    }
                }
            },
        )
        .virtual_row_set_pos(move |i| Some((i + 1, Some(count))))
        .virtual_overscan(0.6, 0.2);
    if s.wheel.reduced.get() {
        rows
    } else {
        motion::swap(rows)
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn sorting_reveals_the_first_two_comments_in_their_final_places_together() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-comments", true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = crate::probe::mount(s, (480., 720.));
    crate::probe::ceilings::settle(&mut rt);
    rt.click("comments-new");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while rt.presented("discussion-newest").is_none() {
        assert!(std::time::Instant::now() < until, "no sorted list");
        rt.frame(1. / 120.);
    }
    rt.step_headless(0.06);
    let rows = |rt: &rune::Runtime<State>| {
        let t = rt.state.queue.comments.thread.as_ref().unwrap();
        [0, 1].map(|i| {
            let id = &t.page.as_ref().unwrap().rows[i].id;
            rt.presented(&body_key(&t.target.0.0, id)).unwrap()
        })
    };
    let early = rows(&rt);
    let page = rt
        .state
        .queue
        .comments
        .thread
        .as_ref()
        .unwrap()
        .page
        .as_ref()
        .unwrap();
    assert_eq!(
        page.rows
            .iter()
            .map(|r| r.when.as_str())
            .collect::<Vec<_>>(),
        [
            "yesterday",
            "2 days ago",
            "3 days ago",
            "4 days ago",
            "last week"
        ]
    );
    assert!((early[0].1 - early[1].1).abs() < 0.05, "{early:?}");
    crate::probe::ceilings::settle(&mut rt);
    for ((at, ink), (end, _)) in early.into_iter().zip(rows(&rt)) {
        assert!(
            ink > 0.4 && (at[1] - end[1]).abs() < 0.5,
            "{at:?} at {ink} heading to {end:?}"
        );
    }
}

fn comment(s: &State, t: &Thread, page: &Page, n: usize, row_id: u64, generation: u64) -> El {
    let r = &page.rows[n];
    let reply = r.parent.is_some();
    let light = s.look.light;
    let when = if let Some(sent) = super::compose::status(s, t, r) {
        motion::answers(
            say(&sent, Type::SecondLine, light.ink2)
                .key(format!("comment-sent-{n}"))
                .role("status"),
            s.wheel.reduced.get(),
        )
    } else {
        motion::answers(
            say(
                &caption(&r.when, featherplay_core::i18n::selected()),
                Type::SecondLine,
                light.ink2,
            )
            .key("comment-time"),
            s.wheel.reduced.get(),
        )
    };
    let pending = matches!(&t.reading, Some(Read::Replies(to)) if *to == r.id);
    // Use the spare space after the date. Even a slow read should never
    // move the thread once for the status and again for the replies.
    let status = pending.then(|| {
        motion::waiting(
            say(&s.tr("Loading…"), Type::SecondLine, light.ink2)
                .role("status")
                .min_w(0.)
                .shrink(),
        )
    });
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
        .child(when.min_w(0.).shrink())
        .child(row().w(0.).grow(1.).min_w(0.).children(status));
    let id = r.id.clone();
    let button = format!("comment-menu-{n}");
    let marked = super::compose::marked(s, t, &r.id);
    let open = crate::menus::comment_open(s, generation, &id)
        || marked && crate::menus::comment_question(s).is_some_and(|q| q.deleting());
    let more = icon(
        s,
        Say::new(&button, &format!("{} · {}", s.tr("More"), r.author)),
        Glyph::More,
        if open { On::Tone } else { On::Never },
    );
    let more = if open {
        more
    } else {
        parts::revealed(s, more, &format!("more-{row_id}"))
    };
    header = header.child(more.on_press(move |s: &mut State, tx: &mut Tx| {
        if current(s, generation) {
            crate::menus::open_comment(s, tx, generation, id.clone(), button.clone());
        }
    }));
    let mut content = col()
        .key(format!("comment-body-{row_id}"))
        .grow(1.)
        .min_w(0.)
        .gap(3.)
        .child(header);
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
        let short = 5. * Type::Text.style().line_height;
        let fold = (long && !s.wheel.reduced.get()).then(|| format!("paragraph-{row_id}"));
        // Keep the remaining lines behind the moving edge until the native
        // five-line clamp can take over without leaving a blank paragraph.
        // Reading a height builds the whole page again when the row first
        // appears. One that nobody has unfolded keeps to its five lines.
        let unfolded = expanded || t.unfolded.contains(&r.id);
        let closing = !expanded
            && unfolded
            && fold.as_ref().is_some_and(|key| {
                rune::memo::layout_with(key, move |r| r[3] > short + 0.1) == Some(true)
            });
        let mut text = words(&r.text, Type::Text, light.ink)
            .wrap_anywhere()
            .link_menu(false);
        if long && !expanded && !closing {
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
        let body = text
            .key("comment-text")
            .spans(spans)
            .on_link(move |s: &mut State, index, _| {
                if current(s, generation)
                    && let Ok(i) = index.parse::<usize>()
                {
                    follow(s, n, i)
                }
            });
        let body = motion::answers(body, s.wheel.reduced.get());
        content = content.child(if let Some(key) = fold {
            let body_height = format!("{key}-text");
            let height =
                unfolded.then(|| rune::memo::layout_with(&body_height, |r| r[3]).unwrap_or(short));
            let body = col().key(body_height).w_full().shrink_by(0.).child(body);
            let room = col().key(key).w_full().clip_y();
            match height {
                Some(height) => {
                    let height = if expanded { height } else { height.min(short) };
                    motion::fits(room.child(body), height, false)
                }
                None => motion::fits_most(room, body, short),
            }
        } else {
            body
        });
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
                row().w_full().child(
                    action(s, Say::new(&format!("comment-long-{n}"), &s.tr(label)))
                        .ml(-space::ROW_REACH)
                        .label(format!("{} · {}", s.tr(label), r.author))
                        .expanded(expanded)
                        .on_press(move |s: &mut State| {
                            if current(s, generation)
                                && let Some(t) = s.queue.comments.thread.as_mut()
                                && !t.long.remove(&id)
                            {
                                t.long.insert(id.clone());
                                t.unfolded.insert(id.clone());
                            }
                        }),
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
            let expanded = t.expanded.contains(&id) || pending;
            let changed = !t.posted.is_empty() || !t.removed.is_empty();
            let replies = replies(page, r, changed);
            let hide = s.tr(/* tr */ "Hide replies");
            let show = if replies == "1" {
                s.tr(/* tr */ "1 reply")
            } else if replies.is_empty() {
                s.tr(/* tr */ "Replies")
            } else {
                s.tr(/* tr */ "{} replies").replace("{}", &replies)
            };
            // Wrap on the longer label so a second press lands in the same place.
            let wide = |name| parts::slots::wide(name, Type::Button.style(), 0.);
            let room =
                wide(&show).max(wide(&hide)) + space::ROW_REACH + 4. + 16. + button::ARROW_END;
            let label = if expanded { hide } else { show };
            let key = format!("comment-replies-{n}");
            let toggle = disclosure(s, Say::new(&key, &label), expanded)
                .label(format!("{label} · {}", r.author))
                .busy(pending)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if !current(s, generation) {
                        return;
                    }
                    tx.keep_on_screen(key.clone());
                    let Some(t) = s.queue.comments.thread.as_mut() else {
                        return;
                    };
                    if t.expanded.remove(&id) {
                        if matches!(&t.reading, Some(Read::Replies(to)) if *to == id) {
                            s.queue.comments.cancel_read();
                        }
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
                });
            actions = actions.child(row().min_w(room).child(toggle));
        }
        content = content.child(motion::answers(
            actions.key("comment-actions"),
            s.wheel.reduced.get(),
        ));
    }
    content = content
        .child(super::compose::editor(s, t, page, Some(n)))
        .children(super::compose::problem(s, t, page, Some(r)));
    let deferred = crate::menus::comment_question(s).filter(|q| q.defer_error());
    if let Some((read @ Read::Replies(id), reason)) = &t.failed
        && id == &r.id
        && deferred.is_none()
    {
        content = content
            .child(words(&failure(s, *reason), Type::Text, light.ink2))
            .children(retry_for(s, read, *reason));
    }
    if let Some((id, url)) = &t.open
        && id == &r.id
    {
        content = content.child(motion::answers(
            link_prompt(s, url, generation),
            s.wheel.reduced.get(),
        ))
    }
    motion::row(entry(reply).hover_group())
        .child(super::compose::wash(s, marked))
        .child(pictures::avatar(
            s,
            r.avatar.as_deref(),
            &r.author,
            if reply { 24. } else { FACE },
        ))
        .child(content)
}

fn can_seek(s: &State, t: &Thread, ms: u64) -> bool {
    !crate::rooms::controls_hidden(s)
        && s.rooms
            .view
            .as_ref()
            .is_none_or(|v| v.sitting_out.is_none())
        && !s.crosses()
        && s.lands()
            .is_some_and(|track| !track.is_live() && track.id == t.target.0)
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
                t.open = Some((id, url))
            }
        }
        _ => {}
    }
}

fn link_prompt(s: &State, url: &str, generation: u64) -> El {
    let menu = col()
        .key("comment-link-prompt")
        .w_full()
        .items_start()
        .gap(8.)
        .py(6.);
    if let Some(url) = featherplay_ytm::comments::web(url) {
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
                            }
                        }),
                    )
                    .child(
                        word(s, "open-link", &s.tr("Open")).on_press(move |s: &mut State| {
                            if current(s, generation)
                                && let Some(t) = s.queue.comments.thread.as_mut()
                            {
                                t.open = None;
                                if !cfg!(feature = "probe") {
                                    let _ = featherplay_platform::open::url(url.as_str());
                                }
                            }
                        }),
                    ),
            );
    }
    menu
}

pub(crate) fn options(
    s: &State,
    generation: u64,
    id: &str,
) -> Option<(String, String, Vec<Option<El>>)> {
    use crate::{menus, ui::Icon};
    if !super::has_row(s, generation, id) {
        return None;
    }
    let t = s.queue.comments.thread.as_deref()?;
    let r = t.row(id)?;
    let mut menu = super::compose::manage(s, t, r, generation);
    let link = format!(
        "https://www.youtube.com/watch?v={}&lc={}",
        t.target.0.0, r.id
    );
    for (key, label, value, icon) in [
        (
            "copy-comment",
            /* tr */ "Copy text",
            r.text.clone(),
            Icon::Copy,
        ),
        ("copy-comment-link", "Copy link", link.clone(), Icon::Link),
    ] {
        menu.push(Some(
            menus::comment_action(s, key, &s.tr(label), icon).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    menus::close(s);
                    if current(s, generation) && !cfg!(feature = "probe") {
                        tx.copy_then(value.clone(), |_: &mut State, _, _| {});
                    }
                },
            ),
        ));
    }
    menu.push(None);
    for (key, label, url, icon) in [
        (
            "show-comment",
            /* tr */ "Open comment on YouTube",
            Some(link.clone()),
            Icon::Open,
        ),
        (
            "report-comment",
            /* tr */ "Report on YouTube",
            Some(link),
            Icon::Block,
        ),
        (
            "show-author",
            /* tr */ "Open channel on YouTube",
            r.channel
                .as_ref()
                .map(|id| format!("https://www.youtube.com/channel/{id}")),
            Icon::Person,
        ),
    ] {
        if let Some(url) = url {
            let id = r.id.clone();
            menu.push(Some(
                menus::comment_action(s, key, &s.tr(label), icon).on_press(move |s: &mut State| {
                    menus::close(s);
                    if current(s, generation)
                        && let Some(t) = s.queue.comments.thread.as_mut()
                    {
                        t.open = Some((id.clone(), url.clone()))
                    }
                }),
            ));
        }
    }
    Some((r.author.clone(), r.text.clone(), menu))
}
