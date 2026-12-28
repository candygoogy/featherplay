use std::time::Duration;

use featherplay_controller::task;
use featherplay_core::tr;
use featherplay_lyrics::tap::Timing;
use featherplay_store::LyricsSize;
use rune::{Color, Cx, El, Family, TextStyle, Tx, col, el, row, text};

use super::{
    Act, Match, act, lookup,
    motion::{self, BODY, LIST},
    online, options, press_line_of, reload, tick,
};
use crate::{
    State,
    ui::{
        Icon, hit, icon_button,
        look::Look,
        muted,
        parts::{Can, Say, button, list, pop::Aimed as _},
        scroll,
    },
};

/// Between the words and the sides of the tab, as in the rows of Up next.
const INSET: f32 = 8.;

/// A small line on the panel.
fn quiet(s: &State, value: &str) -> El {
    muted(&s.theme, value).color(s.look.light.ink2)
}

fn follow(s: &State) -> El {
    icon_button(
        &s.theme,
        "lyrics-follow",
        &s.tr("Synced lyrics"),
        Icon::Lyrics,
        false,
    )
    .on_press(|s: &mut State| s.lyrics.follow.resume())
}

pub(crate) fn side(s: &State, cx: &mut Cx<State>, width: f32) -> El {
    let l = &s.lyrics;
    // It lies on the panel of Up next, which can have the cover's colour.
    let page = col()
        .key("lyrics-side")
        .w(width)
        .grow(1.)
        .shrink()
        .min_h(0.)
        .gap(6.)
        .pt(6.);
    if l.picker.inline(s) {
        return page.child(options::chooser(s));
    }
    let page = with_indicator(s, page);
    content(s, cx, page, side_size(s.settings.lyrics_size))
}

fn side_size(size: LyricsSize) -> f32 {
    match size {
        LyricsSize::Small => 17.,
        LyricsSize::Medium => 20.,
        LyricsSize::Large => 24.,
    }
}

fn lyric_font(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
        .family(Family::Named("Manrope"))
        .tracking(-0.02 * size)
}

const BY_LINE: &str =
    /* tr */
    "Word timing is unavailable for these lyrics, so each line lights up as a whole.";

/// Why the lines of this song light up as a whole, when words were asked for.
pub(super) fn by_line(s: &State) -> Option<&'static str> {
    let l = &s.lyrics;
    let whole = l.sheet.as_ref().is_some_and(|sheet| sheet.words.is_empty());
    let found = l.loading.is_none() && !l.lines().is_empty();
    (s.settings.lyrics_word_timed && whole && found).then_some(BY_LINE)
}

// Keep the side card's top row while word providers are pending. A final
// line-only answer should reveal the label without moving the lyrics.
fn with_indicator(s: &State, parent: El) -> El {
    let l = &s.lyrics;
    let Some(sheet) = &l.sheet else { return parent };
    let (label, why) = if l.lines().is_empty() {
        if sheet.plain.is_empty() || sheet.failed {
            return parent;
        }
        ("Not synced", "These lyrics aren't synced to the song.")
    } else if s.settings.lyrics_word_timed && sheet.words.is_empty() {
        ("Timed by line", BY_LINE)
    } else {
        return parent;
    };
    let mut slot = row().key("lyrics-status-slot").center_y().h(36.).px(INSET);
    if l.lines().is_empty() || l.loading.is_none() {
        slot = slot.child(
            quiet(s, &s.tr(label))
                .key("lyrics-status")
                .help(s.theme.tooltip(&s.tr(why))),
        );
    }
    parent.child(slot)
}

/// "Try again" keeps its place, and the focus, while the answer is awaited.
pub(super) fn again(s: &State, draw: fn(&Look, Say<'_>) -> El) -> El {
    let trying = s.lyrics.loading.is_some();
    let (name, can) = if trying {
        ("Trying…", Can::Busy)
    } else {
        ("Try again", Can::Yes)
    };
    let act = draw(&s.look, Say::new("lyrics-retry", &s.tr(name)).can(can));
    if trying { act } else { act.on_press(reload) }
}

fn content(s: &State, cx: &mut Cx<State>, mut page: El, size: f32) -> El {
    let look = &s.look;
    let l = &s.lyrics;
    let Some(sheet) = &l.sheet else {
        return page.child(status(s));
    };
    if sheet.failed {
        let label = if sheet.plain.is_empty() {
            quiet(s, &s.tr(status_text(s)))
        } else {
            let why =
                s.tr("Synced lyrics are unavailable right now. Showing plain lyrics instead.");
            quiet(s, &s.tr("Synced unavailable")).help(why)
        };
        page = page.child(
            row()
                .key("lyrics-error")
                .px(INSET)
                .gap(8.)
                .center_y()
                .child(label.grow(1.).min_w(0.).wrap())
                .child(again(s, |look, say| button::pill(look, say, false, None))),
        );
    }
    let lines = l.lines();
    if lines.is_empty() && sheet.plain.is_empty() {
        return if sheet.failed {
            page
        } else {
            page.child(status(s))
        };
    }
    let (active, anchor) = l.following(s.position_ms);
    let effects = super::effects(s);
    // Clip changes are live. Only reduced motion uses whole-word steps.
    let reduced = cx.is_reduced_motion();
    let sung = reduced.then(|| l.sung(active, s.position_ms));
    let panel = crate::frosted::lifted(s);
    l.sweep.sample(Duration::from_millis(s.position_ms));
    let height = if lines.is_empty() {
        0.
    } else {
        cx.layout_size(LIST).map_or(0., |r| r[1])
    };
    let version = (
        l.generation,
        l.follow.version(s, anchor, reduced),
        (active, anchor),
        sung,
        size.to_bits(),
        (height.to_bits(), reduced, crate::queue::card(s)),
        (
            act(s) as u8,
            l.tapped,
            l.timing.offset_ms,
            l.timing.speed.to_bits(),
        ),
        lines.is_empty(),
        (effects, s.settings.tooltips, s.theme.hover_held),
        featherplay_core::i18n::selected(),
        [
            look.light.ink,
            look.light.ink2,
            look.tone,
            s.theme.hover,
            panel,
        ],
    );
    let list = if lines.is_empty() {
        scroll(LIST)
    } else {
        // The outer lines dissolve into the panel as they leave the viewport.
        let list = crate::ui::plain_scroll(LIST).scroll_edge_fade(24.);
        motion::track(s, cx, crate::wheel::listen(list, LIST), anchor)
    };
    let rows = rune::memo(BODY, version, || {
        let ink = look.light;
        let words = if ink.band.is_none() {
            [ink.ink, ink.ink2, ink.ink2]
        } else {
            crate::ui::look::lyric_inks(ink.ink, ink.ink2, crate::ui::look::laid(panel, look.tone))
        };
        let rows = lyric_rows(s, size, (active, anchor), height, reduced, effects, words);
        crate::queue::in_list(s, LIST, rows)
    });
    page = page.child(list.w_full().child(rows));
    let resume = l.follow.paused() && !lines.is_empty();
    let fixed_credit = lines.is_empty() && (!sheet.credit.is_empty() || sheet.by.is_some());
    if fixed_credit || resume {
        let mut footer = row()
            .key("lyrics-footer")
            .w_full()
            .px(INSET)
            .center_y()
            .gap(6.)
            .flex_wrap();
        if resume {
            footer = footer.child(follow(s));
        }
        if fixed_credit {
            footer = credits(s, sheet, footer, look.light.ink2);
        }
        page = page.child(footer);
    }
    page
}

fn lyric_rows(
    s: &State,
    size: f32,
    (active, anchor): (Option<usize>, Option<usize>),
    height: f32,
    reduced: bool,
    effects: bool,
    words: [Color; 3],
) -> El {
    let l = &s.lyrics;
    let ink = s.look.light;
    let lines = l.lines();
    let sheet = l.sheet.as_ref().expect("rows require a loaded song");
    let count = if lines.is_empty() {
        sheet.plain.len()
    } else {
        lines.len()
    };
    let (mut list, rows) = l.follow.begin(s, reduced, count, col().w_full().gap(4.));
    if lines.is_empty() {
        let size = (size * 0.85).round();
        for (i, value) in sheet.plain.iter().enumerate() {
            let line = text(value.as_str())
                .font(lyric_font(size, 600.).lh(size * 1.5))
                .color(ink.ink)
                .wrap()
                .min_h(size);
            let colours = [ink.ink2.mix(ink.ink, 0.25), ink.ink2];
            let item = decorated(s, size, additions(&rows, i), line, i, colours)
                .px(INSET)
                .key(format!("lyric-{i}"));
            list = list.child(l.follow.placed(item, i));
        }
        return list;
    }
    list = list.pt(24.).pb(height * 0.5).gap(size * 0.18);
    l.follow.prepare(anchor, reduced);
    for (i, line) in lines.iter().enumerate() {
        let mut item = if line.text.trim().is_empty() {
            el().key(format!("lyric-{i}")).h(size * 0.75)
        } else {
            lyric(
                s,
                i,
                additions(&rows, i),
                size,
                (active, anchor),
                (reduced, effects),
                words,
            )
        };
        if !reduced {
            item = l
                .follow
                .row(col().w_full().child(l.follow.placed(item, i)), i, anchor);
        }
        list = list.child(item);
    }
    // The source is the entry after the last line. Give it the same
    // stagger so it doesn't run into the lines as the song ends.
    if !sheet.credit.is_empty() || sheet.by.is_some() || l.tapped || !l.timing.is_identity() {
        let row = row()
            .key("lyrics-sources")
            .w_full()
            .px(INSET)
            .center_y()
            .gap(6.)
            .flex_wrap();
        let sources = credits(s, sheet, row, ink.ink2);
        list = list.child(if reduced {
            sources
        } else {
            l.follow.row(sources, lines.len(), anchor)
        });
    }
    list
}

fn status(s: &State) -> El {
    let look = &s.look;
    if super::unrequested(s) {
        let label = s.tr("Look for lyrics");
        let ask = col()
            .key("episode-lyrics-request")
            .w_full()
            .grow(1.)
            .center()
            .child(
                button::pill(look, Say::new("episode-lyrics", &label), false, None)
                    .on_press(super::ask),
            );
        return crate::ui::motion::pane(ask, s.wheel.reduced.get());
    }
    let message = s.tr(status_text(s));
    let Some(sheet) = s
        .lyrics
        .sheet
        .as_ref()
        .filter(|_| s.current().is_some() && s.lyrics.loading.is_none())
    else {
        let line = col()
            .key("lyrics-wait")
            .grow(1.)
            .center()
            .px(INSET)
            .child(quiet(s, &message).wrap());
        return if s.current().is_some() {
            crate::ui::motion::waiting(line)
        } else {
            line
        };
    };
    let library = s.settings.lyrics_lrclib;
    let why = super::searched(s);
    let mut actions = row().gap(8.).flex_wrap();
    if library {
        let label = if sheet.picked {
            "Choose other lyrics…"
        } else {
            /* tr */
            "Search LRCLIB yourself"
        };
        let label = s.tr(label);
        let choose = Say::new("lyrics-choose", &label);
        actions =
            actions.child(button::pill(look, choose, sheet.picked, None).on_press(options::open));
    }
    if sheet.picked {
        let label = s.tr("Use the automatic match");
        let auto = Say::new("lyrics-auto", &label);
        actions = actions.child(
            button::pill(look, auto, !library, None).on_press(|s: &mut State| super::pick(s, None)),
        );
    }
    // As where nothing comes next.
    let list = scroll("lyrics-empty").px(INSET).pt(18.).child(list::empty(
        look,
        &message,
        &s.tr(why),
        actions,
    ));
    crate::queue::in_list(s, "lyrics-empty", list)
}

pub(super) fn status_text(s: &State) -> &'static str {
    if s.current().is_none() {
        "Play a song to see its lyrics here"
    } else if super::unrequested(s) {
        /* tr */
        "Podcast episode"
    } else if super::status(s) == Match::Looking {
        "Finding lyrics…"
    } else if super::status(s) == Match::Failed {
        super::failure(s)
    } else if s
        .lyrics
        .sheet
        .as_ref()
        .is_some_and(|sheet| !sheet.plain.is_empty())
    {
        "Lines aren't synced for this song"
    } else {
        super::missing(s)
    }
}

pub(super) fn credits(s: &State, sheet: &lookup::Sheet, mut row: El, ink: Color) -> El {
    if !sheet.credit.is_empty() {
        row = row.child(credit(
            s,
            "lyrics-credit",
            &sheet.credit,
            sheet.url.as_deref(),
            ink,
        ));
    }
    if let Some((name, url)) = &sheet.by {
        row = row.child(credit(
            s,
            "lyrics-curator",
            &format!("· {}", tr!("timed by {}", name)),
            url.as_deref(),
            ink,
        ));
    }
    if !s.lyrics.lines().is_empty()
        && let Some(note) = timing_note(
            s.lyrics.timing,
            s.lyrics.tapped,
            !sheet.credit.is_empty() || sheet.by.is_some(),
        )
    {
        row = row.child(
            muted(&s.theme, &note)
                .color(ink)
                .key("lyrics-timing-note")
                .wrap(),
        );
    }
    row
}

// Keep the timing outside the linked part of the source credit.
fn timing_note(timing: Timing, tapped: bool, has_source: bool) -> Option<String> {
    let note = if tapped {
        if !has_source {
            return Some(tr!("Synced by tapping for this song").to_string());
        }
        tr!("synced by tapping for this song").to_string()
    } else {
        let seconds = (timing.offset_ms.unsigned_abs() as f64 / 100.).round() / 10.;
        if seconds == 0. {
            return None;
        }
        if timing.offset_ms > 0 {
            tr!("{} s later for this song", seconds)
        } else {
            tr!("{} s sooner for this song", seconds)
        }
    };
    Some(if has_source {
        format!("· {note}")
    } else {
        note
    })
}

fn credit(s: &State, id: &str, value: &str, url: Option<&str>, ink: Color) -> El {
    let t = &s.theme;
    let label = muted(t, value).color(ink).wrap();
    let Some(url) = url.filter(|_| online(&s.source())) else {
        return label;
    };
    let url = url.to_owned();
    hit(t, id, value)
        .shrink()
        .min_w(0.)
        .padding(5.)
        .child(label)
        .on_press(move |s: &mut State| {
            if !online(&s.source()) {
                return;
            }
            let link = url.clone();
            task::blocking_detached(&s.transport.runtime, move || {
                if let Err(e) = featherplay_platform::open::url(&link) {
                    featherplay_controller::log!("lyrics credit: {e}");
                }
            });
        })
}

fn lyric(
    s: &State,
    index: usize,
    shown: [Option<&str>; 2],
    size: f32,
    (active, anchor): (Option<usize>, Option<usize>),
    (reduced, effects): (bool, bool),
    [voice, ahead, near]: [Color; 3],
) -> El {
    let t = &s.theme;
    let look = &s.look;
    let l = &s.lyrics;
    let current = active == Some(index);
    let value = l.lines()[index].text.as_str();
    let mut line = text(value)
        .font(lyric_font(size, 700.).lh(size * 1.4))
        .color(if current { voice } else { near })
        .wrap();
    if current {
        if effects {
            line = line.text_shadow(0., 0., 8., voice.alpha(0.22));
        }
        if let Some(parts) = l
            .sheet
            .as_ref()
            .and_then(|sheet| sheet.words.get(index))
            .filter(|parts| !parts.is_empty())
        {
            let position = Duration::from_millis(s.position_ms);
            line = l.sweep.highlight(
                line,
                [voice, ahead],
                parts,
                l.timing,
                position,
                (!reduced).then(|| s.wake()),
            );
        }
    }
    let of = l.of;
    let action = match act(s) {
        Act::Tap => Some("Marks this line as starting now"),
        Act::Seek => Some("Plays from this line"),
        Act::Nothing => None,
    };
    let label = super::page::line_name(value, shown);
    let line = if anchor == Some(index) {
        col()
            .key(format!("lyric-{index}-words"))
            .child(line.w_full())
    } else if !l.follow.placing() {
        // Keep the next cue measurable without a second layout. While a
        // translation moves, its new spacing must be measured at the cue.
        line.key(format!("lyric-{index}-words"))
    } else {
        line
    };
    let mut group = decorated(
        s,
        size,
        shown,
        line,
        index,
        [if current { ahead } else { near }, near],
    )
    .a11y_hidden();
    if !reduced {
        group = l.follow.lift(group, index, active, effects);
    }
    let key = format!("lyric-{index}");
    let item = match action {
        Some(action) => hit(t, &key, &label)
            .help(t.tooltip(&s.tr(action)))
            .on_aimed_press(
                move |s| (of, act(s)),
                move |s: &mut State, _| press_line_of(s, of, index),
            ),
        None => el().key(key).role("text").label(label).radius(8.),
    };
    let mut item = item.w_full().px(INSET).py(7.).child(group);
    if current {
        item = item.a11y_selected(true).fill(look.tone);
    }
    item
}

fn additions(rows: &[lookup::Rows; 2], index: usize) -> [Option<&str>; 2] {
    rows.each_ref().map(|rows| {
        rows.get(index)
            .and_then(Option::as_deref)
            .filter(|text| !text.trim().is_empty())
    })
}

fn decorated(
    s: &State,
    size: f32,
    shown: [Option<&str>; 2],
    line: El,
    index: usize,
    colours: [Color; 2],
) -> El {
    let mut group = col().grow(1.).min_w(0.).gap(2.).child(line.w_full());
    for (k, ((value, style), colour)) in shown
        .into_iter()
        .zip(super::page::additions(size))
        .zip(colours)
        .enumerate()
    {
        if let Some(value) = value {
            let line = text(value).font(style.lh(style.size * 1.4)).color(colour);
            group = group.child(s.lyrics.follow.addition(line.w_full().wrap(), index, k));
        }
    }
    group
}

pub(super) fn timing_label(s: &State) -> String {
    let timing = s.lyrics.timing;
    let first = s
        .lyrics
        .lines()
        .iter()
        .find(|line| !line.text.trim().is_empty())
        .map_or(0., |line| line.start.as_secs_f64());
    let seconds =
        (((timing.speed - 1.) * first + timing.offset_ms as f64 / 1000.) * 10.).round() / 10.;
    let shift = if seconds < 0. {
        tr!("{} s sooner", -seconds)
    } else if seconds > 0. {
        tr!("{} s later", seconds)
    } else {
        s.tr("On time")
    };
    let speed = ((timing.speed - 1.) * 100.).round() as i32;
    if speed == 0 {
        return shift;
    }
    let pace = if speed > 0 {
        tr!("{} % slower", speed)
    } else {
        tr!("{} % faster", -speed)
    };
    format!("{shift} · {pace}")
}

/// Half a second later, or sooner.
pub(super) fn nudge(s: &mut State, by: i64) {
    s.lyrics.nudge(by);
    tick(s);
}

pub(super) fn reset_timing(s: &mut State) {
    if let Some(taps) = &mut s.lyrics.taps {
        taps.clear();
    }
    s.lyrics.set_timing(Timing::default(), false);
    lookup::decorate(s);
    tick(s);
}

/// From now on a press on a line says that it starts.
pub(super) fn tap_along(s: &mut State, tx: &mut Tx) {
    // The cover alone has no lines, and Up next may have their place.
    super::menu::set_look(s, true, false);
    if super::covered(s) {
        s.toggle_queue();
    }
    tx.blur();
    s.lyrics.taps = Some(Vec::new());
    lookup::decorate(s);
}
