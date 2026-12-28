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
    sent_until: Option<Instant>,
    pub(super) delete: Option<(u64, String)>,
    full: bool,
    warning: bool,
    ask_discard: bool,
}
impl Compose {
    pub(super) fn cancel(&mut self) {
        self.delete = None;
        self.ask_discard = false;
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
        s.notice(s.tr(/* tr */ "Changing accounts clears comment drafts. A pending comment may still be posted. Choose again to continue."));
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
    c.delete = None;
    t.open = None;
    c.full = false;
    c.result = None;
    if action == Action::Post {
        tx.scroll_to_instant("comments-scroll", 0., 0.);
    } else {
        tx.scroll_into_view("comment-editor");
    }
    tx.focus("comment-editor", true);
}

pub(crate) fn escape(s: &mut State, tx: &mut Tx) -> bool {
    if !super::visible(s) {
        return false;
    }
    let d = &mut s.queue.comments;
    if let Some((_, id)) = &d.compose.delete {
        if let Some(i) = d
            .thread
            .as_ref()
            .and_then(|t| t.page.as_ref())
            .and_then(|p| p.rows.iter().position(|row| row.id == *id))
        {
            tx.return_focus(format!("comment-delete-{i}"), tx.focus_visible());
        }
        cancel_delete(s);
        return true;
    }
    if let Some(t) = d.thread.as_mut()
        && t.open.take().is_some()
    {
        return true;
    }
    if d.compose.busy() || d.compose.active.is_none() {
        return false;
    }
    cancel_editor(s, tx);
    true
}

/// An edit hides its menu and closing a draft removes the focused field.
/// Follow the comment id in case the listener refreshed or sorted the list.
fn discard_editor(s: &mut State, tx: &mut Tx) {
    let d = &mut s.queue.comments;
    let page = d.thread.as_ref().and_then(|t| t.page.as_ref());
    let button = (|| {
        let draft = d.compose.draft()?;
        let id = inline(d.thread.as_ref()?, draft)?;
        let page = page?;
        let (i, row) = page.rows.iter().enumerate().find(|(_, r)| r.id == id)?;
        match draft.key.action {
            Action::Reply if !page.paused && row.allows(page.actor.as_ref()?, Action::Reply) => {
                Some(format!("comment-reply-{i}"))
            }
            Action::Edit => Some(format!("comment-edit-{i}")),
            _ => None,
        }
    })();
    let to = button.unwrap_or_else(|| {
        if page.is_some_and(|p| p.actor.is_some() && !p.paused && p.forms.allows(Action::Post)) {
            "comment-add".to_owned()
        } else {
            "queue-tab-comments".to_owned()
        }
    });
    d.compose.discard();
    tx.scroll_into_view(to.clone());
    tx.return_focus(to, tx.focus_visible());
}

fn cancel_editor(s: &mut State, tx: &mut Tx) {
    let c = &mut s.queue.comments.compose;
    if c.busy() {
        return;
    }
    if let Some(draft) = c.draft() {
        if draft.edit.text == draft.original {
            discard_editor(s, tx);
        } else {
            c.ask_discard = true;
        }
    }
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
    if action == Action::Delete
        && !c
            .delete
            .as_ref()
            .is_some_and(|(g, id)| *g == generation && Some(id) == key.id.as_ref())
    {
        return;
    }
    let (text, revision) = if action.editor() {
        let Some(draft) = c.draft_mut() else { return };
        if draft.key != key || !draft.matches(page) || draft.edit.text == draft.original {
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
    let fixture = if matches!(&*t.source, Source::Fixtures(_))
        && matches!(action, Action::Post | Action::Reply)
    {
        let mut fixture = Page::default();
        fixture.rows.push(Comment {
            id: format!("posted-{generation}"),
            parent: key.id.clone(),
            author: "@mira".into(),
            text: text.to_owned(),
            when: "just now".into(),
            ..Default::default()
        });
        fixture.fixture_actions();
        fixture.rows.pop()
    } else {
        None
    };
    let source = t.source.clone();
    let catalog = s.transport.catalog.clone();
    let valid = Arc::new(AtomicBool::new(true));
    if action != Action::Delete {
        c.delete = None;
    }
    c.sending = Some(Sending {
        key,
        revision,
        valid: valid.clone(),
        generation,
    });
    c.result = None;
    t.open = None;
    drop(task::boxed_on(&s.transport.runtime, async move {
        let (result, created) = match &*source {
            Source::Live(api) if !cfg!(feature = "probe") => {
                api.send_comment_with_row(send, || {
                    valid.load(Ordering::Acquire) && catalog.accepts_write(&source)
                })
                .await
            }
            Source::Fixtures(_) => (Outcome::Sent, fixture),
            _ => (Outcome::Cancelled, None),
        };
        post.send(move |s| finish(s, &valid, result, created));
    }));
}

fn finish(s: &mut State, valid: &Arc<AtomicBool>, result: Outcome, created: Option<Comment>) {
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
    let mut edited = None;
    if let Some(draft) = c.draft_mut()
        && draft.key == send.key
        && draft.revision == send.revision
    {
        if sent {
            if result == Outcome::Sent && send.key.action == Action::Edit {
                edited = Some(draft.edit.text.clone());
            }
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
    c.sent_until = (result == Outcome::Sent).then(|| Instant::now() + Duration::from_secs(2));
    if send.generation != d.generation {
        return;
    }
    if let Some(t) = d.thread.as_mut() {
        if result == Outcome::Sent
            && let Some(row) = created
        {
            let id = row.id.clone();
            if t.insert_created(row) {
                t.pictures.cancel();
                if let Some((key, _)) = &mut c.result {
                    key.id = Some(id);
                }
                d.generation = d.generation.wrapping_add(1);
            }
            return;
        }
        let Some(page) = t.page.as_mut() else { return };
        if matches!(result, Outcome::Expired | Outcome::Cancelled) {
            page.actor = None
        }
        if sent && let Some(id) = &send.key.id {
            if let Some(r) = page.rows.iter_mut().find(|r| r.id == *id) {
                if let Some(vote) = send.key.action.vote() {
                    r.vote = vote;
                }
                if let Some(text) = edited {
                    r.accept_edit(&text, &send.key.video);
                }
            }
            if send.key.action == Action::Delete {
                c.delete = None;
                c.result = None;
                let mut deleted = std::collections::HashSet::from([id.clone()]);
                page.rows.retain(|r| {
                    if r.parent.as_ref().is_some_and(|p| deleted.contains(p)) {
                        deleted.insert(r.id.clone());
                    }
                    !deleted.contains(&r.id)
                });
                t.pictures.cancel();
                if t.removed.len() == 500 {
                    t.removed.pop_front();
                }
                t.removed.push_back(id.clone());
                t.posted.retain(|id| !deleted.contains(id));
                t.expanded.retain(|id| !deleted.contains(id));
                d.generation = d.generation.wrapping_add(1);
            }
        }
    }
    if result == Outcome::Unknown
        && send.key.action.vote().is_some()
        && let Some(id) = &send.key.id
        && super::visible(s)
    {
        request(s, Read::Check(id.clone()))
    }
}

pub(super) fn status(s: &State, t: &Thread, r: &Comment) -> Option<String> {
    let c = &s.queue.comments.compose;
    if let Some(send) = &c.sending
        && send.key.action.vote().is_some()
        && send.key.id.as_ref() == Some(&r.id)
        && send.generation == s.queue.comments.generation
    {
        return Some(s.tr("Sending…"));
    }
    let (key, result) = c.result.as_ref()?;
    (*result == Outcome::Sent
        && key.id.as_ref() == Some(&r.id)
        && t.target.0.0 == key.video
        && t.page.as_ref()?.actor.as_ref()?.scope() == key.channel)
        .then(|| message(s, *result))
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let c = &mut s.queue.comments.compose;
    if let Some(end) = c.sent_until {
        if let Some(wait) = end.checked_duration_since(Instant::now()) {
            tx.wake_after(wait);
        } else {
            c.sent_until = None;
            if matches!(c.result, Some((_, Outcome::Sent))) {
                c.result = None;
                return true;
            }
        }
    }
    false
}

pub(crate) fn discarding(s: &State) -> bool {
    super::visible(s) && s.queue.comments.compose.ask_discard
}

fn asking(s: &State) -> bool {
    super::visible(s)
        && (s.queue.comments.compose.delete.is_some() || s.queue.comments.compose.ask_discard)
}
pub(crate) fn cancel_delete(s: &mut State) -> bool {
    let c = &mut s.queue.comments.compose;
    if std::mem::take(&mut c.ask_discard) {
        return true;
    }
    if c.delete.take().is_none() {
        return false;
    }
    if c.result
        .as_ref()
        .is_some_and(|(key, _)| key.action == Action::Delete)
    {
        c.result = None;
    }
    true
}

pub(crate) fn confirmation(s: &State, width: f32) -> Option<El> {
    if !discarding(s) {
        return None;
    }
    let title = s.tr(/* tr */ "Discard your draft?");
    let keep = s.tr(/* tr */ "Keep editing");
    let discard = s.tr("Discard");
    let answers = dialog::answers(
        dialog::wide(width) - 40.,
        [
            (
                &*keep,
                dialog::answer(s, "comment-keep-editing", &keep, false)
                    .autofocus()
                    .on_press(|s: &mut State| {
                        cancel_delete(s);
                    }),
            ),
            (
                &*discard,
                dialog::danger(s, "comment-discard", &discard).on_press(
                    |s: &mut State, tx: &mut Tx| {
                        if std::mem::take(&mut s.queue.comments.compose.ask_discard) {
                            discard_editor(s, tx);
                        }
                    },
                ),
            ),
        ],
    );
    Some(dialog::question(
        s,
        "comment-discard-card",
        &title,
        width,
        [dialog::title(s, &title)],
        answers,
    ))
}

pub(super) fn delete_prompt(
    s: &State,
    t: &Thread,
    page: &Page,
    r: &Comment,
    n: usize,
    generation: u64,
) -> El {
    let c = &s.queue.comments.compose;
    let still = s.wheel.reduced.get();
    let place = col().key(format!("delete-place-{n}")).w_full();
    if !c
        .delete
        .as_ref()
        .is_some_and(|(g, id)| *g == generation && *id == r.id)
    {
        return motion::opens(place, false, still);
    }
    let id = r.id.clone();
    let title = if r.more.is_some()
        || (!r.replies.is_empty() && r.replies != "0")
        || page
            .rows
            .iter()
            .any(|child| child.parent.as_ref() == Some(&id))
    {
        s.tr(/* tr */ "Delete this comment and its replies?")
    } else {
        s.tr(/* tr */ "Delete this comment?")
    };
    let cancel = s.tr("Cancel");
    let delete = s.tr("Delete");
    // A read can keep the row but still block a write. Explain why
    // without dismissing the question for a different comment.
    let blocked = t.reading.is_some()
        || t.failed.is_some()
        || c.busy()
        || page.actor.is_none()
        || s.queue
            .comments
            .cooldown
            .is_some_and(|end| end > Instant::now());
    let note = if let Some((_, reason)) = &t.failed {
        super::view::failure(s, *reason)
    } else if let Some((key, result)) = &c.result
        && key.action == Action::Delete
        && key.id.as_ref() == Some(&id)
    {
        message(s, *result)
    } else if c.busy() {
        s.tr(/* tr */ "Sending…")
    } else if t.reading.is_some() {
        s.tr("Loading…")
    } else {
        s.tr(/* tr */ "This can't be undone.")
    };
    let actions = row()
        .w_full()
        .center_y()
        .gap(8.)
        .flex_wrap()
        .child(
            button::pill(&s.look, Say::new("comment-keep", &cancel), false, None).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    cancel_delete(s);
                    tx.return_focus(format!("comment-delete-{n}"), tx.focus_visible());
                },
            ),
        )
        .child(rune::el().grow(1.))
        .child(
            dialog::danger(s, "comment-delete-confirm", &delete)
                .disabled(blocked)
                .opacity(if blocked { 0.45 } else { 1. })
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if !tx.key_repeat() && tx.press_clicks() <= 1 {
                        press(s, generation, Action::Delete, Some(id.clone()))
                    }
                }),
        );
    let card = col()
        .key("comment-delete-card")
        .w_full()
        .gap(6.)
        .py(8.)
        .child(rune::el().h(1.).w_full().fill(s.look.still))
        .child(words(&title, Type::RowTitle, s.look.light.ink))
        .child(words(&note, Type::Text, s.look.light.ink2).role("status"))
        .child(actions);
    motion::opens(place.child(motion::answers(card, still)), true, still)
}

use super::view::{icon, word};

fn message(s: &State, result: Outcome) -> String {
    s.tr(match result {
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
            "Nothing was sent. Check your account and refresh."
        }
    })
}

pub(super) fn problem(s: &State, t: &Thread, page: &Page, row: Option<&Comment>) -> Option<El> {
    let c = &s.queue.comments.compose;
    let (key, result) = c.result.as_ref()?;
    if *result == Outcome::Sent
        || key.channel != page.actor.as_ref()?.scope()
        || key.video != t.target.0.0
        || (key.action == Action::Delete
            && c.delete
                .as_ref()
                .is_some_and(|(_, id)| Some(id) == key.id.as_ref()))
    {
        return None;
    }
    let at = key.id.as_deref().and_then(|id| t.row(id));
    if at.map(|r| &r.id) != row.map(|r| &r.id) {
        return None;
    }
    let mut note = col()
        .key("comment-problem")
        .w_full()
        .items_start()
        .gap(6.)
        .child(words(&message(s, *result), Type::Text, s.look.light.ink).role("status"));
    if *result == Outcome::Unknown {
        let read = if key.action.vote().is_some()
            && let Some(r) = at
        {
            Read::Check(r.id.clone())
        } else {
            Read::Refresh
        };
        note = note.child(
            word(s, "check-comment", &s.tr(/* tr */ "Check again"))
                .on_press(move |s: &mut State| request(s, read.clone())),
        );
    }
    Some(motion::answers(note, s.wheel.reduced.get()))
}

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
        if page.no_channel {
            return panel
                .child(words(
                    &s.tr(/* tr */ "You need a YouTube channel to comment."),
                    Type::SecondLine,
                    s.look.light.ink2,
                ))
                .child(
                    button::pill(
                        &s.look,
                        Say::new("comment-create-channel", &s.tr(/* tr */ "Create one")),
                        false,
                        None,
                    )
                    .on_press(move |s: &mut State| {
                        if current(s, generation) && !cfg!(feature = "probe") {
                            let _ = featherplay_platform::open::url("https://www.youtube.com/");
                        }
                    }),
                );
        }
        return panel
            .child(words(
                &s.tr("Couldn't verify your channel. Check your account."),
                Type::Text,
                s.look.light.ink2,
            ))
            .child(
                button::pill(
                    &s.look,
                    Say::new("comments-account", &s.tr("Account")),
                    false,
                    None,
                )
                .on_press(|s: &mut State| s.navigate(crate::Page::Account)),
            );
    };
    panel = panel.children(problem(s, t, page, None));
    if c.full {
        panel = panel.child(words(
            &s.tr(/* tr */ "Discard a draft to start another."),
            Type::Text,
            s.look.light.ink,
        ))
    }
    let top = if c
        .draft()
        .is_none_or(|v| v.key.channel != actor.scope() || inline(t, v).is_some())
    {
        for (i, draft) in c
            .drafts
            .iter()
            .enumerate()
            .filter(|(i, dr)| dr.key.channel == actor.scope() && c.active != Some(*i))
        {
            let label = s.tr(/* tr */ "Draft for {}").replace("{}", &draft.title);
            panel = panel.child(word(s, &format!("draft-{i}"), &label).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    if current(s, generation) && !s.queue.comments.compose.busy() {
                        s.queue.comments.compose.active = Some(i);
                        tx.scroll_into_view("comment-editor");
                        tx.focus("comment-editor", true);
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
                .fill(ground(s))
                .child(parts::say(&label, Type::Text, s.look.light.ink2).grow(1.))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    start(s, tx, generation, Action::Post, None)
                });
            row()
                .key("comment-rest")
                .w_full()
                .gap(10.)
                .center_y()
                .child(super::pictures::avatar(
                    s,
                    actor.photo.as_deref(),
                    &actor.name,
                    32.,
                ))
                .child(add)
        } else {
            return panel;
        }
    } else {
        editor(s, t, page, None)
    };
    // Measure both faces in the same slot. Stacking the resting row above
    // a collapsing editor would briefly reserve both heights.
    let still = s.wheel.reduced.get();
    let face = motion::answers(top, still);
    let content = col()
        .key("comment-top-content")
        .w_full()
        .shrink_by(0.)
        .child(face);
    let height = rune::memo::layout_with("comment-top-content", |r| r[3]).unwrap_or(36.);
    // Clip the moving face without trimming either button's focus ring.
    let ring = 4.;
    panel.child(motion::fits(
        col()
            .key("comment-top-place")
            .w_full()
            .pt(ring)
            .my(-ring)
            .clip_y()
            .child(content),
        height + 2. * ring,
        still,
    ))
}

// A row can leave the viewport at any time. It only renders a borrowed
// editor. The text, undo history and selection live in the discussion.
fn inline<'a>(t: &Thread, draft: &'a Draft) -> Option<&'a str> {
    if t.target.0.0 != draft.key.video {
        return None;
    }
    let id = draft.key.id.as_deref()?;
    let mut row = t.row(id)?;
    while let Some(parent) = &row.parent {
        if !t.expanded.contains(parent) {
            return None;
        }
        row = t.row(parent)?;
    }
    Some(id)
}

pub(super) fn editing(s: &State, t: &Thread, page: &Page, r: &Comment) -> bool {
    s.queue.comments.compose.draft().is_some_and(|d| {
        d.key.action == Action::Edit
            && page
                .actor
                .as_ref()
                .is_some_and(|a| d.key.channel == a.scope())
            && inline(t, d) == Some(r.id.as_str())
    })
}

fn ground(s: &State) -> rune::Color {
    if s.look.edge.is_some() {
        s.look.field
    } else {
        s.look.field.alpha(0.55)
    }
}

pub(super) fn editor(s: &State, t: &Thread, page: &Page, at: Option<usize>) -> El {
    let c = &s.queue.comments.compose;
    let generation = s.queue.comments.generation;
    let id = at.map(|i| page.rows[i].id.as_str());
    let place = at.map_or_else(|| "head".to_owned(), |i| format!("row-{i}"));
    let mut editor = col()
        .key(format!("comment-editor-body-{place}"))
        .w_full()
        .gap(6.);
    let open = c
        .draft()
        .zip(page.actor.as_ref())
        .filter(|(d, a)| d.key.channel == a.scope() && inline(t, d) == id);
    if let Some((draft, actor)) = open {
        let key = draft.key.clone();
        let other = key.video != t.target.0.0;
        if other {
            editor = editor.child(words(
                &s.tr("Draft for {}").replace("{}", &draft.title),
                Type::Label,
                s.look.light.ink,
            ));
        }
        let channel = s
            .tr(/* tr */ "Posting publicly as {}")
            .replace("{}", &format!("{} · {}", actor.name, actor.handle));
        editor = editor.child(words(&channel, Type::SecondLine, s.look.light.ink2).wrap_anywhere());
        let hint = match key.action {
            Action::Reply => s.tr(/* tr */ "Reply to {}").replace("{}", &draft.name),
            Action::Edit => s.tr("Edit comment"),
            _ => s.tr("Add a comment"),
        };
        let label = if key.action == Action::Post {
            s.tr(/* tr */ "Comment")
        } else {
            hint.clone()
        };
        let can_send = !other && draft.matches(page) && !page.paused && t.failed.is_none();
        let enabled = can_send
            && !c.busy()
            && s.queue.comments.pending.is_none()
            && !s
                .queue
                .comments
                .cooldown
                .is_some_and(|at| at > Instant::now())
            && valid_text(&draft.edit.text)
            && draft.edit.text != draft.original;
        let shortcut = key.clone();
        let active = c.active;
        let field = rune::text_input(&draft.edit, Type::Text.style())
            .key("comment-editor")
            .label(label)
            .w_full()
            .min_h(42.)
            .max_h(140.)
            .placeholder(hint, s.look.light.ink2)
            .reveal_caret_on_focus(true)
            .on_key_preview(|s: &mut State, event, tx| {
                if event.key == rune::Key::Escape
                    && !asking(s)
                    && s.queue
                        .comments
                        .compose
                        .draft()
                        .is_some_and(|d| d.edit.preedit().is_none())
                {
                    return escape(s, tx);
                }
                false
            })
            .on_submit(move |s: &mut State, tx| {
                if enabled && !tx.key_repeat() {
                    press(s, generation, shortcut.action, shortcut.id.clone())
                }
            })
            .padding(10.)
            .radius(10.)
            .fill(ground(s))
            .color(s.look.light.ink)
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
                    "That comment changed or was removed. You can still copy your draft.",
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
        let mut actions = row().w_full().gap(14.).justify_end().center_y().flex_wrap();
        actions = actions.child(
            word(s, "comment-cancel", &s.tr("Cancel"))
                .disabled(c.busy())
                .on_press(cancel_editor),
        );
        if !c.busy() && other {
            actions = actions.child(
                word(
                    s,
                    "comment-current",
                    &s.tr(/* tr */ "See current discussion"),
                )
                .on_press(|s: &mut State| s.queue.comments.compose.active = None),
            );
        }
        if can_send {
            let name = if draft.uncertain && draft.warned {
                s.tr(/* tr */ "Send again")
            } else {
                match key.action {
                    Action::Reply => s.tr("Reply"),
                    Action::Edit => s.tr("Save"),
                    _ => s.tr(/* tr */ "Post"),
                }
            };
            let sending = s.tr("Sending…");
            let width = parts::slots::wide(&name, Type::Button.style(), 14.)
                .max(parts::slots::wide(&sending, Type::Button.style(), 14.));
            let name = if c.sending.as_ref().is_some_and(|send| send.key == key) {
                sending
            } else {
                name
            };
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
            )
            .w(width);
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
    if at.is_none() {
        editor
    } else {
        motion::opens(editor, open.is_some(), s.wheel.reduced.get())
    }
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
    let choice = |up, vote| match (up, vote) {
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
    for up in [true, false] {
        // Keep the same button through Sending and the change to Remove.
        // Only the picture and name anticipate the server's answer.
        let (action, ..) = choice(up, r.vote);
        let (_, label, glyph, on) = choice(up, vote);
        let thumb = if actor(page).is_some_and(|a| r.allows(a, action)) {
            let name = format!("{} · {}", s.tr(label), r.author);
            let side = if up { "Like" } else { "Dislike" };
            let key = format!("comment-{side}-{n}");
            let button = icon(s, &key, &name, glyph, on);
            if c.busy() {
                button.aria_disabled(true).busy(true)
            } else {
                let id = r.id.clone();
                button.on_press(move |s: &mut State, tx: &mut Tx| {
                    if !tx.key_repeat() && tx.press_clicks() <= 1 {
                        press(s, generation, action, Some(id.clone()));
                    }
                })
            }
        } else if up || actor(page).is_some() {
            rune::el()
                .size(32., 32.)
                .center()
                .child(glyph.el(18., s.look.light.ink2))
        } else {
            continue;
        };
        // Line the 18-point icon up with the text. Its 32-point target
        // reaches into the gap beside the avatar.
        line = line.child(if up { thumb.ml(-7.) } else { thumb });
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
            word(s, &format!("comment-reply-{n}"), &s.tr(/* tr */ "Reply"))
                .label(format!("{} · {}", s.tr("Reply"), r.author))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    start(s, tx, generation, Action::Reply, Some(id.clone()))
                }),
        );
    }
    let Some(actor) = actor(page) else {
        return line;
    };
    if r.allows(actor, Action::Edit) {
        let id = r.id.clone();
        line = line.child(
            word(s, &format!("comment-edit-{n}"), &s.tr("Edit"))
                .label(format!("{} · {}", s.tr("Edit"), r.author))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    start(s, tx, generation, Action::Edit, Some(id.clone()))
                }),
        );
    }
    if r.allows(actor, Action::Delete) {
        let id = r.id.clone();
        line = line.child(
            word(s, &format!("comment-delete-{n}"), &s.tr("Delete"))
                .label(format!("{} · {}", s.tr("Delete"), r.author))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if current(s, generation) && !s.queue.comments.compose.busy() {
                        let c = &mut s.queue.comments.compose;
                        c.delete = Some((generation, id.clone()));
                        tx.focus("comment-keep", tx.focus_visible());
                        tx.scroll_into_view("comment-delete-card");
                    }
                }),
        );
    }
    line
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
    fn checking_an_uncertain_vote_keeps_newest_and_the_open_thread() {
        let mut s = crate::probe::start("still-comments", true).unwrap();
        for read in [Read::Sort(true), Read::Replies("one".into()), Read::Next] {
            let done = s.hold_reply(|s| request(s, read));
            done(&mut s);
        }
        let generation = s.queue.comments.generation;
        let held = s.hold_reply(|s| press(s, generation, Action::Like, Some("one".into())));
        let valid = s
            .queue
            .comments
            .compose
            .sending
            .as_ref()
            .unwrap()
            .valid
            .clone();
        let check = s.hold_reply(|s| finish(s, &valid, Outcome::Unknown, None));
        check(&mut s);
        held(&mut s);
        let t = s.queue.comments.thread.as_ref().unwrap();
        assert!(t.page.as_ref().unwrap().newest);
        assert!(t.expanded.contains("one") && t.row("reply").is_some());
        assert!(t.row("next").is_some());
        assert_eq!(s.queue.comments.generation, generation);
    }

    #[test]
    fn a_confirmed_post_is_first_even_while_top_is_stale() {
        let mut s = setup();
        let generation = s.queue.comments.generation;
        let done = s.hold_reply(|s| press(s, generation, Action::Post, None));
        done(&mut s);
        let t = s.queue.comments.thread.as_mut().unwrap();
        let first = t.page.as_ref().unwrap().rows[0].clone();
        assert_eq!(first.text, "one press");
        let mut stale = t.page.clone().unwrap();
        stale.rows.remove(0);
        t.accept(&Read::Refresh, None, stale).unwrap();
        assert_eq!(t.page.as_ref().unwrap().rows[0].id, first.id);
        let later = Page {
            actor: t.page.as_ref().unwrap().actor.clone(),
            rows: vec![
                first.clone(),
                Comment {
                    id: "another".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        t.accept(&Read::Next, t.cursor(&Read::Next).unwrap(), later)
            .unwrap();
        assert_eq!(
            t.page
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .filter(|r| r.id == first.id)
                .count(),
            1
        );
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
        finish(&mut s, &valid, Outcome::Unknown, None);
        held(&mut s);
        sync(&mut s);
        let c = &s.queue.comments.compose;
        assert!(!c.busy() && c.draft().unwrap().uncertain);
        press(&mut s, generation, Action::Post, None);
        assert!(!s.queue.comments.compose.busy());
        assert!(s.queue.comments.compose.draft().unwrap().warned);
    }

    #[test]
    fn opening_and_closing_the_post_box_never_push_rows_past_the_open_position() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for still in [false, true] {
            let mut s = crate::probe::start("still-comments", true).unwrap();
            s.settings.reduce_motion = if still {
                featherplay_store::ReduceMotion::On
            } else {
                featherplay_store::ReduceMotion::Off
            };
            let mut rt =
                crate::shell::app(s).headless_runtime((480., 600.), rune::Env::new(true, 1.5));
            let y = |rt: &rune::Runtime<State>| rt.presented("comment-menu-0").unwrap().0[1];
            let click = |rt: &mut rune::Runtime<State>, key: &str| {
                let [x, y, w, h] = rt.presented(key).unwrap().0;
                rt.pointer_down(x + w / 2., y + h / 2.);
                rt.pointer_up(x + w / 2., y + h / 2.);
            };
            let frames = |rt: &mut rune::Runtime<State>| {
                (0..45)
                    .map(|_| {
                        rt.frame(1. / 60.);
                        y(rt)
                    })
                    .collect::<Vec<_>>()
            };
            rt.frame(0.);
            let closed = *frames(&mut rt).last().unwrap();
            click(&mut rt, "comment-add");
            let opening = frames(&mut rt);
            let open = *opening.last().unwrap();
            assert!(open > closed + 30.);
            click(&mut rt, "comment-cancel");
            let closing = frames(&mut rt);
            assert!(
                closing.iter().all(|v| *v <= open + 1.),
                "open {open}, closing {closing:?}"
            );
            assert!((closing.last().unwrap() - closed).abs() <= 1.);
            if still {
                assert!((opening[0] - open).abs() <= 1. && (closing[0] - closed).abs() <= 1.);
            } else {
                for trace in [opening, closing] {
                    assert!(
                        trace.iter().any(|v| *v > closed + 1. && *v < open - 1.),
                        "{trace:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn keyboard_replies_inline_enter_grows_escape_confirms_and_primary_enter_submits() {
        use crate::probe::{PRIMARY, press as key};
        use rune::{Key, KeyEvent};
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let s = crate::probe::start("still-comments", true).unwrap();
        let mut rt = crate::shell::app(s).headless_runtime((480., 600.), rune::Env::new(true, 1.5));
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        rt.update(|_, tx| tx.focus("comment-reply-0", true));
        key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("comment-editor"));
        let [x, y, _, small] = rt.presented("comment-editor").unwrap().0;
        let [_, button_y, _, _] = rt.presented("comment-reply-0").unwrap().0;
        assert!(
            y > button_y && x > 40. && small < 70.,
            "editor {x} {y} {small}, button {button_y}"
        );
        rt.ime(rune::Ime::Commit("hi".into()));
        key(&mut rt, Key::Enter);
        assert_eq!(
            rt.state.queue.comments.compose.draft().unwrap().edit.text,
            "hi\n"
        );
        rt.ime(rune::Ime::Commit("a\nb\nc\nd\ne\nf\ng\nh".into()));
        rt.frame(0.);
        let tall = rt.presented("comment-editor").unwrap().0[3];
        assert!(
            tall > small && tall <= 141.,
            "field heights {small}, {tall}"
        );
        key(&mut rt, Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some("comment-cancel"));
        key(&mut rt, Key::Tab);
        assert!(
            rt.presented_focus_key()
                .is_some_and(|k| k.starts_with("comment-submit-"))
        );
        rt.update(|_, tx| tx.focus("comment-editor", true));
        key(&mut rt, Key::Escape);
        assert!(rt.presented("comment-discard-card").is_some());
        rt.update(|_, tx| tx.focus("comment-keep-editing", true));
        key(&mut rt, Key::Enter);
        rt.update(|_, tx| tx.focus("comment-editor", true));
        key(
            &mut rt,
            KeyEvent {
                key: Key::Enter,
                mods: PRIMARY,
            },
        );
        let c = &rt.state.queue.comments.compose;
        assert!(c.busy() || matches!(c.result, Some((_, Outcome::Sent))));
        let deadline = Instant::now() + Duration::from_secs(3);
        while rt.state.queue.comments.compose.busy() {
            assert!(Instant::now() < deadline, "reply was not delivered");
            std::thread::park_timeout(Duration::from_millis(5));
            rt.frame(0.01);
        }
        let t = rt.state.queue.comments.thread.as_ref().unwrap();
        assert!(t.expanded.contains("one"));
        let reply = &t.page.as_ref().unwrap().rows[1];
        assert_eq!(reply.parent.as_deref(), Some("one"));
        assert_eq!(reply.author, "@mira");
    }

    #[test]
    fn pressing_a_comment_vote_again_removes_it_instead_of_opening_a_reply() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for (button, vote) in [
            ("comment-Like-0", Vote::Like),
            ("comment-Dislike-0", Vote::Dislike),
        ] {
            let mut s = crate::probe::start("still-comments", true).unwrap();
            s.settings.zoom = 150;
            let mut rt = crate::probe::reduced(s, (480., 600.));
            rt.update(move |_, tx| {
                tx.scroll_into_view(button);
                tx.focus(button, true);
            });
            rt.step_headless(0.1);
            for expected in [vote, Vote::None] {
                assert_eq!(rt.presented_focus_key(), Some(button));
                crate::probe::press(&mut rt, rune::Key::Enter);
                let end = Instant::now() + Duration::from_secs(2);
                while rt.state.queue.comments.compose.busy() {
                    assert!(Instant::now() < end, "fixture vote did not finish");
                    std::thread::park_timeout(Duration::from_millis(5));
                    rt.frame(0.01);
                }
                rt.step_headless(0.25);
                let d = &rt.state.queue.comments;
                assert_eq!(
                    d.thread.as_ref().unwrap().page.as_ref().unwrap().rows[0].vote,
                    expected
                );
                assert!(d.compose.draft().is_none());
                assert_eq!(rt.presented_focus_key(), Some(button));
                let el = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(button) && !e.exiting)
                    .unwrap();
                let (bounds, clip) = (el.rect, el.visible);
                assert!(
                    (bounds[3] - clip[3]).abs() < 1.,
                    "{button}: {bounds:?} vs {clip:?}"
                );
            }
        }
    }

    #[test]
    fn thumbs_line_up_with_comments_and_replies_even_without_a_channel() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for channel in [true, false] {
            let mut s = crate::probe::start("still-comments", true).unwrap();
            let t = s.queue.comments.thread.as_mut().unwrap();
            let page = t.page.as_mut().unwrap();
            if !channel {
                page.actor = None;
            }
            let parent = page.rows[0].id.clone();
            page.rows[1].parent = Some(parent.clone());
            t.expanded.insert(parent);
            let bodies = [page.rows[0].text.clone(), page.rows[1].text.clone()];
            let rt = crate::probe::reduced(s, (840., 940.));
            let elements = rt.elements();
            for (n, text) in bodies.iter().enumerate() {
                let body = elements
                    .iter()
                    .position(|e| e.text.as_ref() == Some(text))
                    .unwrap();
                let thumb = elements[body + 1..]
                    .iter()
                    .find(|e| e.role == "icon")
                    .unwrap();
                let left = elements[body].rect[0];
                assert!(
                    (thumb.rect[0] - left).abs() <= 1.,
                    "thumb {:?}, text at {left}",
                    thumb.rect
                );
                if channel {
                    let button = rt.presented(&format!("comment-Like-{n}")).unwrap().0;
                    assert_eq!(button[2..], [32., 32.]);
                    assert_eq!(button[0] + 7., thumb.rect[0]);
                }
            }
        }
    }

    #[test]
    fn an_unverified_channel_offers_the_same_account_button_as_create_one() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-comments-no-channel", true).unwrap();
        s.settings.zoom = 150;
        let mut rt = crate::probe::reduced(s, (480., 600.));
        let button = |rt: &rune::Runtime<State>, name: &str| {
            let el = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(name))
                .unwrap();
            (el.rect[3], el.fill.a)
        };
        let create = button(&rt, "comment-create-channel");
        rt.update(|s, _| {
            let t = s.queue.comments.thread.as_mut().unwrap();
            t.page.as_mut().unwrap().no_channel = false;
        });
        rt.step_headless(0.2);
        assert_eq!(button(&rt, "comments-account"), create);
        rt.update(|_, tx| tx.focus("comments-account", true));
        crate::probe::press(&mut rt, rune::Key::Enter);
        assert!(rt.state.page == crate::Page::Account);
    }

    #[test]
    fn a_refused_delete_stays_under_its_own_reply() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-comments", true).unwrap();
        let done = s.hold_reply(|s| request(s, Read::Replies("one".into())));
        done(&mut s);
        let mut rt = crate::probe::reduced(s, (480., 920.));
        rt.update(|_, tx| tx.focus("comment-delete-5", true));
        rt.frame(0.);
        crate::probe::press(&mut rt, rune::Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("comment-keep"));
        rt.update(|s, _| {
            let generation = s.queue.comments.generation;
            let late = s.hold_reply(|s| press(s, generation, Action::Delete, Some("reply".into())));
            let guard = s
                .queue
                .comments
                .compose
                .sending
                .as_ref()
                .unwrap()
                .valid
                .clone();
            finish(s, &guard, Outcome::Refused, None);
            late(s);
        });
        rt.step_headless(0.1);
        let [_, top, _, height] = rt.presented("comment-delete-card").unwrap().0;
        assert!(top > rt.presented("comment-delete-5").unwrap().0[1]);
        let errors = rt
            .elements()
            .into_iter()
            .filter(|e| e.text.as_deref() == Some("YouTube declined this change."))
            .collect::<Vec<_>>();
        assert_eq!(errors.len(), 1);
        assert!((top..top + height).contains(&errors[0].rect[1]));
        crate::probe::press(&mut rt, rune::Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some("comment-delete-5"));
        assert!(!asking(&rt.state));

        let s = &mut rt.state;
        let generation = s.queue.comments.generation;
        s.queue.comments.compose.delete = Some((generation, "reply".into()));
        let done = s.hold_reply(|s| press(s, generation, Action::Delete, Some("reply".into())));
        done(s);
        let t = s.queue.comments.thread.as_mut().unwrap();
        assert!(t.row("reply").is_none());
        assert!(s.queue.comments.compose.result.is_none());
        let stale = Page {
            actor: t.page.as_ref().unwrap().actor.clone(),
            rows: vec![Comment {
                id: "reply".into(),
                parent: Some("one".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        t.accept(
            &Read::Replies("one".into()),
            Some(super::super::Cursor::fixture(8)),
            stale,
        )
        .unwrap();
        assert!(t.row("reply").is_none());
    }

    #[test]
    fn loading_more_keeps_the_delete_prompt_for_a_comment_that_stays() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for (read, fails) in [(Read::Replies("one".into()), true), (Read::Next, false)] {
            let mut s = crate::probe::start("still-comments", true).unwrap();
            let page = s
                .queue
                .comments
                .thread
                .as_mut()
                .unwrap()
                .page
                .as_mut()
                .unwrap();
            page.rows[1].author = "@mira".into();
            if fails {
                // An answer repeating an ID on the page is rejected.
                page.rows[2].id = "reply".into();
            }
            page.fixture_actions();
            let reply = s
                .capture_replies(|s| request(s, read))
                .recv_timeout(Duration::from_secs(2))
                .expect("fixture reply");
            let mut rt = crate::probe::reduced(s, (900., 1000.));
            rt.click("comment-delete-1");
            rt.step_headless(0.15);
            assert!(asking(&rt.state));
            assert!(rt.presented("comment-delete-card").is_some());
            rt.update(move |s, _| reply(s));
            rt.step_headless(0.15);
            let t = rt.state.queue.comments.thread.as_ref().unwrap();
            if fails {
                assert!(matches!(t.failed, Some((Read::Replies(_), _))));
            } else {
                assert!(t.failed.is_none() && t.row("next").is_some());
            }
            assert!(t.row("two").is_some());
            assert!(asking(&rt.state), "Delete closed for a comment that stayed");
            assert!(rt.presented("comment-delete-card").is_some());
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.key.as_deref() == Some("comment-delete-confirm")
                        && e.disabled == fails)
            );
            crate::probe::press(&mut rt, rune::Key::Escape);
            assert!(!asking(&rt.state));
        }
    }

    #[test]
    fn a_refresh_that_removes_a_comment_dismisses_its_delete_prompt() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-comments", true).unwrap();
        let replies = s
            .capture_replies(|s| request(s, Read::Replies("one".into())))
            .recv_timeout(Duration::from_secs(2))
            .expect("fixture reply");
        replies(&mut s);
        let reply = s
            .capture_replies(|s| request(s, Read::First))
            .recv_timeout(Duration::from_secs(2))
            .expect("fixture refresh");
        let mut rt = crate::probe::reduced(s, (900., 1000.));
        rt.update(|_, tx| {
            tx.scroll_into_view("comment-delete-5");
            tx.focus("comment-delete-5", true);
        });
        rt.step_headless(0.1);
        crate::probe::press(&mut rt, rune::Key::Enter);
        assert!(asking(&rt.state));
        rt.update(move |s, _| reply(s));
        rt.step_headless(0.2);
        assert!(
            !asking(&rt.state),
            "stale confirmation blocks the refreshed discussion"
        );
        assert!(rt.presented("comment-delete-card").is_none());
    }

    #[test]
    fn zoomed_replies_show_the_whole_public_channel_name() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-comments", true).unwrap();
        assert!(featherplay_core::i18n::select("pt-BR"));
        s.settings.zoom = 150;
        let mut rt = crate::probe::reduced(s, (480., 600.));
        rt.update(|_, tx| tx.focus("comment-reply-0", true));
        crate::probe::press(&mut rt, rune::Key::Enter);
        rt.step_headless(0.2);
        let channel = rt
            .elements()
            .into_iter()
            .find(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|t| t.contains("Mira") && t.contains("@mira"))
            })
            .expect("posting identity");
        assert!(!channel.text_cut, "channel cut at {:?}", channel.rect);
    }

    #[test]
    fn the_post_box_leaves_room_for_keyboard_rings_at_both_heights() {
        use crate::probe::press as key;
        use rune::Key;
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-comments", true).unwrap();
        s.settings.zoom = 150;
        let mut rt = crate::probe::reduced(s, (480., 600.));
        rt.update(|_, tx| tx.focus("comment-add", true));
        for writing in [false, true] {
            if writing {
                key(&mut rt, Key::Enter);
                rt.ime(rune::Ime::Commit("hi".into()));
                rt.frame(0.);
                key(&mut rt, Key::Tab);
                key(&mut rt, Key::Tab);
            }
            rt.step_headless(0.2);
            let name = rt.presented_focus_key().unwrap();
            assert!(if writing {
                name.starts_with("comment-submit-")
            } else {
                name == "comment-add"
            });
            let [_, y, _, h] = rt.presented(name).unwrap().0;
            let [_, top, _, high] = rt.presented("comment-top-place").unwrap().0;
            assert!(
                y >= top + 3. && y + h <= top + high - 3.,
                "clip {top}+{high} cuts the ring at {y}+{h}"
            );
        }
    }

    #[test]
    fn discarding_a_reply_returns_to_its_button() {
        use crate::probe::press as key;
        use rune::Key;
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-comments", true).unwrap();
        s.settings.zoom = 150;
        let mut rt = crate::probe::reduced(s, (480., 600.));
        rt.update(|_, tx| {
            tx.scroll_into_view("comment-reply-0");
            tx.focus("comment-reply-0", true);
        });
        rt.step_headless(0.1);
        key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("comment-editor"));
        rt.ime(rune::Ime::Commit("hi".into()));
        rt.frame(0.);
        key(&mut rt, Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some("comment-keep-editing"));
        key(&mut rt, Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some("comment-discard"));
        key(&mut rt, Key::Enter);
        rt.step_headless(0.2);
        assert!(rt.state.queue.comments.compose.draft().is_none());
        assert_eq!(rt.presented_focus_key(), Some("comment-reply-0"));
        assert!(rt.find("comment-reply-0").is_some());

        // With no new text there is no Discard prompt.
        for cancel in [false, true] {
            key(&mut rt, Key::Enter);
            assert_eq!(rt.presented_focus_key(), Some("comment-editor"));
            if cancel {
                key(&mut rt, Key::Tab);
                assert_eq!(rt.presented_focus_key(), Some("comment-cancel"));
                key(&mut rt, Key::Enter);
            } else {
                key(&mut rt, Key::Escape);
            }
            rt.step_headless(0.2);
            assert_eq!(rt.presented_focus_key(), Some("comment-reply-0"));
        }
    }

    #[test]
    fn reopening_a_reply_draft_leaves_it_ready_to_type() {
        use crate::probe::press as key;
        use rune::Key;
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-comments", true).unwrap();
        s.settings.zoom = 150;
        let mut rt = crate::probe::reduced(s, (480., 600.));
        let open = |rt: &mut rune::Runtime<State>, name: &'static str| {
            rt.update(move |_, tx| {
                tx.scroll_into_view(name);
                tx.focus(name, true);
            });
            rt.step_headless(0.2);
            key(rt, Key::Enter);
            rt.step_headless(0.2);
        };
        open(&mut rt, "comment-reply-0");
        rt.ime(rune::Ime::Commit("hi".into()));
        rt.frame(0.);
        open(&mut rt, "comment-add");
        key(&mut rt, Key::Escape);
        open(&mut rt, "draft-0");
        assert_eq!(rt.presented_focus_key(), Some("comment-editor"));
        assert!(rt.find("comment-editor").is_some());
        rt.ime(rune::Ime::Commit("!".into()));
        rt.frame(0.);
        let draft = rt.state.queue.comments.compose.draft().unwrap();
        assert!(draft.edit.text.ends_with("hi!"));
    }

    #[test]
    fn comment_fields_say_whether_the_listener_is_replying_or_editing() {
        use crate::probe::press as key;
        use rune::Key;
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for (start, name) in [
            ("comment-add", "Comment"),
            ("comment-reply-0", "Reply to @mira"),
            ("comment-edit-0", "Edit comment"),
        ] {
            let mut s = crate::probe::start("still-comments", true).unwrap();
            let t = s.queue.comments.thread.as_mut().unwrap();
            let page = t.page.as_mut().unwrap();
            page.rows[0].author = "@mira".into();
            page.fixture_actions();
            let mut rt = crate::probe::reduced(s, (840., 760.));
            rt.update(move |_, tx| tx.focus(start, true));
            key(&mut rt, Key::Enter);
            assert_eq!(rt.presented_focus_key(), Some("comment-editor"));
            let tree = rt.accessibility_tree();
            let (_, field) = tree
                .nodes
                .iter()
                .find(|(_, n)| n.author_id() == Some("comment-editor"))
                .unwrap();
            assert_eq!(field.label(), Some(name), "{start}");
        }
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
