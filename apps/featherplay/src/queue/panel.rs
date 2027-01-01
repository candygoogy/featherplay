//! What Up next holds: the tabs, where the songs come from, the song that
//! plays, and the list of the coming ones. `stage` places it.
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{
    Change, PlayerState, PlayingFrom, QueueAction, QueueInfo,
};
use featherplay_core::model::{RepeatMode, Track};
use featherplay_core::player::More;
use featherplay_core::text::plain;
use featherplay_core::{tr, trn};
use rune::{Cx, El, GrowthSpec, Tx, col, el, row};

use super::song::{Song, song};
use super::{Edit, Tab, drops, open_source, parts, picks, related, tab, travel};
use crate::State;
use crate::prepare;
use crate::ui::motion::answers;
use crate::ui::parts::button::words;
use crate::ui::parts::choice::{Turn, switch};
use crate::ui::parts::{Can, Inks, Say, button, felt, list, say, target};
use crate::ui::times::minutes;
use crate::ui::tokens::Type;
use crate::ui::{motion, scroll};

pub(crate) const ROW: f32 = 48.;
const TABS: f32 = 36.;
pub(super) const HEAD: f32 = 58.;
/// The song that plays.
pub(super) const CURRENT: f32 = 52.;
/// The name of a part of the list.
pub(super) const PART: f32 = 38.;
/// The line that leads to the earlier songs.
pub(super) const EARLIER: f32 = 28.;

/// The room Up next has, inside its margins.
#[derive(Clone, Copy)]
pub(crate) struct Room {
    pub width: f32,
    pub height: f32,
    /// Between its sides and the surface's.
    pub margin: f32,
    /// What the player bar takes of its foot, and a little more. A list runs on
    /// there, and its last row can be scrolled clear of it.
    pub end: f32,
    /// How far above its foot a list begins to fade.
    pub fade: f32,
}

impl State {
    pub(crate) fn previous_song(&self, revision: u64, index: usize) -> Option<&Track> {
        if !self.queue_visible() || tab(self) != Tab::UpNext || crate::lyrics::immersive(self) {
            return None;
        }
        self.queue.previous.shown(index, revision)
    }

    pub(crate) fn panel_song(&self, related: bool, index: usize) -> Option<&Track> {
        if !self.queue_visible() || crate::lyrics::immersive(self) {
            return None;
        }
        match tab(self) {
            Tab::Related if related => related::rows(self)?.get(index),
            Tab::UpNext if !related => self.player.as_ref()?.upcoming.get(index),
            _ => None,
        }
    }
}

pub(crate) fn view(s: &State, cx: &mut Cx<State>, room: Room) -> El {
    let source = s.source();
    let (key, contents) = match tab(s) {
        Tab::UpNext => ("up-next-pane", up_next(s, source, room)),
        Tab::Related => ("related-pane", recommendations(s, source, room)),
        Tab::Comments => ("comments-pane", super::comments::view(s, room)),
        Tab::Details if crate::browse::listening::episode(s) => (
            "notes-pane",
            parts(s).name(crate::browse::listening::view(
                s,
                true,
                s.look.light.ink,
                room.end,
            )),
        ),
        Tab::Details => (
            "lyrics-pane",
            // The words end above the bar.
            parts(s).name(crate::lyrics::side(s, cx, room.width).pb((room.end - 8.).max(0.))),
        ),
    };
    let pane = col().key(key).w_full().grow(1.).min_h(0.).child(contents);
    col()
        .key("queue-content")
        .on_hover_change(|s: &mut State, over, _| s.controls.queue_tip = over)
        .on_unmount(|s: &mut State, _| s.controls.queue_tip = false)
        .size(room.width, room.height)
        .child(parts(s).name(super::tabs::view(s, room.width)))
        .child(motion::pane(pane, s.wheel.reduced.get()))
        .children(travel::back(s, room.end))
}

pub(crate) fn card(s: &State) -> bool {
    s.queue_sheet_open() || s.page.is_stage()
}

pub(crate) fn in_list(s: &State, list: &str, row: El) -> El {
    if card(s) {
        crate::ui::parts::menu::virtual_row(row, list, None)
    } else {
        row
    }
}

fn up_next(s: &State, source: Arc<Source>, room: Room) -> El {
    let look = &s.look;
    let coming = s.player.as_ref().map_or(0, |p| p.upcoming.len());
    s.queue.making.drawn();
    let head = picks::head(s, &source).unwrap_or_else(|| header(s, &source));
    let mut songs = col().key("queue-songs").w_full().grow(1.).min_h(0.);
    let current = s
        .current()
        .map(|track| song(s, Song::Current(s.queue.revision), track, &source));
    // In a short window the song that plays goes with the list, so that the
    // next ones stay in reach.
    let (tuning, tuning_height) = super::tuning::view(s, room.width);
    let above = TABS + HEAD + CURRENT + tuning_height;
    let pinned = room.height - room.end >= above + 3. * ROW;
    let mut list = scroll(travel::UP_NEXT)
        .w_full()
        .clip_fade(0., 6., 0., room.fade)
        .scroll_margin(room.end + 8.);
    list = crate::wheel::past_bar(s, list, room.end);
    let mut top = above;
    if pinned {
        songs = songs.children(current);
    } else {
        top -= CURRENT;
        list = list.children(current);
    }
    if !s.queue.previous.tracks.is_empty() {
        list = list.child(s.queue.making.earlier(previous(s, &source)));
    }
    let more = more(s);
    if coming == 0 {
        list = list.child(more.unwrap_or_else(|| nothing(s)));
    } else {
        // Give a new scroll view its height before it picks its first rows.
        // On resize a queue that fits can skip measuring the old window again.
        let height = (room.height - top).max(0.);
        list = list.h(height);
        let keep = if s.scene.rise().moving() && !s.scene.rise().open() {
            // While the song closes, allow for a partial row at each edge.
            (room.height / ROW).ceil() as usize + 1
        } else {
            (height / ROW).ceil() as usize
        };
        // Position keys keep edits from moving the viewport. The inner
        // controls are keyed by entry so a press can't transfer to a
        // replacement song (including a second copy of the same recording).
        let source = source.clone();
        let rows = col()
            .key("queue-rows")
            .role("list")
            .label(s.tr("Up next"))
            .focus_group()
            .focus_group_memory(true)
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                coming,
                ROW,
                |_: &State, i| upcoming_slot(i).into(),
                move |s: &State, i| upcoming(s, i, &source),
            )
            // Queue rows also mount their menus and drag targets. Keep
            // about a fifth of a viewport ready on either side while moving.
            .virtual_overscan(0.18, 0.02)
            .virtual_keep_mounted_up_to(keep)
            // Rune only checks the slot keys here. Even an insertion at the
            // front adds a new slot at the end.
            .virtual_rows_version(())
            .virtual_rows_append_only();
        list = list.child(prepare::List::Upcoming.watch(rows));
        // A list that ends says what comes then.
        let player = s.player.as_deref();
        let ends = |p: &PlayerState| !p.radio || p.repeat == RepeatMode::All;
        if player.is_some_and(|p| ends(p) && p.queue.autoplay.is_empty()) && !s.following() {
            // It follows the last row, wherever that is on its way.
            list = list.child(s.queue.making.after(coming, autoplay(s)));
        }
        list = list.children(more.map(|more| s.queue.making.after(coming, more)));
    }
    let end = el().w_full().h(room.end).a11y_hidden();
    if card(s) {
        list = crate::ui::parts::menu::guarded(list);
    }
    let rail = room.height - top - room.end;
    let below = col()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .child(list.child(end))
        .child(travel::mark(
            s,
            travel::UP_NEXT,
            room.width,
            room.margin,
            rail,
        ));
    let songs = travel::placed(songs.child(drops::lit(s, below)));
    let songs = drops::on_list(songs, pinned);
    let pane = col()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .child(head)
        .child(tuning)
        .child(songs);
    pane.color(look.light.ink)
}

/// Why nothing comes next, and what would change that.
fn ends_with_episode(s: &State) -> bool {
    crate::controls::order::is_episode(
        s.player
            .as_ref()
            .and_then(|p| p.upcoming.last().or(p.current.as_ref())),
    )
}

fn nothing(s: &State) -> El {
    let look = &s.look;
    let playing = s.current().is_some();
    let label = s.tr("Nothing up next");
    // Only what helps as things are.
    let station = s.live().is_some();
    let again = again(s).filter(|_| !station);
    let radio = s.player.as_ref().is_some_and(|p| p.radio);
    let offers = playing
        && !station
        && !ends_with_episode(s)
        && !s.following()
        && !radio
        && again.is_none()
        && !s.settings.autoplay;
    let line = if s.following() {
        tr!("Only {} can change this", crate::rooms::host_name(s)).to_string()
    } else if let Some(again) = again.filter(|_| playing) {
        again
    } else if ends_with_episode(s) {
        s.tr("Playback stops after this episode.")
    } else if offers {
        s.tr(
            /* tr */ "Autoplay goes on with similar songs when a list ends.",
        )
    } else {
        s.tr(/* tr */ "Add a song with Play next or Add to queue.")
    };
    let act = if offers {
        let label = s.tr(/* tr */ "Turn on autoplay");
        button::pill(look, Say::new("queue-autoplay-on", &label), false, None)
            .on_press(toggle_autoplay)
    } else {
        el()
    };
    let nothing = row()
        .w_full()
        .pl(if playing { super::song::TITLE_X } else { 8. })
        .pr(8.)
        .pt(24.)
        .child(list::empty(look, &label, &line, act).shrink().min_w(0.));
    answers(nothing.key("queue-nothing"), s.wheel.reduced.get())
}

/// The last line, while more songs are on their way or when they did not come.
fn more(s: &State) -> Option<El> {
    let player = s.player.as_ref().filter(|_| !s.following())?;
    let failed = match player.queue.more {
        More::Nothing => return None,
        More::Loading => false,
        More::Failed => true,
    };
    Some(if failed {
        let again = s.tr("Try again");
        let again = button::pill(&s.look, Say::new("queue-more", &again), false, None);
        let words = s.tr(/* tr */ "Couldn't load more songs");
        status(
            s,
            &words,
            Some(again.on_press(|s: &mut State| {
                let source = s.source();
                s.edit_queue(QueueAction::More, source);
            })),
        )
    } else {
        loading(s, "queue-loading", 1, super::song::ENDS[0])
    })
}

fn loading(s: &State, key: &str, count: usize, end: f32) -> El {
    let place = |i| list::queue_place(&s.look, i, super::song::COVER, ROW, end);
    let rows = col()
        .key(key)
        .w_full()
        .role("status")
        .label(s.tr("Loading…"))
        .children((0..count).map(place));
    motion::placeholder(rows, s.wheel.reduced.get())
}

/// One line in place of songs.
fn status(s: &State, words: &str, act: Option<El>) -> El {
    row()
        .w_full()
        .h(56.)
        .gap(8.)
        .px(8.)
        .center_y()
        .child(say(words, Type::Text, s.look.light.ink2).grow(1.).min_w(0.))
        .children(act)
}

fn toggle_autoplay(s: &mut State) {
    let on = !s.settings.autoplay;
    crate::preferences::save(s, Change::Autoplay(on));
}

fn recommendations(s: &State, source: Arc<Source>, room: Room) -> El {
    let look = &s.look;
    let mut content = col().w_full().grow(1.).min_h(0.);
    let Some(seed) = s.current() else {
        let hint = s.tr(/* tr */ "Play a song to see similar songs here");
        return content.child(status(s, &hint, None));
    };
    if related::unrequested(s) {
        let name = s.tr("Show related songs");
        let button = button::pill(look, Say::new("related-ask", &name), false, None);
        let title = seed.display_title();
        return motion::pane(
            content
                .key("episode-related-request")
                .center()
                .px(8.)
                .gap(12.)
                .pb(room.end)
                .child(
                    say(&title, Type::RowTitle, look.light.ink)
                        .max_w(room.width - 16.)
                        .help_when_truncated(title.as_ref()),
                )
                .child(button.on_press(related::retry)),
            s.wheel.reduced.get(),
        );
    }
    let caption = s.tr("Similar to {}").replace("{}", &seed.display_title());
    content = content.child(part(s, &caption, None));
    let Some(tracks) = related::rows(s) else {
        return content.child(if related::loading(s) {
            let high = room.height - TABS - PART - room.end;
            loading(
                s,
                "related-loading",
                list::fits(high, ROW),
                super::song::ENDS[1],
            )
        } else {
            let again = s.tr("Try again");
            let again = button::pill(look, Say::new("related-retry", &again), false, None);
            let words = s.tr("Couldn't load related songs");
            answers(
                status(s, &words, Some(again.on_press(related::retry))).key("related-error"),
                s.wheel.reduced.get(),
            )
        });
    };
    if tracks.is_empty() {
        return content.child(answers(
            status(s, &s.tr("Nothing related found"), None).key("related-empty"),
            s.wheel.reduced.get(),
        ));
    }
    let revision = s.queue.revision;
    let rows = col()
        .role("list")
        .label(&caption)
        .focus_group()
        .focus_group_memory(true)
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            tracks.len(),
            ROW,
            move |_: &State, i| related_slot(i, revision).into(),
            move |s: &State, i| {
                let entry = Song::Related(i, revision);
                entry
                    .track(s)
                    .map_or_else(el, |track| entry.in_list(song(s, entry, track, &source)))
            },
        )
        .virtual_rows_version((revision, card(s)));
    let songs = scroll(travel::RELATED)
        .w_full()
        .clip_fade(0., 6., 0., room.fade)
        .scroll_margin(room.end + 8.)
        .child(prepare::List::Related.watch(rows))
        .child(el().w_full().h(room.end).a11y_hidden());
    content.child(answers(songs, s.wheel.reduced.get())).child(
        col()
            .absolute(0., PART)
            .size(room.width, 0.)
            .child(travel::mark(
                s,
                travel::RELATED,
                room.width,
                room.margin,
                room.height - TABS - PART - room.end,
            )),
    )
}

/// The name of a part of the list, with what belongs to it at its end.
pub(super) fn part(s: &State, name: &str, end: Option<El>) -> El {
    row()
        .w_full()
        .h(PART)
        .pt(10.)
        .px(8.)
        .gap(12.)
        .center_y()
        .child(
            parts(s).name(
                say(name, Type::Label, s.look.light.ink2)
                    .grow(1.)
                    .min_w(0.)
                    .role("heading")
                    .label(name)
                    .help_when_truncated(name),
            ),
        )
        .children(end.map(|end| parts(s).end(end)))
}

/// What a list does at its end when it never comes to Autoplay.
fn again(s: &State) -> Option<String> {
    match s.player.as_ref()?.repeat {
        RepeatMode::All => Some(s.tr(/* tr */ "Starts again from the top")),
        RepeatMode::One if crate::controls::order::is_episode(s.current()) => {
            Some(s.tr("This episode repeats"))
        }
        RepeatMode::One => Some(s.tr(/* tr */ "This song repeats until you go on")),
        RepeatMode::Off => None,
    }
}

fn autoplay(s: &State) -> El {
    if let Some(again) = again(s) {
        return part(s, &again, None);
    }
    if ends_with_episode(s) {
        return part(s, &s.tr("Stops after the last episode"), None);
    }
    let label = s.tr("Autoplay");
    // Nobody but the host decides about their list.
    let end = (!s.following()).then(|| {
        let key = "queue-autoplay";
        let turn = Turn::of(s, key, s.settings.autoplay);
        switch(&s.look, Say::new(key, &label), turn).on_press(toggle_autoplay)
    });
    part(s, &label, end)
}

/// The heading counts upcoming tracks. Save includes the current entry
/// and skips broadcasts, just as the saved playlist does.
pub(crate) fn track_count<'a>(tracks: impl Iterator<Item = &'a Track>, starts: bool) -> String {
    let (mut n, mut episodes) = (0usize, 0usize);
    let mut live = false;
    for t in tracks {
        if t.is_live() {
            if starts {
                continue;
            }
            live = true;
        }
        n += 1;
        episodes += usize::from(crate::controls::order::is_episode(Some(t)));
    }
    match (starts, episodes) {
        (false, 0) if !live => trn!("{n} song" | "{n} songs" % n),
        (true, 0) => trn!("Starts with {n} song" | "Starts with {n} songs" % n),
        (false, e) if e == n => trn!("{n} episode" | "{n} episodes" % n),
        (true, e) if e == n => trn!("Starts with {n} episode" | "Starts with {n} episodes" % n),
        (false, _) => trn!("{n} item" | "{n} items" % n),
        (true, _) => trn!("Starts with {n} item" | "Starts with {n} items" % n),
    }
}

fn amount<'a>(songs: impl Iterator<Item = &'a Track> + Clone) -> String {
    let count = track_count(songs.clone(), false);
    match songs.map(|t| t.duration).sum::<Option<Duration>>() {
        Some(long) if !long.is_zero() => format!("{count}, {}", minutes(long)),
        _ => count,
    }
}

/// The songs that stay when Autoplay is turned off.
pub(crate) fn own(p: &PlayerState) -> impl Iterator<Item = &Track> + Clone {
    let ends = p.queue.autoplay.iter().map(|of| of.start);
    let starts = p.queue.autoplay.iter().map(|of| of.end);
    let parts = [0].into_iter().chain(starts);
    let parts = parts.zip(ends.chain([p.upcoming.len()]));
    parts.flat_map(|(from, to)| &p.upcoming[from..to])
}

/// How much there is of them.
fn length(p: &PlayerState) -> Option<String> {
    let mut songs = own(p).peekable();
    songs.peek()?;
    Some(amount(songs))
}

fn header(s: &State, source: &Arc<Source>) -> El {
    let look = &s.look;
    let revision = s.queue.revision;
    let player = s.player.as_deref();
    let from = player
        .map(|p| &p.queue.playing_from)
        .filter(|f| !f.label.is_empty());
    // The panel is built again for much that leaves the list as it is.
    let mut counted = s.queue.counted.borrow_mut();
    if counted.as_ref().is_none_or(|(of, _)| *of != revision) {
        *counted = Some((revision, player.and_then(length)));
    }
    let amount = counted.as_ref().and_then(|(_, amount)| amount.clone());
    drop(counted);
    let action = |id: &str, name: &str, enabled: bool| {
        let can = if enabled { Can::Yes } else { Can::No("") };
        words(Inks::lit(look), look, Say::new(id, name).can(can), false)
            .px(8.)
            .disabled(!enabled)
            .opacity(if enabled { 1. } else { 0.42 })
    };
    let guest = s.following();
    let savable = player.is_some_and(|p| p.queue_savable());
    let origin_of = source.clone();
    let head = row()
        .key(format!("queue-header-{revision}"))
        .w_full()
        .h(HEAD)
        .center_y()
        .child(parts(s).name(origin(s, from, amount, source.clone())));
    let mut tools = row().child(
        action("save-queue", &s.tr("Save"), savable)
            .label(s.tr("Save queue as a playlist"))
            .on_press(move |s: &mut State| {
                if revision == s.queue.revision
                    && s.transport.catalog.accepts_write(&origin_of)
                    && s.player.as_ref().is_some_and(|p| p.queue_savable())
                {
                    crate::playlists::save_queue(s);
                }
            }),
    );
    if !guest {
        let source = source.clone();
        let enabled = player.is_some_and(|p| !p.upcoming.is_empty());
        tools = tools.child(action("clear-queue", &s.tr("Clear"), enabled).on_press(
            move |s: &mut State| {
                if revision == s.queue.revision {
                    Edit::Clear.apply(s, &source);
                }
            },
        ));
    }
    head.child(parts(s).end(tools))
}

fn origin(
    s: &State,
    from: Option<&PlayingFrom>,
    amount: Option<String>,
    source: Arc<Source>,
) -> El {
    let look = &s.look;
    let light = &look.light;
    let amount = amount
        .map(|text| crate::ui::figures::label(&text, Type::SecondLine, light.ink2).shrink_by(0.));
    let Some(from) = from else {
        return row().grow(1.).min_w(0.).px(8.).children(amount);
    };
    let label = s.tr("Playing from {}").replace("{}", &from.label);
    let name = plain(&from.label);
    let mut words = say(&name, Type::RowTitle, light.ink)
        .min_w(0.)
        .help_when_truncated(name.as_ref());
    let place = if from.page.is_some() {
        let revision = s.queue.revision;
        words = words.group_color(light.ink2);
        felt(target(look, Say::new("queue-origin", &label), true), 1.).on_press(
            move |s: &mut State| {
                if revision == s.queue.revision && Arc::ptr_eq(&source, &s.source()) {
                    open_source(s);
                }
            },
        )
    } else {
        row()
    };
    place
        .grow(1.)
        .min_w(0.)
        .h(44.)
        .px(8.)
        .radius(10.)
        .justify_start()
        .center_y()
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .child(say(&s.tr("Playing from"), Type::SecondLine, light.ink2))
                .child(
                    row()
                        .w_full()
                        .gap(10.)
                        .center_y()
                        .child(words)
                        .children(amount),
                ),
        )
}

/// The earlier songs unfold above their count. Mark the start of the coming
/// songs on the same line so the count cannot read as a heading for them.
fn previous(s: &State, source: &Arc<Source>) -> El {
    let p = &s.queue.previous;
    let count = p.tracks.len();
    let revision = p.revision;
    let look = &s.look;
    let label = tr!("Earlier · {}", count);
    let toggle = target(look, Say::new("previous-toggle", &label), true)
        .min_w(0.)
        .shrink()
        .h(EARLIER)
        .px(8.)
        .gap(6.)
        .radius(8.)
        .justify_start()
        .expanded(p.expanded)
        .child(motion::Arrow::new(14.).el(look.light.ink2, !p.expanded, s.wheel.reduced.get()))
        .child(
            parts(s).name(
                crate::ui::figures::label(&label, Type::Label, look.light.ink2)
                    .min_w(0.)
                    .shrink()
                    .help_when_truncated(&label)
                    .group_color(look.light.ink),
            ),
        )
        .on_press(move |s: &mut State, tx: &mut Tx| travel::earlier(s, revision, tx));
    let toggle = felt(toggle, 1.).hover(look.hover);
    let mut line = row().w_full().h(EARLIER).center_y().child(toggle);
    if p.expanded {
        let clear = clear(
            s,
            "previous-clear".into(),
            s.tr(/* tr */ "Clear earlier items"),
        )
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if tx.focus_visible() {
                tx.focus("current", true);
            }
            s.queue.previous.clear(revision);
        });
        line = line.child(clear);
    }
    if s.player.as_ref().is_some_and(|p| !p.upcoming.is_empty()) {
        let next = s.tr("Up next");
        let name = say(&next, Type::Label, look.light.ink2)
            .key("queue-next-label")
            .role("heading")
            .label(&next)
            .min_w(0.)
            .shrink()
            .help_when_truncated(&next);
        line = line
            .pr(8.)
            .child(
                el().grow(1.)
                    .min_w(8.)
                    .mr(8.)
                    .h(1.)
                    .fill(look.light.ink2.alpha(0.35))
                    .a11y_hidden(),
            )
            .child(parts(s).end(name));
    }
    if !p.expanded {
        return line;
    }
    let source = source.clone();
    col()
        .w_full()
        .child(
            col()
                .key("previous-rows")
                .role("list")
                .label(&label)
                .focus_group()
                .focus_group_memory(true)
                .w_full()
                .growth(GrowthSpec::default())
                .virtual_rows(
                    count,
                    ROW,
                    |_: &State, i| previous_slot(i).into(),
                    move |s: &State, i| {
                        let entry = Song::Previous(i, revision);
                        entry
                            .track(s)
                            .map_or_else(el, |track| entry.in_list(song(s, entry, track, &source)))
                    },
                )
                .virtual_rows_version((revision, card(s))),
        )
        .child(line)
}

/// Clear, at the end of the name of what it clears.
fn clear(s: &State, key: String, label: impl AsRef<str>) -> El {
    let look = &s.look;
    let name = s.tr("Clear");
    words(Inks::lit(look), look, Say::new(&key, &name), false)
        .px(8.)
        .label(label.as_ref())
}

/// Whose doing it is that a song comes next.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    Added,
    List,
    Autoplay,
}

impl Why {
    /// What stands over these songs, which came from this list.
    pub(super) fn name(self, s: &State, from: &str) -> String {
        match self {
            Self::Added => s.tr(/* tr */ "Added by you"),
            Self::Autoplay => s.tr("Autoplay"),
            Self::List if from.is_empty() => s.tr("Up next"),
            Self::List => s.tr(/* tr */ "From {}").replace("{}", &plain(from)),
        }
    }
}

pub(super) fn why(queue: &QueueInfo, i: usize) -> Why {
    let holds = |stretches: &[Range<usize>]| {
        let next = stretches.partition_point(|range| range.end <= i);
        stretches.get(next).is_some_and(|range| range.contains(&i))
    };
    if holds(&queue.added) {
        Why::Added
    } else if holds(&queue.autoplay) {
        Why::Autoplay
    } else {
        Why::List
    }
}

pub(super) fn upcoming_slot(i: usize) -> String {
    format!("queue-slot-{i}")
}

pub(super) fn previous_slot(i: usize) -> String {
    format!("previous-slot-{i}")
}

pub(super) fn related_slot(i: usize, revision: u64) -> String {
    format!("related-slot-{revision}-{i}")
}

fn upcoming(s: &State, i: usize, source: &Arc<Source>) -> El {
    let Some(player) = &s.player else { return el() };
    let Some(track) = player.upcoming.get(i) else {
        return el();
    };
    let queue = &player.queue;
    let of = |i| why(queue, i);
    let mut name = None;
    if i == 0 || of(i) != of(i - 1) {
        let label = of(i).name(s, &queue.playing_from.label);
        name = match of(i) {
            Why::Added => {
                let first = player.upcoming.ids()[i];
                let source = source.clone();
                let clears = if (i..player.upcoming.len())
                    .take_while(|&j| of(j) == Why::Added)
                    .any(|j| crate::controls::order::is_episode(player.upcoming.get(j)))
                {
                    s.tr("Clear what you added")
                } else {
                    s.tr(/* tr */ "Clear the songs added by you")
                };
                let clear = (!s.following()).then(|| {
                    clear(s, format!("clear-added-{}", first.0), clears).on_press(
                        move |s: &mut State, tx: &mut Tx| {
                            picks::hand_on(s, first, tx);
                            Edit::ClearAdded(first).apply(s, &source);
                        },
                    )
                });
                Some(part(s, &label, clear))
            }
            // One switch is enough, where the first of them are.
            Why::Autoplay if queue.autoplay.first().is_some_and(|of| of.start == i) => {
                Some(autoplay(s))
            }
            // Its name is in the head already.
            Why::List if i == 0 && queue.added.is_empty() => None,
            _ => Some(part(s, &label, None)),
        };
    }
    let id = player.upcoming.ids()[i];
    let row = song(s, Song::Upcoming(i, id), track, source);
    let making = &s.queue.making;
    let name = name.map(|name| making.name(i, name));
    let slot = |row| col().key("slot").w_full().children(name).child(row);
    let slot = if making.named(i) {
        slot(making.ride(i, row))
    } else {
        making.ride(i, slot(row))
    };
    let row = col()
        .w_full()
        .paint_order(i16::from(making.landing(i)))
        .child(slot)
        .children(making.gone(s, i));
    Song::Upcoming(i, id).in_list(row)
}

/// The rows under the name of a part of the list.
pub(super) fn heads(player: &PlayerState) -> Vec<usize> {
    let queue = &player.queue;
    // A part can only begin where one of the others begins or ends.
    let parts = queue.added.iter().chain(&queue.autoplay);
    let mut heads: Vec<_> = parts.flat_map(|of| [of.start, of.end]).chain([0]).collect();
    heads.sort_unstable();
    heads.dedup();
    heads.retain(|&i| match i {
        _ if i >= player.upcoming.len() => false,
        0 => why(queue, 0) != Why::List || !queue.added.is_empty(),
        _ => why(queue, i) != why(queue, i - 1),
    });
    heads
}

/// Where a row is in the list, below the names over it.
pub(super) fn top(heads: &[usize], i: usize) -> f32 {
    i as f32 * ROW + heads.partition_point(|&head| head <= i) as f32 * PART
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn related_songs_come_where_their_places_stood() {
    use crate::browse::tests::{half_a_second, sized, still, wait_for};
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("queue", true).unwrap();
    let mut rt = still(s, (1100., 760.));
    rt.click("queue-tab-related");
    wait_for(&mut rt, "related songs", |rt| {
        rt.presented("related-0").is_some()
    });
    half_a_second(&mut rt);
    let song = rt.presented("related-0").unwrap().0;
    let menu = rt.presented("menu-related-0").unwrap().0;
    let mut kept = None;
    rt.update(|s, _| related::preview_wait(s, &mut kept));
    half_a_second(&mut rt);
    assert!(rt.presented("related-0").is_none());
    let times = sized(&rt, 32., 10.);
    let [x, y, w, h] = times[0];
    assert!(
        (y + h * 0.5 - song[1] - song[3] * 0.5).abs() <= 1.,
        "{times:?} {song:?}"
    );
    assert!(x + w <= menu[0], "{times:?} {menu:?}");
    let foot = 760. - rt.state.class().foot();
    let last = times.last().unwrap()[1];
    assert!(last < foot && foot - last < 3. * ROW, "{last} {foot}");
}
