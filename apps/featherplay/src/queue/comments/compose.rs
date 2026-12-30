//! Public actions are deliberately separate from the player's write queues.
mod drafts;
mod question;
use super::{Page, Read, Source, State, Thread, current, request, task};
use crate::account::{AccountChange, comment_hold};
use crate::menus;
use crate::ui::parts::pop::Entry as _;
use crate::ui::{
    motion,
    parts::{self, Can, Glyph, Say, button, button::On, words},
    tokens::{Type, space},
};
use featherplay_core::tr;
use featherplay_ytm::comments::{Action, Actor, Comment, Outcome, Vote, valid_text};
pub(crate) use question::Question;
use rune::{El, TextEdit, Tx, col, row};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Eq)]
struct Key {
    channel: featherplay_ytm::comments::DraftOwner,
    video: String,
    id: Option<String>,
    action: Action,
}
struct Draft {
    key: Key,
    title: String,
    cover: Option<String>,
    name: String,
    original: String,
    edit: TextEdit,
    revision: u64,
    uncertain: bool,
    warned: bool,
}
impl Draft {
    fn label(&self, s: &State) -> String {
        match self.key.action {
            Action::Reply => s.tr(/* tr */ "Reply to {}").replace("{}", &self.name),
            Action::Edit => s.tr("Edit comment"),
            _ => s.tr(/* tr */ "Comment"),
        }
    }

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

enum Confirmation {
    Warned(AccountChange, u64),
    #[cfg(not(feature = "probe"))]
    SigningIn,
}

#[derive(Default)]
pub(super) struct Compose {
    drafts: Vec<Draft>,
    drafts_open: bool,
    active: Option<usize>,
    // The discussion generation and draft waiting for its virtual row to appear.
    reopening: Option<(u64, usize)>,
    pub(super) alternate_place: bool,
    reveal_from: Option<f32>,
    sending: Option<Sending>,
    result: Option<(Key, Outcome)>,
    sent_until: Option<Instant>,
    full: bool,
    confirmation: Option<Confirmation>,
    #[cfg(not(feature = "probe"))]
    lost: bool,
}
impl Compose {
    /// Clear everything, noting whether something unsent went with it.
    pub(super) fn clear(&mut self) {
        *self = Compose {
            #[cfg(not(feature = "probe"))]
            lost: self.drafts.iter().any(|d| d.edit.text != d.original),
            ..Default::default()
        };
    }
    pub(super) fn cancel(&mut self) {
        self.drafts_open = false;
        self.reopening = None;
        self.reveal_from = None;
        if let Some(send) = &self.sending {
            send.valid.store(false, Ordering::Release)
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.sending.is_some()
    }
    fn discard(&mut self) {
        self.reopening = None;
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
    let channel = actor(t.page.as_ref()?)?.draft_owner();
    Some(Key {
        channel,
        video: t.target.0.0.clone(),
        action,
        id,
    })
}

pub(crate) fn warn(s: &mut State, change: AccountChange) -> bool {
    let c = &mut s.queue.comments.compose;
    let at_risk = c.busy() || !c.drafts.is_empty();
    let confirmation = c.confirmation.take();
    #[cfg(not(feature = "probe"))]
    if matches!(confirmation, Some(Confirmation::SigningIn))
        && change == AccountChange::FinishSignIn
    {
        return false;
    }
    if let Some(Confirmation::Warned(previous, id)) = confirmation {
        let confirmed = previous == change && s.messages.current(id);
        s.withdraw(id);
        if confirmed {
            #[cfg(not(feature = "probe"))]
            if matches!(change, AccountChange::Switch | AccountChange::SignIn) {
                s.queue.comments.compose.confirmation = Some(Confirmation::SigningIn);
            }
            return false;
        }
    }
    if !at_risk {
        return false;
    }
    // A returning result cannot press a button. Drop it and ask for a new sign-in.
    #[cfg(not(feature = "probe"))]
    let change = match change {
        AccountChange::FinishSignIn => AccountChange::SignIn,
        other => other,
    };
    // A narrow sidebar covers the card. The next press must still be possible
    // when the original Sign in button was on a card that this one replaces.
    crate::shell::leave_sidebar(s);
    let text = s.tr(/* tr */ "Signing in or out clears comment drafts. A pending comment may still be posted. Choose again to continue.");
    let mut message = crate::messages::Message::new(text).failed().whole();
    if change == AccountChange::SignIn {
        message = crate::menus::sign_in(s, message).keep_on_press();
    }
    s.tell(message);
    s.queue.comments.compose.confirmation = Some(Confirmation::Warned(change, s.messages.last()));
    true
}

/// Whether the account change just now took an unsent comment. Told once.
#[cfg(not(feature = "probe"))]
pub(crate) fn lost_draft(s: &mut State) -> bool {
    std::mem::take(&mut s.queue.comments.compose.lost)
}

fn forget_warning(s: &mut State) {
    if let Some(Confirmation::Warned(_, id)) = s.queue.comments.compose.confirmation.take() {
        s.withdraw(id);
    }
}

// Check at dispatch too. The account step can change after the button was drawn.
fn writable(s: &State, generation: u64) -> bool {
    comment_hold(s).is_none() && !s.queue.comments.compose.busy() && current(s, generation)
}

fn start(s: &mut State, tx: &mut Tx, generation: u64, action: Action, id: Option<String>) {
    if !writable(s, generation) {
        return;
    }
    let (title, cover) = s
        .current()
        .map(|t| {
            (
                t.display_title().into_owned(),
                crate::art::track_url(t).map(|url| url.into_owned()),
            )
        })
        .unwrap_or_default();
    let d = &mut s.queue.comments;
    let Some(t) = d.thread.as_mut() else { return };
    let Some(key) = key(t, action, id) else {
        return;
    };
    let c = &mut d.compose;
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
            cover,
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
    c.reopening = None;
    t.open = None;
    c.full = false;
    c.result = None;
    forget_warning(s);
    if action == Action::Post {
        tx.scroll_to_instant("comments-scroll", 0., 0.);
    } else {
        reveal(tx);
    }
    tx.focus("comment-editor", true);
}

fn waiting_for_editor(s: &State, pending: (u64, usize)) -> bool {
    let (generation, index) = pending;
    let d = &s.queue.comments;
    d.compose.reopening == Some(pending)
        && d.compose.active == Some(index)
        && current(s, generation)
        && d.compose
            .draft()
            .zip(d.thread.as_ref())
            .and_then(|(draft, t)| inline(t, draft))
            .is_some()
}

fn reopen(s: &mut State, tx: &mut Tx, generation: u64, key: &Key) {
    if !writable(s, generation) {
        return;
    }
    let d = &mut s.queue.comments;
    let c = &mut d.compose;
    let Some(actor) = d
        .thread
        .as_ref()
        .and_then(|t| t.page.as_ref())
        .and_then(actor)
    else {
        return;
    };
    if actor.draft_owner() != key.channel {
        return;
    }
    let Some(index) = c.drafts.iter().position(|draft| draft.key == *key) else {
        return;
    };
    c.active = Some(index);
    c.reveal_from = None;
    if let Some(id) = d.thread.as_ref().and_then(|t| inline(t, &c.drafts[index])) {
        let row = super::view::identity(&key.video, id);
        c.reopening = Some((generation, index));
        // Even a mounted row can be outside the viewport. Reveal the parent
        // by its virtual key, then let the form take focus when it mounts.
        c.alternate_place = !c.alternate_place;
        tx.scroll_center_in_instant("comments-scroll", format!("comment-{row}"));
    } else {
        // A long list may have scrolled the header offscreen. Bring the
        // entire form back before focus tries to reveal just its text.
        c.reopening = None;
        tx.scroll_center_unless_visible_in_instant("comments-scroll", "comment-form");
        tx.focus("comment-editor", true);
    }
}

// Measure from where the reader is, before inserting the editor. Its full
// height is available on the first layout, while the row is still opening.
fn reveal(tx: &mut Tx) {
    tx.read_scroll_offset("comments-scroll", |s: &mut State, pos, tx| {
        s.queue.comments.compose.reveal_from = pos.map(|p| p.offset[1]);
        tx.live_only();
    });
}

pub(crate) fn escape(s: &mut State, tx: &mut Tx) -> bool {
    if !super::visible(s) {
        return false;
    }
    let d = &mut s.queue.comments;
    if let Some(t) = d.thread.as_mut()
        && t.open.take().is_some()
    {
        return true;
    }
    cancel_editor(s, tx)
}

/// Closing a draft removes the focused field.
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
            Action::Edit => Some(format!("comment-menu-{i}")),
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
    forget_warning(s);
    tx.scroll_into_view(to.clone());
    tx.return_focus(to, tx.focus_visible());
}

fn cancel_editor(s: &mut State, tx: &mut Tx) -> bool {
    let d = &s.queue.comments;
    let channel = d
        .thread
        .as_ref()
        .and_then(|t| t.page.as_ref())
        .and_then(actor);
    let Some((draft, channel)) = d.compose.draft().zip(channel) else {
        return false;
    };
    if comment_hold(s).is_some() || d.compose.busy() || draft.key.channel != channel.draft_owner() {
        return false;
    }
    if draft.edit.text == draft.original {
        discard_editor(s, tx);
    } else {
        let question = Question {
            generation: d.generation,
            key: draft.key.clone(),
            origin: question::Origin::Cancel {
                revision: draft.revision,
                from_field: tx.focused() == Some("comment-editor"),
            },
        };
        menus::ask_comment(s, tx, question);
    }
    true
}

fn press(s: &mut State, generation: u64, action: Action, id: Option<String>) {
    if !writable(s, generation) {
        return;
    }
    let Some(key) = s
        .queue
        .comments
        .thread
        .as_deref()
        .and_then(|t| key(t, action, id))
    else {
        return;
    };
    if action == Action::Delete
        && !menus::comment_question(s).is_some_and(|q| q.generation == generation && q.key == key)
    {
        return;
    }
    let post = s.post();
    let d = &mut s.queue.comments;
    let c = &mut d.compose;
    if d.pending.is_some() || d.cooldown.is_some_and(|at| at > Instant::now()) {
        return;
    }
    let Some(t) = d.thread.as_mut() else { return };
    if t.failed.is_some() {
        return;
    }
    let Some(page) = t.page.as_ref() else { return };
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
    c.sending = Some(Sending {
        key,
        revision,
        valid: valid.clone(),
        generation,
    });
    c.result = None;
    t.open = None;
    forget_warning(s);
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
    // The thumb and count already confirm a vote. Keep the date in place.
    let vote = result == Outcome::Sent && send.key.action.vote().is_some();
    c.result = (!vote).then(|| (send.key.clone(), result));
    c.sent_until =
        (result == Outcome::Sent && !vote).then(|| Instant::now() + Duration::from_secs(2));
    if send.generation != d.generation {
        return;
    }
    if let Some(t) = d.thread.as_mut() {
        if result == Outcome::Sent
            && let Some(row) = created
        {
            let id = row.id.clone();
            if t.insert_created(row) {
                t.anchor = Some(send.key.id.as_deref().map_or_else(
                    || "discussion-head".to_owned(),
                    |parent| super::view::body_key(&send.key.video, parent),
                ));
                t.pictures.cancel();
                if let Some((key, _)) = &mut c.result {
                    key.id = Some(id);
                }
                d.generation = d.generation.wrapping_add(1);
            }
            return;
        }
        let Some(page) = t.page.as_mut() else { return };
        // Leaving the tab cancels our request, not the page's channel check.
        if result == Outcome::Expired
            || (result == Outcome::Cancelled && valid.load(Ordering::Acquire))
        {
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
                c.result = None;
                let at = page.rows.iter().position(|r| r.id == *id).unwrap_or(0);
                let parent = page.rows.get(at).and_then(|r| r.parent.clone());
                let mut deleted = std::collections::HashSet::from([id.clone()]);
                page.rows.retain(|r| {
                    if r.parent.as_ref().is_some_and(|p| deleted.contains(p)) {
                        deleted.insert(r.id.clone());
                    }
                    !deleted.contains(&r.id)
                });
                // Return to the parent of a reply, or the nearest surviving
                // top-level comment. The old index can now mean another row.
                let near = page
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| {
                        parent
                            .as_ref()
                            .map_or_else(|| row.parent.is_none(), |p| &row.id == p)
                    })
                    .min_by_key(|(i, _)| i.abs_diff(at));
                t.anchor = Some(near.map_or_else(
                    || "comments-refresh".into(),
                    |(i, _)| format!("comment-menu-{i}"),
                ));
                t.pictures.cancel();
                if t.removed.len() == 500 {
                    t.removed.pop_front();
                }
                t.removed.push_back(id.clone());
                t.posted.retain(|id| !deleted.contains(id));
                t.expanded.retain(|id| !deleted.contains(id));
                t.long.retain(|id| !deleted.contains(id));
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
    let (key, result) = s.queue.comments.compose.result.as_ref()?;
    (*result == Outcome::Sent
        && key.id.as_ref() == Some(&r.id)
        && t.target.0.0 == key.video
        && t.page.as_ref()?.actor.as_ref()?.draft_owner() == key.channel)
        .then(|| message(s, *result))
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    const READY: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"cmntwait"));
    if let Some(pending) = s.queue.comments.compose.reopening
        && !waiting_for_editor(s, pending)
    {
        s.queue.comments.compose.reopening = None;
    }
    let d = &mut s.queue.comments;
    if let Some(key) = d.thread.as_mut().and_then(|t| t.anchor.take()) {
        if key == "discussion-head"
            && matches!(&d.compose.result, Some((sent, Outcome::Sent)) if sent.action == Action::Post)
            && tx
                .focused()
                .is_some_and(|k| k == "comment-editor" || k.starts_with("comment-submit-"))
        {
            tx.focus("comment-add", tx.focus_visible());
        }
        if (key.starts_with("comment-menu-") || key == "comments-refresh")
            && matches!(
                tx.focused(),
                Some("comment-keep" | "comment-delete-confirm")
            )
            && tx.focus_visible()
        {
            tx.focus(key.clone(), true);
        }
        tx.keep_on_screen(key);
    }
    let c = &mut d.compose;
    let mut changed = false;
    if let Some(end) = d.cooldown {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            d.cooldown = None;
            tx.cancel_wake(READY);
            if matches!(c.result, Some((_, Outcome::Wait(_)))) {
                c.result = None;
            }
            changed = true;
        } else {
            tx.wake_after_key(READY, left);
        }
    }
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
    changed
}

fn discarding(s: &State) -> bool {
    menus::comment_question(s).is_some_and(|q| q.key.action.editor())
}

fn asking(s: &State) -> bool {
    menus::comment_question(s).is_some()
}

pub(crate) fn dismiss(s: &mut State) {
    let c = &mut s.queue.comments.compose;
    if c.result
        .as_ref()
        .is_some_and(|(key, _)| key.action == Action::Delete)
    {
        c.result = None;
    }
}

pub(super) fn marked(s: &State, t: &Thread, id: &str) -> bool {
    menus::comment_question(s).is_some_and(|q| {
        q.generation == s.queue.comments.generation
            && q.key.video == t.target.0.0
            && q.key.id.as_deref() == Some(id)
    })
}

use super::view::{action, icon, word, word_button};

fn write_word(s: &State, key: &str, label: &str) -> El {
    let why = comment_hold(s).map(|id| s.tr(id));
    let can = why.as_deref().map_or(Can::Yes, Can::No);
    let button = word_button(s, Say::new(key, label).can(can));
    motion::rests(button, why.is_some(), 0., s.wheel.reduced.get())
}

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
        || key.channel != page.actor.as_ref()?.draft_owner()
        || key.video != t.target.0.0
        || (key.action == Action::Delete
            && menus::comment_question(s).is_some_and(|q| &q.key == key))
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

pub(super) fn composer(s: &State, t: &Thread, page: &Page, narrow: bool) -> El {
    let d = &s.queue.comments;
    let c = &d.compose;
    let generation = d.generation;
    let mut panel = col().key("comment-compose").w_full().gap(8.).items_start();
    if matches!(&*t.source, Source::SignedOut(_)) || (cfg!(feature = "probe") && !s.signed_in) {
        return panel.child(
            button::pill(
                &s.look,
                Say::new("comment-sign-in", &s.tr(/* tr */ "Sign in to comment")),
                false,
                None,
            )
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
    let owner = actor.draft_owner();
    let resting = c
        .draft()
        .is_none_or(|v| v.key.channel != owner || inline(t, v).is_some());
    let top = if resting {
        if !page.paused && page.forms.allows(Action::Post) {
            rest(s, Some(actor))
        } else {
            return panel.child(drafts::view(s, Some(&owner), narrow, false));
        }
    } else {
        row()
            .w_full()
            .gap(10.)
            .items_start()
            .child(super::pictures::avatar(
                s,
                actor.photo.as_deref(),
                &actor.name,
                32.,
            ))
            .child(editor(s, t, page, None).grow(1.).min_w(0.).w(0.))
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
    let field = motion::fits(
        col()
            .key("comment-top-place")
            .w_full()
            .pt(ring)
            .my(-ring)
            .radius(12.)
            .child(wash(
                s,
                discarding(s) && c.draft().is_some_and(|draft| inline(t, draft).is_none()),
            ))
            .clip_y()
            .child(content),
        height + 2. * ring,
        still,
    );
    panel.child(
        col()
            .w_full()
            .child(field)
            .child(drafts::view(s, Some(&owner), narrow, true)),
    )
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
                .is_some_and(|a| d.key.channel == a.draft_owner())
            && inline(t, d) == Some(r.id.as_str())
    })
}

fn ground(s: &State) -> rune::Color {
    if s.look.edge.is_some() {
        s.look.field
    } else {
        s.look.tone
    }
}

pub(super) fn rest(s: &State, actor: Option<&Actor>) -> El {
    let label = s.tr(/* tr */ "Add a comment");
    let why = actor.and_then(|_| comment_hold(s)).map(|id| s.tr(id));
    let can = why.as_deref().map_or(Can::Yes, Can::No);
    let text = parts::say(
        why.as_deref().unwrap_or(&label),
        Type::Text,
        s.look.light.ink2,
    )
    .grow(1.);
    let text = if why.is_some() {
        text.key("comment-add-wait").role("status")
    } else {
        text.key("comment-add-label")
    };
    let mut add = parts::target(&s.look, Say::new("comment-add", &label).can(can), false)
        .grow(1.)
        .min_w(0.)
        .h(36.)
        .px(10.)
        .radius(10.)
        .fill(ground(s))
        .child(motion::answers(text, s.wheel.reduced.get()));
    if let Some(edge) = s.look.edge {
        add = add.border(1., edge);
    }
    let face = if let Some(actor) = actor {
        let generation = s.queue.comments.generation;
        add = if let Some(why) = why {
            add.help(why)
        } else {
            add.on_press(move |s: &mut State, tx: &mut Tx| {
                start(s, tx, generation, Action::Post, None)
            })
        };
        super::pictures::avatar(s, actor.photo.as_deref(), &actor.name, 32.)
    } else {
        add = add.opacity(0.68);
        parts::list::bar(&s.look, 32., 32.).radius(16.)
    };
    row()
        .key("comment-rest")
        .w_full()
        .gap(10.)
        .center_y()
        .child(face)
        .child(add)
}
pub(super) fn editor(s: &State, t: &Thread, page: &Page, at: Option<usize>) -> El {
    let c = &s.queue.comments.compose;
    let generation = s.queue.comments.generation;
    let id = at.map(|i| page.rows[i].id.as_str());
    let place = id.map_or_else(
        || "head".to_owned(),
        |id| format!("row-{}", super::view::identity(&t.target.0.0, id)),
    );
    let body = col().key(format!("comment-editor-body-{place}")).w_full();
    let open = c
        .draft()
        .zip(page.actor.as_ref())
        .filter(|(d, a)| d.key.channel == a.draft_owner() && inline(t, d) == id);
    let body = if let Some((draft, actor)) = open {
        let mut editor = col().key("comment-form").w_full().gap(6.);
        let key = draft.key.clone();
        let other = key.video != t.target.0.0;
        if other {
            // The new recording can inherit a scroll offset deep in the old
            // discussion. Its draft and the saved replies now live at the top.
            editor = editor.on_mount(|s: &mut State, tx| {
                s.queue.comments.compose.reveal_from = None;
                tx.scroll_to_instant("comments-scroll", 0., 0.);
                tx.live_only();
            });
        } else if c.reveal_from.is_some()
            && let Some([_, top, _, high]) = rune::memo::window_layout("comments-scroll")
        {
            let inset = rune::memo::layout_with("comments-end", |r| r[3]).unwrap_or(16.);
            editor = editor.on_layout_tx(move |s: &mut State, [_, y, _, h], tx| {
                tx.live_only();
                if let Some(from) = s.queue.comments.compose.reveal_from.take() {
                    let delta = (y + h - (top + high - inset)).max(0.).min(y - top - 8.);
                    if delta.abs() > 0.5 {
                        tx.scroll_to_with("comments-scroll", 0., from + delta, motion::OPEN);
                    }
                }
            });
        }
        let label = draft.label(s);
        if other || key.action == Action::Reply {
            editor = editor.child(words(&label, Type::Label, s.look.light.ink).wrap_anywhere());
        }
        let channel = if other {
            s.tr(/* tr */ "Play {} again to send this draft.")
                .replace("{}", &draft.title)
        } else {
            s.tr(/* tr */ "Posting publicly as {}")
                .replace("{}", &format!("{} · {}", actor.name, actor.handle))
        };
        let why = comment_hold(s).map(|id| s.tr(id));
        let byline = words(&channel, Type::SecondLine, s.look.light.ink2).wrap_anywhere();
        let byline = if let Some(why) = &why {
            // Keep the field still even when the channel takes several lines.
            let status = parts::say(why, Type::SecondLine, s.look.light.ink2).role("status");
            col()
                .key("comment-channel-wait")
                .w_full()
                .child(byline.opacity(0.).a11y_hidden())
                .child(
                    row()
                        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                        .center_y()
                        .child(status.grow(1.)),
                )
        } else {
            byline.key("comment-channel")
        };
        editor = editor.child(motion::answers(byline, s.wheel.reduced.get()));
        let hint = if key.action == Action::Post {
            s.tr("Add a comment")
        } else {
            String::new()
        };
        let can_send = !other && draft.matches(page) && !page.paused && t.failed.is_none();
        let submitting = c.sending.as_ref().is_some_and(|send| send.key == key);
        let length_warning = (draft.edit.text.encode_utf16().count() > 10000)
            .then(|| tr!("Shorten your comment to 10,000 characters."));
        let unchanged = draft.edit.text == draft.original;
        let send = if submitting {
            Can::Busy
        } else if let Some(why) = why.as_deref() {
            Can::No(why)
        } else if let Some(reason) = length_warning {
            Can::No(reason)
        } else if !valid_text(&draft.edit.text) || (unchanged && key.action == Action::Reply) {
            Can::No(tr!("Write something before sending."))
        } else if unchanged {
            Can::No(tr!("Make a change before saving."))
        } else if c.busy()
            || s.queue.comments.pending.is_some()
            || s.queue
                .comments
                .cooldown
                .is_some_and(|at| at > Instant::now())
        {
            Can::No(tr!("Please wait before trying again."))
        } else {
            Can::Yes
        };
        let enabled = can_send && send == Can::Yes;
        let shortcut = key.clone();
        let editing = key.clone();
        let changed = key.clone();
        let field = rune::text_input(&draft.edit, Type::Text.style())
            .key("comment-editor")
            .label(label)
            .w_full()
            .min_h(22.)
            .placeholder(hint, s.look.light.ink2)
            .reveal_caret_on_focus(!draft.edit.text.is_empty())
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
            .px(10.)
            .color(s.look.light.ink)
            .selection_style(s.look.selection())
            .wrap_anywhere()
            .max_len(20000)
            .return_inserts_newline(true)
            .read_only(c.busy() || why.is_some())
            .on_edit_opt(move |s: &mut State| {
                if comment_hold(s).is_some() {
                    return None;
                }
                let c = &mut s.queue.comments.compose;
                if c.busy() {
                    return None;
                }
                let draft = c.draft_mut()?;
                (draft.key == editing).then_some(&mut draft.edit)
            })
            .on_input_change(move |s: &mut State, tx| {
                if let Some(d) = s.queue.comments.compose.draft_mut()
                    && d.key == changed
                {
                    d.revision = d.revision.wrapping_add(1);
                    d.warned = false;
                    forget_warning(s);
                    tx.scroll_into_view("comment-form");
                }
            });
        if let Some(pending) = c.reopening
            && at.is_some()
        {
            editor = editor.on_mount(move |s: &mut State, tx| {
                if waiting_for_editor(s, pending) {
                    s.queue.comments.compose.reopening = None;
                    tx.scroll_center_unless_visible_in_instant("comments-scroll", "comment-form");
                    tx.focus("comment-editor", true);
                }
            });
        }
        let field = if let Some(why) = &why {
            field
                .aria_disabled(true)
                .description(why)
                .help(why)
                .color(s.look.light.ink2)
        } else {
            field
        };
        // The text scrolls with the caret. The frame and actions stay put.
        editor = editor.child(
            col()
                .w_full()
                .py(10.)
                .radius(10.)
                .fill(ground(s))
                .border(1., s.look.field_edge)
                .child(rune::auto_grow(field, 1, 6).key("comment-viewport")),
        );
        if let Some(reason) = length_warning {
            editor = editor.child(words(reason, Type::Text, s.look.ink));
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
        let mut actions = row().w_full().gap(8.).justify_end().center_y().flex_wrap();
        let can = why.as_deref().map_or(Can::Yes, Can::No);
        let cancel = button::pill(
            &s.look,
            Say::new("comment-cancel", &s.tr("Cancel")).can(can),
            false,
            None,
        )
        .fill(if discarding(s) {
            s.look.tone
        } else {
            rune::Color::TRANSPARENT
        });
        let cancel = motion::rests(cancel, why.is_some(), 0., s.wheel.reduced.get());
        actions = actions.child(if c.busy() {
            cancel.disabled(true)
        } else {
            let closing = key.clone();
            cancel.on_press(move |s: &mut State, tx: &mut Tx| {
                if s.queue
                    .comments
                    .compose
                    .draft()
                    .is_some_and(|d| d.key == closing)
                {
                    cancel_editor(s, tx);
                }
            })
        });
        if !c.busy() && other {
            actions = actions.child(
                write_word(
                    s,
                    "comment-current",
                    &s.tr(/* tr */ "See current discussion"),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if writable(s, generation)
                        && let Some(i) = s.queue.comments.compose.active.take()
                    {
                        tx.scroll_to_instant("comments-scroll", 0., 0.);
                        let c = &s.queue.comments.compose;
                        tx.return_focus(drafts::return_to(c, i), tx.focus_visible());
                    }
                }),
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
            let name = if submitting { sending } else { name };
            let mut submit = button::pill(
                &s.look,
                Say::new(
                    &format!("comment-submit-{generation}-{}", draft.revision),
                    &name,
                )
                .can(send),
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
        body.child(editor.child(actions))
    } else {
        body
    };
    if at.is_none() {
        body
    } else {
        motion::opens(body, open.is_some(), s.wheel.reduced.get())
    }
}

pub(super) fn actions(s: &State, page: &Page, r: &Comment, n: usize, generation: u64) -> El {
    let c = &s.queue.comments.compose;
    let vote = c
        .sending
        .as_ref()
        .filter(|p| p.generation == generation && p.key.id.as_ref() == Some(&r.id))
        .and_then(|p| p.key.action.vote())
        .unwrap_or(r.vote);
    // Wrapped actions start at the text edge too.
    let mut votes = row().center_y().ml(space::ROW_REACH - 7.);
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
    let why = comment_hold(s).map(|id| s.tr(id));
    let can = why.as_deref().map_or(Can::Yes, Can::No);
    for up in [true, false] {
        // Keep the same button through Sending and the change to Remove.
        // Only the picture and name anticipate the server's answer.
        let (action, ..) = choice(up, r.vote);
        let (_, label, glyph, on) = choice(up, vote);
        let count = if !up {
            ""
        } else if vote == Vote::Like && !r.liked.is_empty() {
            &r.liked
        } else if matches!(r.likes.as_str(), "" | "0") {
            if vote == Vote::Like { "1" } else { "" }
        } else {
            &r.likes
        };
        let thumb = if actor(page).is_some_and(|a| r.allows(a, action)) {
            let name = format!("{} · {}", s.tr(label), r.author);
            let side = if up { "Like" } else { "Dislike" };
            let key = format!("comment-{side}-{n}");
            let button = if up {
                like(s, Some(Say::new(&key, &name).can(can)), on, count)
            } else {
                icon(s, Say::new(&key, &name).can(can), glyph, on)
            };
            if c.busy() {
                button.aria_disabled(true).busy(true)
            } else if why.is_some() {
                button
            } else {
                let id = r.id.clone();
                button.on_press(move |s: &mut State, tx: &mut Tx| {
                    if !tx.key_repeat() && tx.press_clicks() <= 1 {
                        press(s, generation, action, Some(id.clone()));
                    }
                })
            }
        } else if up {
            like(s, None, on, count)
        } else if actor(page).is_some() {
            rune::el()
                .size(32., 32.)
                .center()
                .child(glyph.el(18., s.look.light.ink2))
        } else {
            continue;
        };
        votes = votes.child(thumb);
    }
    let mut line = row()
        .ml(-space::ROW_REACH)
        .center_y()
        .min_h(32.)
        .flex_wrap()
        .gap(6.)
        .child(votes);
    if !page.paused && actor(page).is_some_and(|a| r.allows(a, Action::Reply)) {
        let id = r.id.clone();
        let label = s.tr(/* tr */ "Reply");
        let reply = action(s, Say::new(&format!("comment-reply-{n}"), &label).can(can));
        line = line.child(
            motion::rests(reply, why.is_some(), 0., s.wheel.reduced.get())
                .label(format!("{label} · {}", r.author))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    start(s, tx, generation, Action::Reply, Some(id.clone()))
                }),
        );
    }
    line
}

pub(super) fn wash(s: &State, on: bool) -> El {
    let wash = rune::el()
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .radius(12.)
        .fill(s.look.hover)
        .inert()
        .a11y_hidden();
    motion::lit(wash, on, s.wheel.reduced.get())
}

// Reserve the first digit in the hit area. At zero the ground and its ring
// still match the round Dislike button, centred on the thumb.
fn like(s: &State, say: Option<Say<'_>>, on: On, count: &str) -> El {
    let lit = on == On::Icon;
    let counted = !matches!(count, "" | "0");
    let live = say.is_some_and(|say| say.live());
    let mut base = if let Some(say) = say {
        let base = parts::target(&s.look, say, true)
            .checked(lit)
            .help(say.name);
        match say.can {
            Can::Yes if !counted => parts::felt(base, 0.96).no_focus_ring().child(
                rune::el()
                    .absolute(0., 0.)
                    .size(32., 32.)
                    .radius(16.)
                    .group_fill(s.look.hover)
                    .focus_ring_for(say.key, 2., -2., s.look.ink),
            ),
            Can::Yes => parts::felt(base, 0.96).hover_fill(s.look.hover),
            Can::No(why) => base.help_row(why).opacity(0.42),
            Can::Busy => base,
        }
    } else {
        row().center_y()
    };
    let light = s.look.light;
    let solid = Glyph::Approved.el(18., light.ink).absolute(0., 0.);
    let mut thumb =
        Glyph::ThumbUp
            .el(18., light.ink2)
            .child(motion::lit(solid, lit, s.wheel.reduced.get()));
    if live {
        thumb = thumb.group_color(light.ink);
    }
    base = base
        .justify_start()
        .h(32.)
        .min_w(43.)
        .pl(7.)
        .pr(8.)
        .gap(3.)
        .radius(16.)
        .child(thumb);
    if counted {
        if say.is_none_or(|say| say.live()) {
            base = base.description(count);
        }
        base = base.child(motion::answers(
            parts::say(count, Type::Clock, light.ink2),
            s.wheel.reduced.get(),
        ));
    }
    base
}

pub(super) fn manage(s: &State, t: &Thread, r: &Comment, generation: u64) -> Vec<Option<El>> {
    use crate::ui::Icon;
    let Some(page) = t.page.as_ref() else {
        return vec![];
    };
    let Some(actor) = actor(page) else {
        return vec![];
    };
    let Some(n) = page.rows.iter().position(|row| row.id == r.id) else {
        return vec![];
    };
    let mut items = vec![];
    if editing(s, t, page, r) {
        return items;
    }
    for (action, command, name, icon) in [
        (Action::Edit, "edit", s.tr("Edit"), Icon::Rename),
        (Action::Delete, "delete", s.tr("Delete"), Icon::Delete),
    ] {
        if !r.allows(actor, action) {
            continue;
        }
        let key = format!("comment-{command}-{n}");
        let id = r.id.clone();
        let button = menus::comment_action(s, &key, &name, icon);
        let button = if let Some(why) = comment_hold(s) {
            button
                .aria_disabled(true)
                .description(s.tr(why))
                .help(s.tr(why))
                .opacity(0.45)
        } else if s.queue.comments.compose.busy() {
            button.aria_disabled(true).busy(true).opacity(0.45)
        } else {
            button.on_entry(move |s, tx| {
                if !writable(s, generation) {
                    return;
                }
                if action == Action::Edit {
                    menus::close(s);
                    start(s, tx, generation, action, Some(id.clone()));
                } else {
                    ask_delete(s, tx, generation, id.clone(), n);
                }
            })
        };
        items.push(Some(button));
    }
    if !items.is_empty() {
        items.push(None);
    }
    items
}

fn ask_delete(s: &mut State, tx: &mut Tx, generation: u64, id: String, n: usize) {
    let Some(t) = s.queue.comments.thread.as_deref() else {
        return;
    };
    if let Some(question) = Question::delete(t, generation, id, n) {
        menus::ask_comment(s, tx, question);
    }
}

/// States for the offline film. Keep the fixture source even when showing
/// what a visitor sees, so no press can ever reach a real discussion.
#[cfg(feature = "probe")]
pub(crate) fn moment(s: &mut State, state: &str) -> Result<(), String> {
    let d = &mut s.queue.comments;
    let t = d.thread.as_mut().ok_or("No discussion")?;
    if !matches!(&*t.source, Source::Fixtures(_)) {
        return Err("Not a fixture".into());
    }
    if state == "ready" && t.page.is_none() {
        d.pending = None;
        request(s, Read::First);
        return Ok(());
    }
    let page = t.page.as_mut().ok_or("No comments page")?;
    match state {
        "long" => {
            let first = page.rows.first_mut().ok_or("No fixture comment")?;
            first.pinned = false;
            first
                .text
                .push_str(&" Listen again for the quiet notes behind the guitar.".repeat(7));
        }
        "own" | "one" | "empty" => {
            let first = page.rows.first_mut().ok_or("No fixture comment")?;
            first.author = "@mira".into();
            first.likes.clear();
            first.liked = "1".into();
            first.pinned = false;
            if state != "own" {
                first.more = None;
                first.replies.clear();
                page.rows.truncate(usize::from(state == "one"));
                page.more = None;
                page.sorts = [None, None];
                page.count = if state == "one" {
                    "1 comment"
                } else {
                    "0 comments"
                }
                .into();
            }
            page.fixture_actions();
        }
        "signed-out" => {
            page.actor = None;
            s.signed_in = false;
        }
        "loading" => {
            t.page = None;
            d.pending = Some(super::Pending(task::boxed_on(
                &s.transport.runtime,
                async {},
            )));
        }
        "error" | "offline" | "off" => {
            t.page = None;
            t.failed = Some((
                Read::First,
                match state {
                    "offline" => super::Failure::Offline,
                    "off" => super::Failure::Disabled,
                    _ => super::Failure::Invalid,
                },
            ));
        }
        "blocked" => {
            t.failed = Some((
                Read::Replies(page.rows.first().ok_or("No fixture comment")?.id.clone()),
                super::Failure::Offline,
            ))
        }
        "refused" => {
            let key = menus::comment_question(s).ok_or("No question")?.key.clone();
            s.queue.comments.compose.result = Some((key, Outcome::Refused));
        }
        _ => return Err(format!("Unknown comments state: {state}")),
    }
    Ok(())
}

#[cfg(all(test, not(feature = "probe")))]
pub(crate) fn fixture_editor(s: &State, _: &mut rune::Cx<State>) -> El {
    let mut page = Page::default();
    page.fixture_actions();
    let t = Thread::new(
        super::Target(super::TrackId("example".into()), None),
        s.source(),
    );
    editor(s, &t, &page, None)
}

/// An unsent draft or a pending post, without a controller or a comment request.
#[cfg(all(test, not(feature = "probe")))]
pub(crate) fn fixture_comment(s: &mut State, sending: bool) -> impl Fn(&State) -> bool + use<> {
    let mut page = Page::default();
    page.fixture_actions();
    let key = Key {
        channel: page.actor.unwrap().draft_owner(),
        video: "example".into(),
        id: None,
        action: Action::Post,
    };
    let c = &mut s.queue.comments.compose;
    if sending {
        c.sending = Some(Sending {
            key,
            revision: 1,
            valid: Arc::new(AtomicBool::new(true)),
            generation: 1,
        });
    } else {
        c.drafts.push(Draft {
            key,
            title: String::new(),
            cover: None,
            name: String::new(),
            original: String::new(),
            edit: {
                let mut edit = TextEdit::new("unfinished");
                edit.set_selection(3, 3);
                edit
            },
            revision: 1,
            uncertain: false,
            warned: false,
        });
        c.active = Some(0);
    }
    move |s| {
        let c = &s.queue.comments.compose;
        if sending {
            c.busy()
        } else {
            c.draft().is_some_and(|d| {
                d.edit.text.as_str() == "unfinished" && (d.edit.anchor, d.edit.focus) == (3, 3)
            })
        }
    }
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
            cover: None,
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
    fn a_keyboard_post_keeps_the_previous_first_row_and_returns_focus_to_add() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = setup();
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        let mut rt = crate::probe::mount(s, (480., 760.));
        rt.update(|_, tx| tx.focus("comment-editor", true));
        rt.step_headless(0.3);
        let first = rt.state.queue.comments.thread.as_ref().unwrap();
        let old = super::super::view::body_key(&first.target.0.0, "one");
        let y = rt.presented(&old).unwrap().0[1];
        let generation = rt.state.queue.comments.generation;
        let done = rt
            .state
            .hold_reply(|s| press(s, generation, Action::Post, None));
        rt.state.post().send(done);
        rt.frame(1. / 120.);
        let (at, ink) = rt.presented(&old).unwrap();
        assert!(
            ink > 0.99 && (at[1] - y).abs() < 5.,
            "{at:?} at {ink}, was {y}"
        );
        rt.step_headless(0.3);
        assert_eq!(rt.presented_focus_key(), Some("comment-add"));
        assert!(rt.presented(&old).unwrap().0[1] > y);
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
        let [x, y, _, small] = rt.presented("comment-viewport").unwrap().0;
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
        let tall = rt.presented("comment-viewport").unwrap().0[3];
        assert!(
            tall > small && tall <= 141.,
            "field heights {small}, {tall}"
        );
        let field = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("comment-editor"))
            .unwrap();
        assert!(field.rect[3] > tall && field.visible[3] <= tall + 1.);
        assert!(
            field.rect[1] < field.visible[1],
            "the caret stayed above the last line"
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
    fn opening_the_third_reply_reveals_its_buttons_and_keeps_them_below_long_text() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for width in [480., 1100.] {
            let mut s = crate::probe::start("still-comments", true).unwrap();
            s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
            let mut rt = crate::probe::mount(s, (width, 720.));
            crate::probe::ceilings::settle(&mut rt);
            rt.update(|_, tx| {
                tx.scroll_into_view("comment-reply-2");
                tx.focus("comment-reply-2", true);
            });
            rt.step_headless(0.5);
            let y = |rt: &rune::Runtime<State>| rt.presented("comment-reply-2").unwrap().0[1];
            let start = y(&rt);
            crate::probe::press(&mut rt, rune::Key::Enter);
            rt.step_headless(0.04);
            let early = y(&rt);
            crate::probe::ceilings::settle(&mut rt);
            assert!(
                start > early && early > y(&rt),
                "reply jumped at {width}: {start}, {early}, {}",
                y(&rt)
            );
            for input in ["Hi", &"غيتار".repeat(150)] {
                rt.ime(rune::Ime::Commit(input.into()));
                crate::probe::ceilings::settle(&mut rt);
                assert_eq!(rt.presented_focus_key(), Some("comment-editor"));
                let at = |key: &str| {
                    rt.elements()
                        .into_iter()
                        .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
                        .unwrap()
                };
                for el in [at("comment-channel"), at("comment-cancel")] {
                    assert!(
                        (el.visible[3] - el.rect[3]).abs() < 1.,
                        "{width}: {:?} vs {:?}",
                        el.rect,
                        el.visible
                    );
                }
                let field = at("comment-editor").visible;
                assert!(field[1] + field[3] <= at("comment-cancel").rect[1]);
            }
        }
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
                let y = rt.presented(button).unwrap().0[1];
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
                assert_eq!(rt.presented(button).unwrap().0[1], y);
                assert!(rt.presented("comment-sent-0").is_none());
                assert!(
                    rt.elements()
                        .iter()
                        .any(|e| e.key.as_deref() == Some("comment-time")
                            && e.text.as_deref() == Some("2 days ago"))
                );
                rt.update(|s, _| s.queue.comments.compose.sent_until = Some(Instant::now()));
                rt.step_headless(0.1);
                assert!(rt.presented("comment-sent-0").is_none());
                assert_eq!(rt.presented(button).unwrap().0[1], y);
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
    fn first_like_fits_inside_the_button_without_moving_its_neighbours() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-comments", true).unwrap();
        let first = &mut s
            .queue
            .comments
            .thread
            .as_mut()
            .unwrap()
            .page
            .as_mut()
            .unwrap()
            .rows[0];
        first.likes = "0".into();
        first.liked = "1".into();
        let mut rt = crate::probe::reduced(s, (480., 760.));
        let targets = |rt: &rune::Runtime<State>| {
            ["comment-Like-0", "comment-Dislike-0", "comment-reply-0"]
                .map(|key| rt.presented(key).unwrap().0)
        };
        let before = targets(&rt);
        let thumb = |rt: &rune::Runtime<State>| {
            rt.elements()
                .into_iter()
                .find(|e| e.path.contains("comment-Like-0") && e.rect[2] == 18.)
                .unwrap()
                .rect[0]
        };
        assert_eq!(before[0][2], 43.);
        assert_eq!(thumb(&rt), before[0][0] + 7.);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.path.contains("comment-Like-0")
                    && e.rect == [before[0][0], before[0][1], 32., 32.])
        );
        assert_eq!(before[0][0] + before[0][2], before[1][0]);
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("0") && e.path.contains("comment-Like-0"))
        );
        rt.click("comment-Like-0");
        rt.frame(0.);
        assert_eq!(targets(&rt), before);
        assert_eq!(thumb(&rt), before[0][0] + 7.);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("1") && e.path.contains("comment-Like-0"))
        );
    }

    #[test]
    fn delete_opens_from_more_without_moving_the_list_and_only_answers_its_target() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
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
        for row in &mut page.rows[..2] {
            row.author = "@mira".into();
        }
        page.fixture_actions();
        let mut rt = crate::probe::reduced(s, (1100., 760.));
        let rows = |rt: &rune::Runtime<State>| {
            ["comment-menu-0", "comment-menu-1"].map(|key| rt.presented(key).unwrap().0)
        };
        let before = rows(&rt);
        assert!(rt.presented("comment-delete-0").is_none());
        rt.click("comment-menu-0");
        rt.step_headless(0.2);
        rt.click("comment-delete-0");
        rt.step_headless(0.2);
        assert_eq!(rt.presented_focus_key(), Some("comment-keep"));
        assert_eq!(rows(&rt), before);
        let [x, y, w, h] = rt.presented("comment-delete-card").unwrap().0;
        assert!((x + w - before[0][0] - before[0][2]).abs() < 1.);
        assert!(y + h <= before[0][1]);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("Delete this comment and its replies?"))
        );
        let generation = rt.state.queue.comments.generation;
        press(
            &mut rt.state,
            generation,
            Action::Delete,
            Some("two".into()),
        );
        assert!(!rt.state.queue.comments.compose.busy());
        rt.click("comment-delete-confirm");
        let end = Instant::now() + Duration::from_secs(3);
        while rt.state.queue.comments.compose.busy() {
            assert!(Instant::now() < end, "fixture delete did not finish");
            std::thread::park_timeout(Duration::from_millis(5));
            rt.frame(0.01);
        }
        let t = rt.state.queue.comments.thread.as_ref().unwrap();
        assert!(t.row("one").is_none() && t.row("two").is_some());
    }

    #[test]
    fn the_last_deletion_and_first_post_update_a_complete_discussion() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = setup();
        moment(&mut s, "one").unwrap();
        let generation = s.queue.comments.generation;
        ask_delete(&mut s, &mut Tx::default(), generation, "one".into(), 0);
        let done = s.hold_reply(|s| press(s, generation, Action::Delete, Some("one".into())));
        done(&mut s);
        menus::close(&mut s);
        let mut rt = crate::probe::reduced(s, (480., 760.));
        let header = |rt: &rune::Runtime<State>, label: &str| {
            rt.elements()
                .iter()
                .any(|e| e.path.contains("discussion-head") && e.text.as_deref() == Some(label))
        };
        assert!(!header(&rt, "0 comments"));
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("No comments yet."))
        );
        rt.update(|s, _| {
            let generation = s.queue.comments.generation;
            let done = s.hold_reply(|s| press(s, generation, Action::Post, None));
            done(s);
        });
        rt.step_headless(0.1);
        assert!(header(&rt, "1 comment"));
    }

    #[test]
    fn dismissing_the_draft_popup_keeps_the_text_and_the_list_in_place() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut rt = crate::probe::reduced(setup(), (1100., 760.));
        let before = rt.presented("comment-menu-0").unwrap().0;
        for how in ["escape", "outside", "wheel", "scroll list", "keep"] {
            rt.update(|_, tx| tx.focus("comment-cancel", true));
            crate::probe::press(&mut rt, rune::Key::Enter);
            rt.step_headless(0.2);
            assert_eq!(rt.presented_focus_key(), Some("comment-keep-editing"));
            let [x, y, w, h] = rt.presented("comment-discard-card").unwrap().0;
            let [left, _, wide, _] = rt.presented("queue-content").unwrap().0;
            assert!(x >= left && x + w <= left + wide, "{x} {w} {left} {wide}");
            let [cx, cy, cw, ch] = rt.presented("comment-cancel").unwrap().0;
            let channel = rt.presented("comment-channel").unwrap().0;
            assert!(
                (x + w - cx - cw).abs() < 1.,
                "popup {x} + {w}, cancel {cx} + {cw}"
            );
            assert!(y + h <= channel[1] || y >= cy + ch);
            match how {
                "escape" => crate::probe::press(&mut rt, rune::Key::Escape),
                "outside" => {
                    rt.pointer_down(40., 100.);
                    rt.pointer_up(40., 100.);
                }
                // wheel() scrolls a viewport directly. The desktop routes a wheel
                // event to the element under the pointer first.
                "wheel" => rt.wheel_event(rune::WheelEvent::new(0., -40.).at(x + 10., y + 10.)),
                "scroll list" => rt.wheel_event(
                    rune::WheelEvent::new(0., -40.).at(before[0] + 10., before[1] + 10.),
                ),
                _ => crate::probe::press(&mut rt, rune::Key::Enter),
            }
            rt.step_headless(0.3);
            assert!(!asking(&rt.state), "{how}");
            let back = if how == "keep" {
                "comment-editor"
            } else {
                "comment-cancel"
            };
            assert_eq!(rt.presented_focus_key(), Some(back), "{how}");
            assert_eq!(
                rt.state.queue.comments.compose.draft().unwrap().edit.text,
                "one press"
            );
            assert_eq!(rt.presented("comment-menu-0").unwrap().0, before);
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
                    assert_eq!(button[3], 32.);
                    let count = elements
                        .iter()
                        .find(|e| {
                            e.path.contains(&format!("comment-Like-{n}/")) && e.text.is_some()
                        })
                        .unwrap();
                    assert!(count.rect[0] + count.rect[2] <= button[0] + button[2]);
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
    fn keyboard_delete_returns_to_more_on_escape_and_the_parent_after_success() {
        use crate::probe::press as key;
        use rune::Key;
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-comments", true).unwrap();
        let done = s.hold_reply(|s| request(s, Read::Replies("one".into())));
        done(&mut s);
        let mut rt = crate::probe::reduced(s, (480., 720.));
        let ring = |rt: &rune::Runtime<State>, name: &str| {
            assert_eq!(rt.presented_focus_key(), Some(name));
            assert!(
                rt.elements().iter().any(|e| e.focused && e.focus_visible),
                "no ring on {name}"
            );
        };
        rt.update(|_, tx| tx.focus("comment-menu-5", true));
        for escape in [true, false] {
            key(&mut rt, Key::Enter);
            key(&mut rt, Key::Down);
            key(&mut rt, Key::Enter);
            ring(&rt, "comment-keep");
            if escape {
                key(&mut rt, Key::Escape);
                rt.step_headless(0.2);
                ring(&rt, "comment-menu-5");
            } else {
                key(&mut rt, Key::Tab);
                ring(&rt, "comment-delete-confirm");
                key(&mut rt, Key::Enter);
                let end = Instant::now() + Duration::from_secs(3);
                while rt.state.queue.comments.compose.busy() {
                    assert!(Instant::now() < end, "fixture delete did not finish");
                    std::thread::park_timeout(Duration::from_millis(5));
                    rt.frame(0.01);
                }
                rt.step_headless(0.2);
                ring(&rt, "comment-menu-0");
            }
        }
    }

    #[test]
    fn a_refused_delete_stays_anchored_to_its_own_reply() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-comments", true).unwrap();
        let done = s.hold_reply(|s| request(s, Read::Replies("one".into())));
        done(&mut s);
        let mut rt = crate::probe::reduced(s, (480., 920.));
        rt.update(|_, tx| tx.focus("comment-menu-5", true));
        rt.frame(0.);
        crate::probe::press(&mut rt, rune::Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("comment-edit-5"));
        crate::probe::press(&mut rt, rune::Key::Down);
        assert_eq!(rt.presented_focus_key(), Some("comment-delete-5"));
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
        let menu = rt.presented("comment-menu-5").unwrap().0;
        assert!(top + height <= menu[1]);
        let errors = rt
            .elements()
            .into_iter()
            .filter(|e| e.text.as_deref() == Some("YouTube declined this change."))
            .collect::<Vec<_>>();
        assert_eq!(errors.len(), 1);
        assert!((top..top + height).contains(&errors[0].rect[1]));
        crate::probe::press(&mut rt, rune::Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some("comment-menu-5"));
        assert!(!asking(&rt.state));

        let s = &mut rt.state;
        let generation = s.queue.comments.generation;
        let t = s.queue.comments.thread.as_mut().unwrap();
        t.long.insert("reply".into());
        ask_delete(s, &mut Tx::default(), generation, "reply".into(), 5);
        let done = s.hold_reply(|s| press(s, generation, Action::Delete, Some("reply".into())));
        done(s);
        let t = s.queue.comments.thread.as_mut().unwrap();
        assert!(t.row("reply").is_none());
        assert!(!t.long.contains("reply"));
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
            rt.click("comment-menu-1");
            rt.step_headless(0.15);
            rt.click("comment-delete-1");
            rt.step_headless(0.15);
            assert!(asking(&rt.state));
            assert!(rt.presented("comment-delete-card").is_some());
            let before = rt.presented("comment-menu-1").unwrap().0;
            rt.update(move |s, _| reply(s));
            rt.step_headless(0.15);
            let t = rt.state.queue.comments.thread.as_ref().unwrap();
            if fails {
                assert!(matches!(t.failed, Some((Read::Replies(_), _))));
                assert_eq!(rt.presented("comment-menu-1").unwrap().0, before);
                assert!(rt.presented("comments-retry").is_none());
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
            if fails {
                assert!(rt.presented("comments-retry").is_some());
            }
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
            tx.scroll_into_view("comment-menu-5");
            tx.focus("comment-menu-5", true);
        });
        rt.step_headless(0.1);
        crate::probe::press(&mut rt, rune::Key::Enter);
        crate::probe::press(&mut rt, rune::Key::Down);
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
    fn draft_rows_reverse_below_the_field_without_moving_it() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = setup();
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        let generation = s.queue.comments.generation;
        start(
            &mut s,
            &mut Tx::default(),
            generation,
            Action::Reply,
            Some("one".into()),
        );
        s.queue.comments.compose.active = None;
        let mut rt = crate::probe::mount(s, (480., 720.));
        crate::probe::ceilings::settle(&mut rt);
        let field = rt.presented("comment-add").unwrap().0;
        let next = |rt: &rune::Runtime<State>| rt.presented("comment-menu-0").unwrap().0[1];
        let closed = next(&rt);
        // Runtime::click settles an animation before sending the next press.
        let (x, y) = rt.find("comment-drafts").unwrap();
        let toggle = |rt: &mut rune::Runtime<State>| {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        };
        toggle(&mut rt);
        for _ in 0..6 {
            rt.frame(1. / 120.);
            assert_eq!(rt.presented("comment-add").unwrap().0, field);
        }
        let halfway = next(&rt);
        toggle(&mut rt);
        rt.frame(1. / 120.);
        assert!((next(&rt) - halfway).abs() < 24.);
        crate::probe::ceilings::settle(&mut rt);
        assert!((next(&rt) - closed).abs() < 1.);
        rt.click("comment-drafts");
        crate::probe::ceilings::settle(&mut rt);
        assert!(closed < halfway && halfway < next(&rt));
        assert_eq!(rt.presented("comment-add").unwrap().0, field);
    }

    #[test]
    fn a_single_draft_stays_readable_without_posting_rights_or_a_parent() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = setup();
        let d = &mut s.queue.comments;
        let t = d.thread.as_mut().unwrap();
        let draft = &mut d.compose.drafts[0];
        draft.key = key(t, Action::Reply, Some("removed".into())).unwrap();
        draft.name = "@river".into();
        let original = "   one\n\n  two\tثلاثة";
        draft.edit = TextEdit::new(original);
        d.compose.active = None;
        t.page.as_mut().unwrap().forms = Default::default();
        s.settings.zoom = 150;
        let mut rt = crate::probe::reduced(s, (480., 600.));
        assert!(rt.presented("comment-add").is_none());
        assert!(rt.presented("comment-drafts").is_none());
        assert!(rt.accessibility_tree().nodes.iter().any(|(_, n)| {
            n.author_id() == Some("draft-0")
                && n.label() == Some("Reopen draft. Reply to @river. test. one two ثلاثة")
        }));
        rt.click("draft-0");
        rt.step_headless(0.2);
        assert_eq!(rt.presented_focus_key(), Some("comment-editor"));
        assert_eq!(
            rt.state.queue.comments.compose.draft().unwrap().edit.text,
            original
        );
        assert!(!rt.elements().iter().any(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("comment-submit-"))
        }));
        crate::probe::press(&mut rt, rune::Key::Escape);
        rt.step_headless(0.2);
        rt.click("comment-discard");
        rt.step_headless(0.2);
        assert_eq!(rt.presented_focus_key(), Some("queue-tab-comments"));
        assert!(rt.state.queue.comments.compose.drafts.is_empty());
    }

    #[test]
    fn two_reply_drafts_keep_their_recipients_when_the_song_changes() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let s = crate::probe::start("still-comments", true).unwrap();
        let mut rt = crate::probe::reduced(s, (480., 720.));
        for (i, text) in ["second guitar", "صوت"].into_iter().enumerate() {
            rt.click(&format!("comment-reply-{i}"));
            rt.step_headless(0.2);
            rt.ime(rune::Ime::Commit(text.into()));
            rt.step_headless(0.2);
        }
        let player = rt.state.player.as_mut().unwrap();
        let original = player.current.replace(player.upcoming[0].clone()).unwrap();
        let change = rt.state.hold_reply(sync);
        rt.update(move |s, _| change(s));
        rt.step_headless(0.2);
        let form = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("comment-form"))
            .unwrap();
        assert!((form.rect[3] - form.visible[3]).abs() < 1.);
        rt.click("comment-current");
        rt.step_headless(0.2);
        assert_eq!(rt.presented_focus_key(), Some("comment-drafts"));
        let field = rt.presented("comment-add").unwrap().0;
        assert!(rt.presented("draft-0").is_none());
        assert!(rt.accessibility_tree().nodes.iter().any(|(_, n)| {
            n.author_id() == Some("comment-drafts") && n.label() == Some("Show 2 drafts")
        }));
        crate::probe::press(&mut rt, rune::Key::Enter);
        rt.step_headless(0.2);
        assert_eq!(rt.presented("comment-add").unwrap().0, field);
        for (i, name) in ["@river", "@noor"].into_iter().enumerate() {
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.path.contains(&format!("draft-{i}"))
                        && e.visible[3] > 0.
                        && e.text.as_ref().is_some_and(|t| t.contains(name)))
            );
        }
        rt.click("draft-0");
        rt.step_headless(0.2);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("Reply to @river"))
        );
        assert!(!rt.elements().iter().any(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("comment-submit-"))
        }));
        rt.update(move |s, _| {
            s.player.as_mut().unwrap().current = Some(original);
            let back = s.hold_reply(sync);
            back(s);
        });
        rt.step_headless(0.2);
        let c = &rt.state.queue.comments.compose;
        assert_eq!(c.draft().unwrap().edit.text, "second guitar");
        assert_eq!(c.drafts[1].edit.text, "صوت");
        assert!(rt.elements().iter().any(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("comment-submit-"))
        }));
    }

    #[test]
    fn reopening_a_distant_reply_mounts_its_editor_before_focusing() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = setup();
        let d = &mut s.queue.comments;
        let t = d.thread.as_mut().unwrap();
        let page = t.page.as_mut().unwrap();
        let base = page.rows[0].clone();
        page.rows.extend((0..80).map(|i| Comment {
            id: format!("distant{i}"),
            ..base.clone()
        }));
        page.fixture_actions();
        d.compose.drafts[0].key = key(t, Action::Reply, Some("distant65".into())).unwrap();
        d.compose.active = None;
        s.settings.zoom = 150;
        let mut rt = crate::probe::reduced(s, (480., 600.));
        rt.step_headless(0.5);
        rt.update(|_, tx| tx.focus("draft-0", true));
        rt.step_headless(0.2);
        crate::probe::press(&mut rt, rune::Key::Enter);
        rt.step_headless(0.6);
        assert_eq!(rt.presented_focus_key(), Some("comment-editor"));
        let [_, top, _, height] = rt.presented("comments-scroll").unwrap().0;
        let [_, y, _, h] = rt.presented("comment-editor").unwrap().0;
        assert!(y >= top && y + h <= top + height);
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

        // The account check can start between drawing an editor and the next keystroke.
        key(&mut rt, Key::Left);
        let draft = |s: &State| {
            let edit = &s.queue.comments.compose.draft().unwrap().edit;
            (edit.text.clone(), edit.anchor, edit.focus)
        };
        let before = draft(&rt.state);
        let mut checking = crate::probe::start("still-account", true).unwrap();
        crate::account::preview(&mut checking, "wait");
        let account = std::mem::take(&mut checking.account);
        rt.update(move |s, _| s.account = account);
        rt.ime(rune::Ime::Commit("late".into()));
        rt.frame(0.);
        let tree = rt.accessibility_tree();
        for id in [
            "comment-add",
            "comment-editor",
            "comment-reply-0",
            "comment-cancel",
        ] {
            assert!(
                tree.nodes.iter().any(|(_, n)| {
                    n.author_id() == Some(id)
                        && n.is_disabled()
                        && n.description() == Some("Checking the session…")
                }),
                "{id}"
            );
        }
        key(&mut rt, Key::Left);
        rt.ime(rune::Ime::Commit("late".into()));
        rt.frame(0.);
        assert_eq!(draft(&rt.state), before);
        rt.update(|s, _| s.account = Default::default());
        rt.frame(0.);
        assert_eq!(draft(&rt.state), before);
        key(&mut rt, Key::Right);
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
            if start == "comment-edit-0" {
                rt.click("comment-menu-0");
                rt.step_headless(0.2);
            }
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
            let (_, submit) = tree
                .nodes
                .iter()
                .find(|(_, n)| {
                    n.author_id()
                        .is_some_and(|id| id.starts_with("comment-submit-"))
                })
                .unwrap();
            let reason = if start == "comment-edit-0" {
                "Make a change before saving."
            } else {
                "Write something before sending."
            };
            assert!(submit.is_disabled() && !submit.is_busy(), "{start}");
            assert_eq!(submit.description(), Some(reason), "{start}");
        }
    }

    fn held_post(s: &mut State) -> impl FnOnce(&mut State, Outcome) + use<> {
        let generation = s.queue.comments.generation;
        let late = s
            .capture_replies(|s| press(s, generation, Action::Post, None))
            .recv_timeout(Duration::from_secs(3))
            .expect("the offline post did not answer");
        let valid = s
            .queue
            .comments
            .compose
            .sending
            .as_ref()
            .unwrap()
            .valid
            .clone();
        move |s, result| {
            finish(s, &valid, result, None);
            late(s);
        }
    }

    #[test]
    fn closing_during_the_send_check_keeps_the_draft_and_cancellation_visible() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for (closed, result) in [
            (false, Outcome::Cancelled),
            (false, Outcome::Refused),
            (false, Outcome::Expired),
            (true, Outcome::Expired),
            (true, Outcome::Cancelled),
        ] {
            let mut s = setup();
            let finish = held_post(&mut s);
            if closed {
                crate::queue::select(&mut s, crate::queue::Tab::UpNext);
            }
            finish(&mut s, result);
            preview(&mut s);
            let mut rt = crate::probe::reduced(s, (840., 760.));
            if closed && result == Outcome::Cancelled || result == Outcome::Refused {
                assert!(rt.presented("comment-editor").is_some(), "hidden draft");
                assert!(
                    rt.presented("comment-problem").is_some(),
                    "hidden cancellation"
                );
            } else {
                assert!(rt.presented("comment-editor").is_none(), "unverified actor");
                assert!(rt.presented("comments-account").is_some());
                rt.update(|s, _| {
                    let refresh = s.hold_reply(|s| request(s, Read::Refresh));
                    refresh(s);
                });
                rt.step_headless(0.2);
                assert!(rt.presented("comment-editor").is_some(), "verified owner");
            }
            assert_eq!(
                rt.state.queue.comments.compose.draft().unwrap().edit.text,
                "one press"
            );
        }
    }

    #[test]
    fn a_post_wait_wakes_the_idle_editor_once_when_it_can_send_again() {
        let mut s = setup();
        let finish = held_post(&mut s);
        finish(&mut s, Outcome::Wait(60));
        let mut tx = Tx::default();
        assert!(!poll(&mut s, &mut tx));
        assert!(tx.has_arming_wakes(), "nothing will enable Post");
        assert!(
            !tx.has_immediate_wake_at(0., 0),
            "idle wait requested a frame"
        );
        s.queue.comments.cooldown = Some(Instant::now());
        assert!(poll(&mut s, &mut Tx::default()));
        assert!(s.queue.comments.cooldown.is_none());
        assert!(!poll(&mut s, &mut Tx::default()));
    }

    #[test]
    fn picking_the_default_channel_again_restores_its_draft() {
        use featherplay_ytm::Identity;
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut rt = crate::probe::reduced(setup(), (840., 760.));
        let switch = |s: &mut State, identity: Identity, other: bool| {
            let d = &mut s.queue.comments;
            d.generation += 1;
            let page = d.thread.as_mut().unwrap().page.as_mut().unwrap();
            page.fixture_actions_as(identity);
            if other {
                page.actor.as_mut().unwrap().id = "UCZYXWVUTSRQPONMLKJIHGFE".into();
            }
        };
        rt.update(|s, tx| {
            // Two drafts on the automatic channel and six on another fill the list.
            start(
                s,
                tx,
                s.queue.comments.generation,
                Action::Reply,
                Some("one".into()),
            );
            switch(s, Identity::new(0, Some("321")).unwrap(), true);
            let generation = s.queue.comments.generation;
            for id in ["one", "two", "three", "four", "five"] {
                start(s, tx, generation, Action::Reply, Some(id.into()));
            }
            start(s, tx, generation, Action::Post, None);
        });
        rt.frame(0.);
        assert_eq!(rt.state.queue.comments.compose.drafts.len(), 8);
        assert_eq!(
            rt.state.queue.comments.compose.draft().unwrap().edit.text,
            ""
        );
        assert!(rt.presented("draft-0").is_none());

        rt.update(|s, _| switch(s, Identity::new(0, None).unwrap(), false));
        rt.frame(0.);
        rt.click("comment-drafts");
        rt.frame(0.);
        assert!(
            rt.presented("draft-0").is_some(),
            "original draft missing from list"
        );
        assert!(rt.presented("comment-editor").is_none());
        rt.update(|s, tx| start(s, tx, s.queue.comments.generation, Action::Post, None));
        rt.frame(0.);
        assert!(rt.presented("comment-editor").is_some());
        let c = &rt.state.queue.comments.compose;
        assert_eq!(c.drafts.len(), 8);
        assert_eq!(c.draft().unwrap().edit.text, "one press");
        // Writing at the top doesn't hide the way back to the reply.
        assert!(rt.presented("draft-1").is_some() && rt.presented("draft-0").is_none());
        crate::probe::press(&mut rt, rune::Key::Escape);
        rt.click("comment-discard");
        rt.frame(0.);
        assert_eq!(rt.state.queue.comments.compose.drafts.len(), 7);
    }

    #[test]
    fn another_channel_cannot_edit_send_or_discard_a_hidden_draft() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut rt = crate::probe::reduced(setup(), (480., 600.));
        rt.update(|_, tx| tx.focus("comment-editor", true));
        rt.frame(0.);
        assert_eq!(rt.presented_focus_key(), Some("comment-editor"));

        let mut other = "UCZYXWVUTSRQPONMLKJIHGFE".to_owned();
        let mut switch = |s: &mut State, _: &mut Tx| {
            let d = &mut s.queue.comments;
            d.generation += 1;
            let page = d.thread.as_mut().unwrap().page.as_mut().unwrap();
            std::mem::swap(&mut page.actor.as_mut().unwrap().id, &mut other);
        };
        rt.update(&mut switch);
        rt.ime(rune::Ime::Commit("late".into()));
        rt.frame(0.);
        assert!(rt.presented("comment-editor").is_none());
        assert!(rt.presented("comment-add").is_some());
        let generation = rt.state.queue.comments.generation;
        press(&mut rt.state, generation, Action::Post, None);
        assert!(!rt.state.queue.comments.compose.busy());
        assert!(!escape(&mut rt.state, &mut Tx::default()));

        rt.update(switch);
        rt.frame(0.);
        assert!(rt.presented("comment-editor").is_some());
        assert_eq!(
            rt.state.queue.comments.compose.draft().unwrap().edit.text,
            "one press"
        );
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
        ask_delete(&mut s, &mut Tx::default(), generation, "one".into(), 0);
        assert!(menus::close(&mut s));
        press(&mut s, generation, Action::Delete, Some("one".into()));
        assert!(!s.queue.comments.compose.busy());
        let p = s.player.as_mut().unwrap();
        let original = p.current.replace(p.upcoming[0].clone()).unwrap();
        let first = s.hold_reply(sync);
        first(&mut s);
        let now = s.queue.comments.generation;
        press(&mut s, now, Action::Post, None);
        assert!(!s.queue.comments.compose.busy());
        assert_eq!(
            s.queue.comments.compose.draft().unwrap().edit.text,
            "one press"
        );

        // Back on its recording, send once and change songs before the reply.
        let other = s.player.as_mut().unwrap().current.replace(original);
        let back = s.hold_reply(sync);
        back(&mut s);
        let now = s.queue.comments.generation;
        let sent = s.hold_reply(|s| press(s, now, Action::Post, None));
        s.player.as_mut().unwrap().current = other;
        sync(&mut s);
        sent(&mut s);
        let read = s.hold_reply(sync);
        read(&mut s);
        let d = &s.queue.comments;
        assert!(d.compose.draft().is_none() && !d.compose.busy());
        let page = d.thread.as_ref().unwrap().page.as_ref().unwrap();
        assert!(page.rows.iter().all(|row| row.text != "one press"));
    }
}
