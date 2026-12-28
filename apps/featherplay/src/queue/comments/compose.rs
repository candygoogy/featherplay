//! Public actions are deliberately separate from the player's write queues.
use super::{Page, Read, Source, State, Thread, current, request, task};
use crate::ui::{
    motion,
    parts::{self, Can, Glyph, Say, button, button::On, dialog, words},
    tokens::Type,
};
use featherplay_ytm::comments::{Action, Actor, Comment, Outcome, Vote, valid_text};
use rune::{El, TextEdit, Tx, col, row};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Eq)]
struct Key {
    channel: featherplay_ytm::comments::AuthorScope,
    video: String,
    id: Option<String>,
    action: Action,
}
struct Draft {
    key: Key,
    title: String,
    name: String,
    original: String,
    edit: TextEdit,
    revision: u64,
    uncertain: bool,
    warned: bool,
}
impl Draft {
    fn matches(&self, page: &Page) -> bool {
        if self.key.action == Action::Post {
            return page.forms.allows(Action::Post);
        }
        let Some(row) = page
            .rows
            .iter()
            .find(|r| Some(&r.id) == self.key.id.as_ref())
        else {
            return false;
        };
        page.actor
            .as_ref()
            .is_some_and(|a| row.allows(a, self.key.action))
            && (self.key.action != Action::Edit || row.forms.edit_text() == Some(&self.original))
    }
}
struct Sending {
    key: Key,
    revision: u64,
    valid: Arc<AtomicBool>,
    generation: u64,
}
impl Drop for Sending {
    fn drop(&mut self) {
        self.valid.store(false, Ordering::Release)
    }
}

#[derive(Default)]
pub(super) struct Compose {
    drafts: Vec<Draft>,
    active: Option<usize>,
    sending: Option<Sending>,
    result: Option<(Key, Outcome)>,
    delete: Option<(u64, String)>,
    full: bool,
    warning: bool,
}
impl Compose {
    pub(super) fn cancel(&mut self) {
        self.delete = None;
        if let Some(send) = &self.sending {
            send.valid.store(false, Ordering::Release)
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.sending.is_some()
    }
    fn discard(&mut self) {
        if let Some(i) = self.active.take() {
            self.drafts.remove(i);
        }
        self.full = false;
    }
    fn draft(&self) -> Option<&Draft> {
        self.drafts.get(self.active?)
    }
    fn draft_mut(&mut self) -> Option<&mut Draft> {
        self.drafts.get_mut(self.active?)
    }
}

fn actor(page: &Page) -> Option<&Actor> {
    page.actor.as_ref()
}
fn key(t: &Thread, action: Action, id: Option<String>) -> Option<Key> {
    let channel = actor(t.page.as_ref()?)?.scope();
    Some(Key {
        channel,
        video: t.target.0.0.clone(),
        action,
        id,
    })
}

#[cfg(not(feature = "probe"))]
pub(crate) fn warn(s: &mut State) -> bool {
    let c = &mut s.queue.comments.compose;
    if c.warning {
        c.warning = false;
        return false;
    }
    if c.busy() || !c.drafts.is_empty() {
        c.warning = true;
        s.notice(s.tr(/* tr */ "Changing accounts clears comment drafts. A pending comment may still arrive. Choose again to continue."));
        return true;
    }
    false
}

fn start(s: &mut State, tx: &mut Tx, generation: u64, action: Action, id: Option<String>) {
    if !current(s, generation) {
        return;
    }
    let title = s
        .current()
        .map(|t| t.display_title().into_owned())
        .unwrap_or_default();
    let d = &mut s.queue.comments;
    let Some(t) = d.thread.as_mut() else { return };
    let Some(key) = key(t, action, id) else {
        return;
    };
    let c = &mut d.compose;
    if c.busy() {
        return;
    }
    let row = key.id.as_deref().and_then(|id| t.row(id));
    let index = if let Some(i) = c.drafts.iter().position(|v| v.key == key) {
        i
    } else {
        if c.drafts.len() >= 8 {
            c.full = true;
            return;
        }
        let initial = match action {
            Action::Reply => row.map(|r| r.forms.mention()).unwrap_or_default(),
            Action::Edit => row.and_then(|r| r.forms.edit_text()).unwrap_or_default(),
            _ => "",
        };
        let name = row.map(|r| r.author.clone()).unwrap_or_default();
        c.drafts.push(Draft {
            key,
            title,
            name,
            original: initial.to_owned(),
            edit: TextEdit::new(initial),
            revision: 0,
            uncertain: false,
            warned: false,
        });
        c.drafts.len() - 1
    };
    c.active = Some(index);
    t.menu = None;
    c.full = false;
    c.result = None;
    tx.scroll_to_instant("comments-scroll", 0., 0.);
    tx.focus("comment-editor", true);
}

pub(crate) fn escape(s: &mut State) -> bool {
    if !super::visible(s) {
        return false;
    }
    let d = &mut s.queue.comments;
    if d.compose.delete.take().is_some() {
        return true;
    }
    if let Some(t) = d.thread.as_mut()
        && (t.open.take().is_some() || t.menu.take().is_some())
    {
        return true;
    }
    !d.compose.busy() && d.compose.active.take().is_some()
}

fn press(s: &mut State, generation: u64, action: Action, id: Option<String>) {
    if !current(s, generation) || crate::account::pending(s) {
        return;
    }
    let post = s.post();
    let d = &mut s.queue.comments;
    let c = &mut d.compose;
    if c.busy() || d.pending.is_some() || d.cooldown.is_some_and(|at| at > Instant::now()) {
        return;
    }
    let Some(t) = d.thread.as_mut() else { return };
    if t.failed.is_some() {
        return;
    }
    let Some(key) = key(t, action, id) else {
        return;
    };
    let Some(page) = t.page.as_ref() else { return };
    if action == Action::Delete && c.delete.take() != key.id.clone().map(|id| (generation, id)) {
        return;
    }
    let (text, revision) = if action.editor() {
        let Some(draft) = c.draft_mut() else { return };
        if draft.key != key || !draft.matches(page) {
            return;
        }
        if draft.uncertain && !draft.warned {
            draft.warned = true;
            return;
        }
        (draft.edit.text.as_str(), draft.revision)
    } else {
        ("", 0)
    };
    let Some(send) = page.submission(action, key.id.as_deref(), text) else {
        return;
    };
    let source = t.source.clone();
    let catalog = s.transport.catalog.clone();
    let valid = Arc::new(AtomicBool::new(true));
    c.sending = Some(Sending {
        key,
        revision,
        valid: valid.clone(),
        generation,
    });
    c.result = None;
    t.menu = None;
    drop(task::boxed_on(&s.transport.runtime, async move {
        let result = match &*source {
            Source::Live(api) if !cfg!(feature = "probe") => {
                api.send_comment(send, || {
                    valid.load(Ordering::Acquire) && catalog.accepts_write(&source)
                })
                .await
            }
            Source::Fixtures(_) => Outcome::Sent,
            _ => Outcome::Cancelled,
        };
        post.send(move |s| finish(s, &valid, result));
    }));
}

fn finish(s: &mut State, valid: &Arc<AtomicBool>, result: Outcome) {
    let d = &mut s.queue.comments;
    let c = &mut d.compose;
    if c.sending
        .as_ref()
        .is_none_or(|send| !Arc::ptr_eq(&send.valid, valid))
    {
        return;
    }
    let Some(send) = c.sending.take() else { return };
    let sent = matches!(result, Outcome::Sent | Outcome::Held);
    if let Some(draft) = c.draft_mut()
        && draft.key == send.key
        && draft.revision == send.revision
    {
        if sent {
            c.discard()
        } else if result == Outcome::Unknown {
            draft.uncertain = true;
            draft.warned = false
        }
    }
    if let Outcome::Wait(n) = result {
        d.cooldown = Instant::now().checked_add(Duration::from_secs(n))
    }
    c.result = Some((send.key.clone(), result));
    if send.generation != d.generation {
        return;
    }
    if let Some(page) = d.thread.as_mut().and_then(|t| t.page.as_mut()) {
        if matches!(result, Outcome::Expired | Outcome::Cancelled) {
            page.actor = None
        }
        if sent && let Some(id) = &send.key.id {
            if let Some(vote) = send.key.action.vote()
                && let Some(r) = page.rows.iter_mut().find(|r| r.id == *id)
            {
                r.vote = vote
            }
            if send.key.action == Action::Delete {
                let mut deleted = std::collections::HashSet::from([id.clone()]);
                page.rows.retain(|r| {
                    if r.parent.as_ref().is_some_and(|p| deleted.contains(p)) {
                        deleted.insert(r.id.clone());
                    }
                    !deleted.contains(&r.id)
                });
                d.generation = d.generation.wrapping_add(1);
            }
        }
    }
    if (sent && send.key.action.editor()
        || result == Outcome::Unknown && send.key.action.vote().is_some())
        && super::visible(s)
    {
        request(s, Read::First)
    }
}

pub(crate) fn asking(s: &State) -> bool {
    super::visible(s) && s.queue.comments.compose.delete.is_some()
}
pub(crate) fn cancel_delete(s: &mut State) -> bool {
    s.queue.comments.compose.delete.take().is_some()
}

pub(crate) fn confirmation(s: &State, width: f32) -> Option<El> {
    if !asking(s) {
        return None;
    }
    let (generation, id) = s.queue.comments.compose.delete.clone()?;
    let t = s.queue.comments.thread.as_deref()?;
    let page = t.page.as_ref()?;
    let actor = actor(page)?;
    let title = s.tr(/* tr */ "Delete this comment and its replies?");
    let cancel = s.tr("Cancel");
    let delete = s.tr("Delete");
    let actions = dialog::answers(
        dialog::wide(width) - 40.,
        [
            (
                &*cancel,
                dialog::answer(s, "comment-keep", &cancel, false)
                    .autofocus()
                    .on_press(|s: &mut State| {
                        cancel_delete(s);
                    }),
            ),
            (
                &*delete,
                dialog::danger(s, "comment-delete-confirm", &delete).on_press(
                    move |s: &mut State| press(s, generation, Action::Delete, Some(id.clone())),
                ),
            ),
        ],
    );
    let name = format!("{} · {}", actor.name, actor.handle);
    Some(dialog::question(
        s,
        "comment-delete-card",
        &title,
        width,
        [
            dialog::title(s, &title),
            words(&name, Type::Text, s.look.ink),
            words(
                &s.tr(/* tr */ "This can't be undone."),
                Type::Text,
                s.look.ink2,
            ),
        ],
        actions,
    ))
}

use super::view::{icon, word};

pub(super) fn composer(s: &State, t: &Thread, page: &Page) -> El {
    let d = &s.queue.comments;
    let c = &d.compose;
    let generation = d.generation;
    let mut panel = col().key("comment-compose").w_full().gap(8.).items_start();
    if matches!(&*t.source, Source::SignedOut(_)) {
        return panel.child(
            word(s, "comment-sign-in", &s.tr(/* tr */ "Sign in to comment"))
                .on_press(|s: &mut State| s.navigate(crate::Page::Account)),
        );
    }
    let Some(actor) = actor(page) else {
        return panel
            .child(words(
                &s.tr("Couldn't verify your channel. Check your account."),
                Type::Text,
                s.look.light.ink2,
            ))
            .child(
                word(s, "comments-account", &s.tr("Account"))
                    .on_press(|s: &mut State| s.navigate(crate::Page::Account)),
            );
    };
    let label = s
        .tr(/* tr */ "Posting as {}")
        .replace("{}", &format!("{} · {}", actor.name, actor.handle));
    panel = panel.child(words(&label, Type::SecondLine, s.look.light.ink2));
    if c.busy() {
        panel = panel
            .child(words(&s.tr(/* tr */ "Sending…"), Type::Text, s.look.light.ink).role("status"))
    }
    if let Some((key, result)) = &c.result
        && key.channel == actor.scope()
        && key.video == t.target.0.0
    {
        let text = s.tr(match result {
            Outcome::Sent =>
            /* tr */
            {
                "Sent"
            }
            Outcome::Held =>
            /* tr */
            {
                "Held for review"
            }
            Outcome::Unknown =>
            /* tr */
            {
                "We couldn't confirm whether this was sent."
            }
            Outcome::Expired =>
            /* tr */
            {
                "Sign in again to comment."
            }
            Outcome::Refused =>
            /* tr */
            {
                "YouTube declined this change."
            }
            Outcome::Wait(_) => "Please wait before trying again.",
            Outcome::Cancelled =>
            /* tr */
            {
                "Nothing sent. Check your channel and refresh."
            }
        });
        panel = panel.child(words(&text, Type::Text, s.look.light.ink).role("status"));
        if matches!(
            result,
            Outcome::Unknown | Outcome::Cancelled | Outcome::Expired
        ) {
            panel = panel.child(
                word(s, "check-comment", &s.tr(/* tr */ "Check again"))
                    .on_press(|s: &mut State| request(s, Read::First)),
            );
        }
    }
    if c.full {
        panel = panel.child(words(
            &s.tr(/* tr */ "Discard a draft to start another."),
            Type::Text,
            s.look.light.ink,
        ))
    }
    if c.draft().is_none_or(|v| v.key.channel != actor.scope()) {
        for (i, draft) in c
            .drafts
            .iter()
            .enumerate()
            .filter(|(_, dr)| dr.key.channel == actor.scope())
        {
            let label = s.tr(/* tr */ "Draft for {}").replace("{}", &draft.title);
            panel = panel.child(word(s, &format!("draft-{i}"), &label).on_press(
                move |s: &mut State| {
                    if current(s, generation) && !s.queue.comments.compose.busy() {
                        s.queue.comments.compose.active = Some(i)
                    }
                },
            ));
        }
        if !page.paused && page.forms.allows(Action::Post) {
            let label = s.tr(/* tr */ "Add a comment");
            let add = parts::target(&s.look, Say::new("comment-add", &label), false)
                .grow(1.)
                .min_w(0.)
                .h(36.)
                .px(10.)
                .radius(10.)
                .fill(s.look.field)
                .child(parts::say(&label, Type::Text, s.look.light.ink2).grow(1.))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    start(s, tx, generation, Action::Post, None)
                });
            panel = panel.child(
                row()
                    .w_full()
                    .gap(10.)
                    .center_y()
                    .child(super::pictures::avatar(
                        s,
                        actor.photo.as_deref(),
                        &actor.name,
                        32.,
                    ))
                    .child(add),
            );
        }
    }
    let mut editor = col().key("comment-editor-body").w_full().gap(8.);
    if let Some(draft) = c.draft().filter(|d| d.key.channel == actor.scope()) {
        let key = draft.key.clone();
        let other = key.video != t.target.0.0;
        let context = if key.action == Action::Reply {
            s.tr(/* tr */ "Reply to {}").replace("{}", &draft.name)
        } else {
            draft.title.clone()
        };
        editor = editor.child(words(&context, Type::Label, s.look.light.ink));
        if other {
            editor = editor.child(words(
                &s.tr("Draft for {}").replace("{}", &draft.title),
                Type::Text,
                s.look.light.ink2,
            ))
        }
        let active = c.active;
        let field = rune::text_input(&draft.edit, Type::Text.style())
            .key("comment-editor")
            .label(s.tr(/* tr */ "Comment"))
            .w_full()
            .h(90.)
            .padding(10.)
            .radius(10.)
            .fill(s.look.field)
            .color(s.look.ink)
            .border(1., s.look.field_edge)
            .selection_style(s.look.selection())
            .wrap_anywhere()
            .max_len(20000)
            .return_inserts_newline(true)
            .read_only(c.busy())
            .on_edit_opt(move |s: &mut State| {
                let c = &mut s.queue.comments.compose;
                if c.active != active || c.busy() {
                    return None;
                }
                Some(&mut c.draft_mut()?.edit)
            })
            .on_input_change(|s: &mut State, _| {
                let c = &mut s.queue.comments.compose;
                c.warning = false;
                if let Some(d) = c.draft_mut() {
                    d.revision = d.revision.wrapping_add(1);
                    d.warned = false
                }
            });
        editor = editor.child(field);
        if draft.edit.text.encode_utf16().count() > 10000 {
            editor = editor.child(words(
                &s.tr(/* tr */ "Shorten your comment to 10,000 characters."),
                Type::Text,
                s.look.ink,
            ));
        } else if !other && !draft.matches(page) {
            editor = editor.child(words(
                &s.tr(
                    /* tr */
                    "The original changed or is missing. You can still copy your draft.",
                ),
                Type::Text,
                s.look.ink,
            ));
        } else if draft.uncertain {
            editor = editor.child(words(
                &s.tr(/* tr */ "Sending again could create a duplicate."),
                Type::Text,
                s.look.ink,
            ));
        }
        let mut actions = row().gap(10.).center_y().flex_wrap();
        if !c.busy() {
            let keep = if other {
                /* tr */
                "See current discussion"
            } else {
                /* tr */
                "Keep draft"
            };
            actions = actions
                .child(
                    word(s, "comment-keep-draft", &s.tr(keep))
                        .on_press(|s: &mut State| s.queue.comments.compose.active = None),
                )
                .child(
                    word(s, "comment-discard", &s.tr(/* tr */ "Discard"))
                        .on_press(|s: &mut State| s.queue.comments.compose.discard()),
                );
        }
        if !other && draft.matches(page) && !page.paused && t.failed.is_none() {
            let name = if draft.uncertain && draft.warned {
                s.tr(/* tr */ "Send again")
            } else {
                s.tr(match key.action {
                    Action::Edit =>
                    /* tr */
                    {
                        "Save changes"
                    }
                    Action::Reply =>
                    /* tr */
                    {
                        "Reply publicly"
                    }
                    _ =>
                    /* tr */
                    {
                        "Post publicly"
                    }
                })
            };
            let enabled =
                !c.busy() && valid_text(&draft.edit.text) && draft.edit.text != draft.original;
            let can = if enabled { Can::Yes } else { Can::Busy };
            let mut submit = button::pill(
                &s.look,
                Say::new(
                    &format!("comment-submit-{generation}-{}", draft.revision),
                    &name,
                )
                .can(can),
                true,
                None,
            );
            if enabled {
                submit = submit.on_press(move |s: &mut State, tx: &mut Tx| {
                    if !tx.key_repeat() && tx.press_clicks() <= 1 {
                        press(s, generation, key.action, key.id.clone())
                    }
                })
            }
            actions = actions.child(submit);
        }
        editor = editor.child(actions);
    }
    panel.child(motion::opens(
        editor,
        c.draft().is_some_and(|v| v.key.channel == actor.scope()),
        s.wheel.reduced.get(),
    ))
}

pub(super) fn actions(s: &State, page: &Page, r: &Comment, n: usize, generation: u64) -> El {
    let c = &s.queue.comments.compose;
    let vote = c
        .sending
        .as_ref()
        .filter(|p| p.key.id.as_ref() == Some(&r.id))
        .and_then(|p| p.key.action.vote())
        .unwrap_or(r.vote);
    let mut line = row().center_y().min_h(32.).flex_wrap().gap(8.);
    for up in [true, false] {
        let (action, label, glyph, on) = match (up, vote) {
            (true, Vote::Like) => (
                Action::Unlike,
                /* tr */ "Remove like",
                Glyph::Approved,
                On::Icon,
            ),
            (false, Vote::Dislike) => (
                Action::Undislike,
                /* tr */ "Remove dislike",
                Glyph::Disliked,
                On::Icon,
            ),
            (true, _) => (
                Action::Like,
                /* tr */ "Like comment",
                Glyph::ThumbUp,
                On::Off,
            ),
            (false, _) => (
                Action::Dislike,
                /* tr */ "Dislike comment",
                Glyph::ThumbDown,
                On::Off,
            ),
        };
        let name = s.tr(label);
        if actor(page).is_some_and(|a| r.allows(a, action)) && !c.busy() {
            let id = r.id.clone();
            line = line.child(
                icon(s, &format!("comment-{action:?}-{n}"), &name, glyph, on).on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        if !tx.key_repeat() && tx.press_clicks() <= 1 {
                            press(s, generation, action, Some(id.clone()))
                        }
                    },
                ),
            );
        } else if up || actor(page).is_some() {
            line = line.child(
                rune::el()
                    .size(32., 32.)
                    .center()
                    .child(glyph.el(18., s.look.light.ink2)),
            )
        }
        if up {
            let count = if vote == Vote::Like && !r.liked.is_empty() {
                &r.liked
            } else {
                &r.likes
            };
            line = line.child(parts::say(count, Type::SecondLine, s.look.light.ink2));
        }
    }
    if !page.paused && actor(page).is_some_and(|a| r.allows(a, Action::Reply)) {
        let id = r.id.clone();
        line = line.child(
            word(s, &format!("comment-reply-{n}"), &s.tr(/* tr */ "Reply")).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    start(s, tx, generation, Action::Reply, Some(id.clone()))
                },
            ),
        );
    }
    line
}

pub(super) fn own(s: &State, t: &Thread, r: &Comment, generation: u64, mut menu: El) -> El {
    let Some(actor) = t.page.as_ref().and_then(actor) else {
        return menu;
    };
    if r.allows(actor, Action::Edit) {
        let id = r.id.clone();
        menu = menu.child(word(s, "comment-edit", &s.tr("Edit")).on_press(
            move |s: &mut State, tx: &mut Tx| {
                start(s, tx, generation, Action::Edit, Some(id.clone()))
            },
        ));
    }
    if r.allows(actor, Action::Delete) {
        let id = r.id.clone();
        menu = menu.child(word(s, "comment-delete", &s.tr("Delete")).on_press(
            move |s: &mut State| {
                if current(s, generation) && !s.queue.comments.compose.busy() {
                    s.queue.comments.compose.delete = Some((generation, id.clone()));
                }
            },
        ));
    }
    menu
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use crate::queue::comments::{preview, sync};
    fn setup() -> State {
        let mut s = crate::probe::start("still-comments", true).unwrap();
        let d = &mut s.queue.comments;
        let t = d.thread.as_ref().unwrap();
        d.compose.drafts.push(Draft {
            key: key(t, Action::Post, None).unwrap(),
            title: "test".into(),
            name: String::new(),
            original: String::new(),
            edit: TextEdit::new("one press"),
            revision: 1,
            uncertain: false,
            warned: false,
        });
        d.compose.active = Some(0);
        s
    }
    #[test]
    fn one_press_locks_the_draft_and_an_unknown_answer_needs_a_duplicate_warning() {
        let mut s = setup();
        let generation = s.queue.comments.generation;
        let held = s.hold_reply(|s| press(s, generation, Action::Post, None));
        let valid = s
            .queue
            .comments
            .compose
            .sending
            .as_ref()
            .unwrap()
            .valid
            .clone();
        press(&mut s, generation, Action::Post, None);
        assert!(Arc::ptr_eq(
            &s.queue.comments.compose.sending.as_ref().unwrap().valid,
            &valid
        ));
        finish(&mut s, &valid, Outcome::Unknown);
        held(&mut s);
        sync(&mut s);
        let c = &s.queue.comments.compose;
        assert!(!c.busy() && c.draft().unwrap().uncertain);
        press(&mut s, generation, Action::Post, None);
        assert!(!s.queue.comments.compose.busy());
        assert!(s.queue.comments.compose.draft().unwrap().warned);
    }

    #[test]
    fn closing_preserves_text_but_a_new_recording_or_cancelled_delete_cannot_send() {
        let mut s = setup();
        let generation = s.queue.comments.generation;
        crate::queue::select(&mut s, crate::queue::Tab::UpNext);
        preview(&mut s);
        assert_eq!(
            s.queue.comments.compose.draft().unwrap().edit.text,
            "one press"
        );
        s.queue.comments.compose.delete = Some((generation, "reply".into()));
        assert!(cancel_delete(&mut s));
        press(&mut s, generation, Action::Delete, Some("reply".into()));
        assert!(!s.queue.comments.compose.busy());
        let p = s.player.as_mut().unwrap();
        p.current = Some(p.upcoming[0].clone());
        let first = s.hold_reply(sync);
        first(&mut s);
        let now = s.queue.comments.generation;
        press(&mut s, now, Action::Post, None);
        assert!(!s.queue.comments.compose.busy());
        assert_eq!(
            s.queue.comments.compose.draft().unwrap().edit.text,
            "one press"
        );
    }
}
