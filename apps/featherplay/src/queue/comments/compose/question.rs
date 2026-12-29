//! A confirmation replaces More or hangs from Cancel. Its target is the
//! original form or draft, even if a different row takes the same place.
use super::{
    Action, Key, Outcome, Read, State, Thread, comment_hold, discard_editor, message, press,
};
use crate::menus;
use crate::ui::{
    parts::{
        Say, button, dialog,
        pop::{self, Entry as _},
        slots, words,
    },
    tokens::Type,
};
use rune::{El, Tx, col, memo::window_layout, row};
use std::time::Instant;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Question {
    pub(super) generation: u64,
    pub(super) key: Key,
    pub(super) origin: Origin,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Origin {
    More {
        row: usize,
        replies: bool,
        loading_reply: Option<String>,
        had_error: bool,
    },
    Cancel {
        revision: u64,
        from_field: bool,
    },
}

impl Question {
    pub(super) fn delete(t: &Thread, generation: u64, id: String, row: usize) -> Option<Self> {
        let page = t.page.as_ref()?;
        let r = page.rows.get(row).filter(|r| r.id == id)?;
        let key = super::key(t, Action::Delete, Some(id))?;
        // The title still has to say what was deleted while it closes.
        let replies = r.more.is_some()
            || (!r.replies.is_empty() && r.replies != "0")
            || page
                .rows
                .iter()
                .any(|child| child.parent.as_ref() == Some(&r.id));
        let loading_reply = match &t.reading {
            Some(Read::Replies(id)) => Some(id.clone()),
            _ => None,
        };
        Some(Self {
            generation,
            key,
            origin: Origin::More {
                row,
                replies,
                loading_reply,
                had_error: t.failed.is_some(),
            },
        })
    }

    // Keep an arriving read error and its retry from shifting the comment
    // under More. The reason is already in the question until it closes.
    pub(in crate::queue::comments) fn defer_error(&self) -> bool {
        matches!(
            self.origin,
            Origin::More {
                had_error: false,
                ..
            }
        )
    }

    pub(in crate::queue::comments) fn loading_reply(&self) -> Option<&str> {
        match &self.origin {
            Origin::More { loading_reply, .. } => loading_reply.as_deref(),
            _ => None,
        }
    }

    pub(in crate::queue::comments) fn deleting(&self) -> bool {
        self.key.action == Action::Delete
    }

    pub(crate) fn safe(&self) -> &'static str {
        if self.deleting() {
            "comment-keep"
        } else {
            "comment-keep-editing"
        }
    }

    pub(crate) fn current(&self, s: &State) -> bool {
        let d = &s.queue.comments;
        if !super::super::visible(s) || self.generation != d.generation {
            return false;
        }
        let Some(t) = d.thread.as_deref() else {
            return false;
        };
        let Origin::Cancel { revision, .. } = self.origin else {
            return self.key.video == t.target.0.0
                && self.key.id.as_deref().is_some_and(|id| t.row(id).is_some());
        };
        d.compose.draft().is_some_and(|draft| {
            self.key == draft.key
                && revision == draft.revision
                && t.page
                    .as_ref()
                    .and_then(super::actor)
                    .is_some_and(|a| a.draft_owner() == self.key.channel)
        })
    }

    fn delete_note(&self, s: &State) -> (String, bool) {
        let d = &s.queue.comments;
        let c = &d.compose;
        let Some(t) = d.thread.as_ref() else {
            return (String::new(), true);
        };
        if let Some(why) = comment_hold(s) {
            return (s.tr(why), true);
        }
        if let Some((_, reason)) = &t.failed {
            return (super::super::view::failure(s, *reason), true);
        }
        if c.busy() {
            return (s.tr(/* tr */ "Sending…"), true);
        }
        if t.reading.is_some() {
            return (s.tr("Loading…"), true);
        }
        let changed = t
            .page
            .as_ref()
            .and_then(super::actor)
            .is_none_or(|a| a.draft_owner() != self.key.channel);
        let blocked = changed || d.cooldown.is_some_and(|at| at > Instant::now());
        let note = if let Some((key, result)) = &c.result
            && key == &self.key
        {
            message(s, *result)
        } else if changed {
            message(s, Outcome::Cancelled)
        } else if blocked {
            message(s, Outcome::Wait(0))
        } else {
            s.tr(/* tr */ "This can't be undone.")
        };
        (note, blocked)
    }

    pub(crate) fn panel(&self, s: &State, pop: &pop::Pop) -> Option<menus::Panel> {
        let deleting = self.deleting();
        let title = match self.origin {
            Origin::Cancel { .. } => s.tr(/* tr */ "Discard your draft?"),
            Origin::More { replies: true, .. } => {
                s.tr(/* tr */ "Delete this comment and its replies?")
            }
            Origin::More { .. } => s.tr(/* tr */ "Delete this comment?"),
        };
        let (note, blocked) = if deleting {
            self.delete_note(s)
        } else {
            (
                String::new(),
                comment_hold(s).is_some() || s.queue.comments.compose.busy(),
            )
        };
        let cancel = if deleting {
            s.tr("Cancel")
        } else {
            s.tr(/* tr */ "Keep editing")
        };
        let (name, action, card) = if deleting {
            (
                s.tr("Delete"),
                "comment-delete-confirm",
                "comment-delete-card",
            )
        } else {
            (s.tr("Discard"), "comment-discard", "comment-discard-card")
        };
        let safe = button::pill(&s.look, Say::new(self.safe(), &cancel), false, None)
            .autofocus()
            .on_entry(move |s, tx| {
                menus::close(s);
                if !deleting {
                    tx.focus("comment-editor", tx.focus_visible());
                }
            });
        let asked = self.clone();
        let confirm = dialog::warning(s, action, &name)
            .disabled(blocked)
            .opacity(if blocked { 0.45 } else { 1. })
            .on_entry(move |s, tx| {
                if !blocked
                    && !tx.key_repeat()
                    && tx.press_clicks() <= 1
                    && menus::comment_question(s) == Some(&asked)
                    && asked.current(s)
                {
                    asked.answer(s, tx);
                }
            });
        let button = |b: El| b.h(32.).radius(16.).px(10.);
        let actions = row()
            .w_full()
            .justify_end()
            .flex_wrap()
            .gap(8.)
            .child(button(safe))
            .child(button(confirm));
        // Closing may already have removed the editor or reassigned this
        // index to another comment. Return to the last known button.
        let (opener, body) = match self.origin {
            Origin::More { row, .. } => (
                format!("comment-menu-{row}"),
                window_layout(&format!("comment-body-{row}")),
            ),
            Origin::Cancel { .. } => (
                "comment-cancel".into(),
                window_layout("comment-channel").or_else(|| window_layout("comment-editor")),
            ),
        };
        let open = menus::comment_question(s).is_some();
        let anchor = pop.opener(if open { window_layout(&opener) } else { None })?;
        let [x, y, w, h] = anchor;
        let back = match self.origin {
            Origin::Cancel {
                from_field: true, ..
            } => "comment-editor".into(),
            _ => opener,
        };
        let [left, panel_top, span, high] = window_layout("queue-content")?;
        let bottom = (panel_top + high).min(s.wheel.bar_top.get()) - 6.;
        // Cancel sits one button in from the edge. Narrow the question
        // before moving it away from that edge, leaving both answers intact.
        let wide = |label: &str| slots::wide(label, Type::Button.style(), 10.);
        let answers = 32. + wide(&cancel) + 8. + wide(&name);
        let width = (x + w - left).min(288.).max(answers).min(span - 8.);
        let height_of = |text: &str, role: Type| {
            rune::text::measure(text, &[], role.style(), Some(width - 32.))
                .1
                .ceil()
        };
        let mut height = 32. + height_of(&title, Type::RowTitle) + 12. + 32.;
        if answers > width {
            height += 40.;
        }
        let mut content = col()
            .w_full()
            .gap(6.)
            .child(words(&title, Type::RowTitle, s.look.ink).role("heading"));
        if deleting {
            height += 6. + height_of(&note, Type::SecondLine);
            content = content.child(words(&note, Type::SecondLine, s.look.ink2).role("status"));
        }
        // Leave the entire comment or editor between the two possible positions.
        // On very tall rows keep at least the pressed button in sight.
        let top = window_layout("comments-scroll").map_or(panel_top, |r| r[1].max(panel_top));
        let above = body.map_or(y, |r| r[1].min(y)) - height - 6.;
        let below = body.map_or(y + h, |r| (r[1] + r[3]).max(y + h)) + 6.;
        let at = if above >= top {
            above
        } else if below + height <= bottom {
            below
        } else if above >= panel_top {
            // At high zoom it is better to cover part of the tabs than the draft.
            above
        } else if y - top > bottom - y - h {
            y - height - 4.
        } else {
            below
        };
        // Discard removes the editor immediately. Keep shrinking from the
        // original side of Cancel even after that space has gone away.
        let last = (!open).then(|| window_layout(card)).flatten();
        let x = last
            .map_or(x + w - width, |r| r[0])
            .clamp(left, left + span - width);
        let y = last
            .map_or(at, |r| r[1])
            .clamp(panel_top, (bottom - height).max(panel_top));
        let inside = col()
            .key(card)
            .size(width, height)
            .padding(16.)
            .justify_between()
            .child(content)
            .child(actions);
        Some(menus::Panel {
            inside: col()
                .size(width, height)
                .child(inside)
                .on_wheel(|s: &mut State, _, _| {
                    menus::close(s);
                    true
                }),
            label: title,
            back: Some(back),
            rect: [x, y, width, height],
            from: Some(pop::seed(anchor)),
        })
    }

    fn answer(&self, s: &mut State, tx: &mut Tx) {
        if self.deleting() {
            press(s, self.generation, Action::Delete, self.key.id.clone());
        } else if comment_hold(s).is_none() && !s.queue.comments.compose.busy() {
            menus::close(s);
            discard_editor(s, tx);
        }
    }
}
