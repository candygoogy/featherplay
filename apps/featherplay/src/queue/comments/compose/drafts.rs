//! Saved drafts share the field's text edge. Keep their room below the
//! field so that opening the list never moves the place to start typing.
use super::super::view::{TEXT_EDGE, disclosure};
use super::{
    Action, Can, Compose, Draft, El, Glyph, Say, State, Tx, Type, button, col, comment_hold,
    current, motion, parts, reopen, row, space,
};
use crate::ui::tokens::height;
use featherplay_ytm::comments::DraftOwner;

const TOGGLE: &str = "comment-drafts";
const ROW: f32 = 48.;
const RING: f32 = 4.;

fn saved<'a>(c: &'a Compose, owner: &'a DraftOwner) -> impl Iterator<Item = (usize, &'a Draft)> {
    c.drafts
        .iter()
        .enumerate()
        .filter(move |(i, draft)| c.active != Some(*i) && &draft.key.channel == owner)
}

pub(super) fn return_to(c: &Compose, i: usize) -> String {
    if !c.drafts_open && saved(c, &c.drafts[i].key.channel).count() > 1 {
        TOGGLE.into()
    } else {
        format!("draft-{i}")
    }
}

fn toggle(s: &State, count: usize, open: bool) -> El {
    let number = count.to_string();
    let label = s.tr(/* tr */ "{} drafts").replace("{}", &number);
    let name = if open {
        s.tr(/* tr */ "Hide {} drafts")
    } else {
        s.tr(/* tr */ "Show {} drafts")
    }
    .replace("{}", &number);
    let generation = s.queue.comments.generation;
    disclosure(s, Say::new(TOGGLE, &label), open)
        .label(name)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if current(s, generation) {
                tx.keep_on_screen(TOGGLE);
                s.queue.comments.compose.drafts_open = !open;
            }
        })
}

// Keep pasted paragraphs out of layout and the accessible name. The editor
// retains the original line breaks, selection and undo history.
fn preview(text: &str) -> String {
    let mut line = String::new();
    let mut space = false;
    for ch in text.trim_start().chars() {
        if ch.is_whitespace() {
            space = true;
            continue;
        }
        if line.len() >= 192 {
            line.push('…');
            break;
        }
        if space {
            line.push(' ');
            space = false;
        }
        line.push(ch);
    }
    line
}

fn entry(s: &State, i: usize, draft: &Draft, single: bool, narrow: bool) -> El {
    let light = s.look.light;
    let label = draft.label(s);
    let title = match (single, draft.key.action) {
        (true, Action::Reply) => s
            .tr(/* tr */ "Draft reply to {}")
            .replace("{}", &draft.name),
        (true, Action::Edit) => s.tr(/* tr */ "Draft edit"),
        (true, _) => s.tr(/* tr */ "Draft comment"),
        _ => label.clone(),
    };
    let line = preview(&draft.edit.text);
    let name = format!(
        "{}. {label}. {}. {line}",
        s.tr(/* tr */ "Reopen draft"),
        draft.title
    );
    // At small widths two ellipses would hide who the reply is for.
    // The full song is also in the row's tip and accessible name.
    let heading = parts::say(&title, Type::Button, light.ink);
    let heading = if line.is_empty() || narrow {
        heading
    } else {
        row()
            .w_full()
            .center_y()
            .gap(8.)
            .child(heading.shrink_by(0.).max_w_frac(0.7))
            .child(parts::say(&draft.title, Type::SecondLine, light.ink2).shrink())
    };
    let sample = if line.is_empty() { &draft.title } else { &line };
    let copy = col()
        .min_w(0.)
        .w(0.)
        .grow(1.)
        .child(heading)
        .child(parts::say(sample, Type::SecondLine, light.ink2));
    let id = format!("draft-{i}");
    let why = comment_hold(s).map(|id| s.tr(id));
    let can = match why.as_deref() {
        Some(why) => Can::No(why),
        None if s.queue.comments.compose.busy() => Can::Busy,
        None => Can::Yes,
    };
    let button = button::quiet(&s.look, Say::new(&id, &name).can(can))
        .w_full()
        .h(ROW)
        .gap(10.)
        .pr(8.)
        .focus_ring(2., 2., light.ink)
        .child(s.image_in(draft.cover.as_deref(), 32., 4.))
        .child(copy)
        .child(Glyph::Pen.el(16., light.ink2).group_color(light.ink));
    if can != Can::Yes {
        return motion::rests(button, true, 0., s.wheel.reduced.get());
    }
    let generation = s.queue.comments.generation;
    let key = draft.key.clone();
    button
        .help(name)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            reopen(s, tx, generation, &key);
        })
}

pub(super) fn view(s: &State, owner: Option<&DraftOwner>, narrow: bool, below_field: bool) -> El {
    let c = &s.queue.comments.compose;
    let still = s.wheel.reduced.get();
    let drafts = || owner.into_iter().flat_map(|owner| saved(c, owner));
    let count = drafts().count();
    let gap = if count > 0 && below_field { 6. } else { 0. };
    let mut high = gap;
    let mut list = col()
        .w_full()
        .items_start()
        .shrink_by(0.)
        .pl(TEXT_EDGE - space::ROW_REACH);
    if count > 1 {
        list = list.child(motion::answers(toggle(s, count, c.drafts_open), still));
        high += height::TAB;
    }
    if count == 1 || (count > 1 && c.drafts_open) {
        let rows = col()
            .key("draft-rows")
            .w_full()
            .children(drafts().map(|(i, draft)| entry(s, i, draft, count == 1, narrow)));
        list = list.child(if count > 1 && !still {
            motion::ink(rows)
        } else {
            motion::answers(rows, still)
        });
        high += count as f32 * ROW;
    }
    // Keep this slot mounted even at zero. The same spring can reverse
    // when an editor closes again before its opening has finished.
    motion::fits(
        col()
            .key("draft-place")
            .w_full()
            .my(-RING)
            .pt(RING + gap)
            .clip_y()
            .child(list),
        high + 2. * RING,
        still,
    )
}
