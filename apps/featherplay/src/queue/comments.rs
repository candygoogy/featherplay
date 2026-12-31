//! One discussion, requested only while the listener can see it.
pub(crate) mod compose;
#[cfg(feature = "probe")]
pub(crate) mod long;
mod pictures;
mod view;
use super::{State, Tab, tab, there};
use featherplay_controller::{catalog::Source, controller::UiEvent, task};
use featherplay_core::{model::TrackId, queue::EntryId};
use featherplay_ytm::comments::{Comment, Cursor, Failure, Page};
pub(in crate::queue) use pictures::landed_in_place;
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;
pub(crate) use view::options;
pub(super) use view::view;

pub(crate) fn has_row(s: &State, generation: u64, id: &str) -> bool {
    current(s, generation)
        && s.queue
            .comments
            .thread
            .as_ref()
            .is_some_and(|t| t.row(id).is_some())
}

#[derive(Clone, PartialEq, Eq)]
struct Target(TrackId, Option<EntryId>);
fn target(s: &State) -> Option<Target> {
    let p = s.player.as_ref()?;
    Some(Target(p.current.as_ref()?.id.clone(), p.queue.current))
}

#[derive(Clone)]
enum Read {
    First,
    // Check an action against its own page without remounting the list.
    Check(String),
    Refresh,
    Sort(bool),
    Next,
    Replies(String),
    Earlier,
}
enum Rows {
    Extended,
    Replaced,
}

struct Pending(JoinHandle<()>);
impl Drop for Pending {
    fn drop(&mut self) {
        self.0.abort()
    }
}

#[derive(Default)]
pub(super) struct Discussion {
    active: bool,
    compose: compose::Compose,
    generation: u64,
    thread: Option<Box<Thread>>,
    pending: Option<Pending>,
    cooldown: Option<Instant>,
}

struct Thread {
    target: Target,
    source: Arc<Source>,
    page: Option<Page>,
    failed: Option<(Read, Failure)>,
    reading: Option<Read>,
    used: VecDeque<Cursor>,
    previous: VecDeque<Option<Cursor>>,
    start: Option<Cursor>,
    expanded: HashSet<String>,
    /// The order and row count being revealed as one list.
    reveal: std::cell::Cell<Option<(bool, usize)>>,
    // Posted changes have no Tx until the next poll.
    anchor: Option<String>,
    posted: HashSet<String>,
    // IDs only. A stale continuation can repeat a removed row or its children.
    removed: VecDeque<String>,
    long: HashSet<String>,
    /// They were shown whole at some time, and may still be on their way back.
    unfolded: HashSet<String>,
    open: Option<(String, String)>,
    pictures: pictures::Pictures,
}

impl Thread {
    fn new(target: Target, source: Arc<Source>) -> Self {
        Self {
            target,
            source,
            page: None,
            failed: None,
            reading: None,
            used: VecDeque::new(),
            previous: VecDeque::new(),
            start: None,
            expanded: HashSet::new(),
            reveal: Default::default(),
            anchor: None,
            posted: HashSet::new(),
            removed: VecDeque::new(),
            long: HashSet::new(),
            unfolded: HashSet::new(),
            open: None,
            pictures: Default::default(),
        }
    }

    fn row(&self, id: &str) -> Option<&Comment> {
        self.page.as_ref()?.rows.iter().find(|r| r.id == id)
    }

    fn cursor(&self, read: &Read) -> Option<Option<Cursor>> {
        Some(match read {
            Read::First => None,
            Read::Refresh => self.start.clone(),
            Read::Check(id) => self
                .row(id)?
                .forms
                .location()
                .map(|(at, _)| at)
                .or_else(|| self.start.clone()),
            Read::Earlier => self.previous.back()?.clone(),
            Read::Sort(newest) => Some(self.page.as_ref()?.sorts[usize::from(*newest)].clone()?),
            Read::Next => Some(self.page.as_ref()?.more.clone()?),
            Read::Replies(id) => Some(self.row(id)?.more.clone()?),
        })
    }

    fn insert_created(&mut self, row: Comment) -> bool {
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        if page.rows.iter().any(|r| r.id == row.id) {
            return false;
        }
        if row
            .parent
            .as_ref()
            .is_some_and(|id| !page.rows.iter().any(|r| &r.id == id))
        {
            return false;
        }
        // At the window limit make room at the tail. Never evict a parent,
        // and leave a way to load the displaced row again from its own page.
        while page.rows.len() >= 500
            || page.rows.iter().map(Comment::bytes).sum::<usize>() + row.bytes() > 4 * 1024 * 1024
        {
            let leaf = |r: &Comment| {
                row.parent.as_ref() != Some(&r.id)
                    && !page
                        .rows
                        .iter()
                        .any(|child| child.parent.as_ref() == Some(&r.id))
            };
            let Some(i) = page
                .rows
                .iter()
                .rposition(|r| !self.posted.contains(&r.id) && leaf(r))
                .or_else(|| page.rows.iter().rposition(leaf))
            else {
                return false;
            };
            let last = page.rows.remove(i);
            self.long.remove(&last.id);
            self.expanded.remove(&last.id);
            if !self.posted.remove(&last.id)
                && let Some((cursor, parent)) = last.forms.location()
                && parent == last.parent
            {
                self.used.retain(|c| c != &cursor);
                if let Some(id) = parent {
                    if let Some(r) = page.rows.iter_mut().find(|r| r.id == id) {
                        r.more = Some(cursor);
                    }
                } else {
                    page.more = Some(cursor);
                }
            }
        }
        let at = if let Some(parent) = &row.parent {
            let Some(i) = page.rows.iter().position(|r| &r.id == parent) else {
                return false;
            };
            self.expanded.insert(parent.clone());
            i + 1
        } else {
            0
        };
        self.posted.insert(row.id.clone());
        page.rows.insert(at, row);
        true
    }

    fn accept(&mut self, read: &Read, at: Option<Cursor>, mut page: Page) -> Result<Rows, Failure> {
        if let Read::Check(id) = read {
            let old = self.page.as_mut().ok_or(Failure::Invalid)?;
            if old.actor.as_ref().map(|a| a.scope()) != page.actor.as_ref().map(|a| a.scope()) {
                return Err(Failure::Unverified);
            }
            if let Some(row) = old.rows.iter_mut().find(|r| r.id == *id)
                && let Some(fresh) = page
                    .rows
                    .into_iter()
                    .find(|r| r.id == *id && r.parent == row.parent)
            {
                row.vote = fresh.vote;
                row.likes = fresh.likes;
                row.liked = fresh.liked;
            }
            return Ok(Rows::Extended);
        }
        let before = page.rows.len();
        if !self.removed.is_empty() {
            let mut hidden: HashSet<_> = self.removed.iter().cloned().collect();
            page.rows.retain(|row| {
                if row
                    .parent
                    .as_ref()
                    .is_some_and(|parent| hidden.contains(parent))
                {
                    hidden.insert(row.id.clone());
                }
                !hidden.contains(&row.id)
            });
        }
        let removed = before != page.rows.len();
        let append = matches!(read, Read::Next | Read::Replies(_));
        // A refresh, a sort or a return to an earlier page starts a new walk.
        if !append {
            self.used.clear();
        } else if at.as_ref().is_some_and(|cursor| self.used.contains(cursor)) {
            return Err(Failure::Invalid);
        }
        // A deleted last reply can leave a stale count on its parent. A real
        // empty end is different from a loop or a page of duplicates.
        let empty_end =
            matches!(read, Read::Replies(_)) && page.rows.is_empty() && page.more.is_none();
        let fresh = |c: &Cursor| !self.used.contains(c) && Some(c) != at.as_ref();
        page.more = page.more.filter(fresh);
        for r in &mut page.rows {
            r.more = r.more.take().filter(fresh)
        }
        if append {
            let old = self.page.as_mut().ok_or(Failure::Invalid)?;
            if page.actor.as_ref().map(|a| a.scope()) != old.actor.as_ref().map(|a| a.scope()) {
                return Err(Failure::Unverified);
            }
            // A continuation consisting entirely of a reply just posted
            // still advances the cursor, unlike an ordinary duplicate page.
            let mut caught_up = Vec::new();
            page.rows.retain(|r| {
                let Some(known) = old.rows.iter().find(|o| o.id == r.id) else {
                    return true;
                };
                if self.posted.contains(&r.id)
                    && r.parent == known.parent
                    && r.channel == known.channel
                {
                    caught_up.push(r.id.clone());
                }
                false
            });
            if page.rows.is_empty() && !empty_end && !removed && caught_up.is_empty() {
                return Err(Failure::Invalid);
            }
            let full = old.rows.len() + page.rows.len() > 500
                || old
                    .rows
                    .iter()
                    .chain(&page.rows)
                    .map(Comment::bytes)
                    .sum::<usize>()
                    > 4 * 1024 * 1024;
            if let Read::Replies(id) = read {
                let children = !empty_end || old.rows.iter().any(|r| r.parent.as_ref() == Some(id));
                let parent = old
                    .rows
                    .iter_mut()
                    .find(|r| &r.id == id)
                    .ok_or(Failure::Invalid)?;
                if full {
                    return Err(Failure::Unavailable);
                }
                parent.more = page.more.take();
                if children {
                    self.expanded.insert(id.clone());
                    self.anchor = Some(view::body_key(&self.target.0.0, id));
                } else {
                    parent.replies.clear();
                    self.expanded.remove(id);
                }
            } else if !full {
                old.more = page.more.take();
            }
            // Only a successful append consumes its cursor. Try again needs it.
            if let Some(cursor) = &at {
                if self.used.len() == 128 {
                    self.used.pop_front();
                }
                self.used.push_back(cursor.clone());
            }
            if !full {
                // A later refresh can now remove these like any other server row.
                for id in caught_up {
                    self.posted.remove(&id);
                }
                old.rows.extend(page.rows);
                return Ok(Rows::Extended);
            }
            if self.previous.len() == 32 {
                self.previous.pop_front();
            }
            self.previous.push_back(self.start.take());
        } else if matches!(read, Read::Earlier) {
            self.previous.pop_back();
        } else if !matches!(read, Read::Refresh) {
            self.previous.clear()
        }
        // Also when the next page replaces a full window. An explicit
        // heading with no post form must still turn posting off.
        if matches!(
            read,
            Read::Next | Read::Sort(_) | Read::Earlier | Read::Refresh
        ) && let Some(old) = &self.page
        {
            page.newest = old.newest;
            if !page.has_header
                && page
                    .actor
                    .as_ref()
                    .zip(old.actor.as_ref())
                    .is_some_and(|(a, b)| a.scope() == b.scope())
            {
                page.forms = old.forms.clone();
                page.paused = old.paused;
            }
            if page.sorts.iter().all(Option::is_none) {
                page.sorts = old.sorts.clone();
            }
            if page.count.is_empty() {
                page.count.clone_from(&old.count)
            }
        }
        if let Read::Sort(newest) = read {
            page.newest = *newest;
        }
        self.start = at;
        if matches!(read, Read::Refresh | Read::Sort(_))
            && let Some(old) = &self.page
            && page.actor.as_ref().map(|a| a.scope()) == old.actor.as_ref().map(|a| a.scope())
        {
            // Expansion is a display choice. Only acknowledged posts that
            // haven't appeared in the feed yet can outlive a refresh.
            let mut ids: HashSet<_> = page.rows.iter().map(|r| r.id.clone()).collect();
            let mut bytes = page.rows.iter().map(Comment::bytes).sum::<usize>();
            self.posted.retain(|id| !ids.contains(id));
            let mut added = 0;
            for r in &old.rows {
                if !self.posted.contains(&r.id)
                    || r.parent.as_ref().is_some_and(|id| !ids.contains(id))
                    || page.rows.len() == 500
                    || bytes + r.bytes() > 4 * 1024 * 1024
                {
                    continue;
                }
                bytes += r.bytes();
                ids.insert(r.id.clone());
                if r.parent.is_none() {
                    page.rows.insert(added, r.clone());
                    added += 1;
                } else {
                    page.rows.push(r.clone());
                }
            }
            self.expanded.retain(|id| ids.contains(id));
            self.long.retain(|id| ids.contains(id));
            self.posted.retain(|id| ids.contains(id));
        } else {
            self.expanded.clear();
            self.long.clear();
            self.posted.clear();
        }
        self.open = None;
        self.page = Some(page);
        Ok(Rows::Replaced)
    }
}

pub(crate) fn visible(s: &State) -> bool {
    tab(s) == Tab::Comments && !s.hidden && there(s)
}

impl Discussion {
    fn cancel_read(&mut self) {
        if self.pending.take().is_some() {
            // A result already posted to the window can still arrive after abort.
            self.generation = self.generation.wrapping_add(1);
            if let Some(t) = self.thread.as_mut() {
                t.reading = None;
                t.pictures.cancel();
            }
        }
    }
    fn cancel(&mut self) {
        self.active = false;
        self.compose.cancel();
        self.cancel_read();
        if let Some(t) = self.thread.as_mut() {
            t.pictures = Default::default();
            if let Source::Live(api) | Source::SignedOut(api) = &*t.source {
                api.release_comments();
            }
        }
    }
    fn reset(&mut self) {
        self.cancel();
        self.generation = self.generation.wrapping_add(1);
        self.thread = None;
    }
}

pub(super) fn account(s: &mut State, event: &UiEvent) {
    // A reconnect can pick up a different login without an AskIdentity event.
    let clear_drafts = match event {
        UiEvent::AskIdentity | UiEvent::Account { signed_in: false } => true,
        UiEvent::Account { signed_in: true } => {
            matches!(&*s.source(), Source::Live(api) if Some(api.session_number()) != s.queue.login)
        }
        _ => false,
    };
    let d = &mut s.queue.comments;
    if clear_drafts {
        d.compose.clear();
    }
    if matches!(event, UiEvent::Unreachable) {
        d.cancel();
        if let Some(t) = d.thread.as_mut() {
            t.failed = Some((Read::First, Failure::Offline))
        }
    } else {
        d.reset();
    }
}

pub(super) fn sync(s: &mut State) {
    if !visible(s) {
        if s.queue.comments.active {
            s.queue.comments.cancel();
        }
        return;
    }
    let Some(target) = target(s) else {
        if s.queue.comments.thread.is_some() {
            s.queue.comments.reset()
        }
        return;
    };
    if s.rooms
        .view
        .as_ref()
        .is_some_and(|v| v.sitting_out.is_some())
    {
        s.queue.comments.reset();
        return;
    }
    let source = s.source();
    let d = &mut s.queue.comments;
    if let Some(t) = &d.thread
        && t.target == target
        && (Arc::ptr_eq(&source, &t.source) || matches!(&*source, Source::Unreachable))
        && (t.page.is_some() || t.failed.is_some() || d.pending.is_some())
    {
        d.active = true;
        return;
    }
    d.reset();
    d.active = true;
    d.thread = Some(Box::new(Thread::new(target, source)));
    request(s, Read::First);
}

fn current(s: &State, generation: u64) -> bool {
    let d = &s.queue.comments;
    visible(s)
        && d.generation == generation
        && d.thread.as_ref().is_some_and(|t| {
            Some(&t.target) == target(s).as_ref()
                && Arc::ptr_eq(&t.source, &s.source())
                && crate::menus::current(s, &t.source)
        })
}

fn request(s: &mut State, read: Read) {
    let generation = s.queue.comments.generation;
    if matches!(&*s.source(), Source::Unreachable) {
        if let Some(t) = s.queue.comments.thread.as_mut() {
            t.failed = Some((read, Failure::Offline))
        }
        return;
    }
    if !current(s, generation) {
        return;
    }
    let post = s.post();
    let d = &mut s.queue.comments;
    let Some(t) = d.thread.as_mut() else { return };
    if matches!((&t.reading, &read), (Some(Read::Sort(a)), Read::Sort(b)) if a != b)
        || matches!((&t.reading, &read), (Some(Read::Replies(a)), Read::Replies(b)) if a == b && !t.expanded.contains(a))
    {
        d.cancel_read();
        return;
    }
    if d.pending.is_some() || d.compose.busy() {
        return;
    }
    if d.cooldown.is_some_and(|at| at > Instant::now()) {
        t.failed = Some((read, Failure::Wait(0)));
        return;
    }
    let Some(cursor) = t.cursor(&read) else {
        return;
    };
    let parent = match &read {
        Read::Replies(id) => Some(id.clone()),
        Read::Check(id) => t
            .row(id)
            .and_then(|r| r.forms.location())
            .and_then(|(_, parent)| parent),
        _ => None,
    };
    let source = t.source.clone();
    let video = t.target.0.0.clone();
    t.failed = None;
    t.reading = Some(read.clone());
    d.pending = Some(Pending(task::boxed_on(&s.transport.runtime, async move {
        let result = source
            .comments(&video, cursor.as_ref(), parent.as_deref())
            .await;
        post.send(move |s| {
            if !current(s, generation) {
                return;
            }
            let d = &mut s.queue.comments;
            d.pending = None;
            let Some(t) = d.thread.as_mut() else { return };
            t.reading = None;
            match result.and_then(|page| t.accept(&read, cursor, page)) {
                // Appending comments or replies keeps the old rows. Remounting
                // them loses keyboard focus and any open delete prompt.
                Ok(Rows::Extended) => {}
                Ok(Rows::Replaced) => {
                    t.pictures.cancel();
                    d.generation = d.generation.wrapping_add(1);
                }
                Err(reason) => {
                    if let Failure::Wait(seconds) = reason {
                        d.cooldown = Instant::now().checked_add(Duration::from_secs(seconds));
                    }
                    if matches!(
                        reason,
                        Failure::Unverified
                            | Failure::Restricted
                            | Failure::Disabled
                            | Failure::Unavailable
                    ) && !matches!(read, Read::Replies(_))
                    {
                        t.page = None;
                    }
                    t.failed = Some((read, reason));
                }
            }
        });
    })));
}

#[cfg(feature = "probe")]
pub(crate) fn preview(s: &mut State) {
    super::select(s, Tab::Comments)
}
#[cfg(feature = "probe")]
pub(crate) fn without_channel(s: &mut State) {
    if let Some(page) = s
        .queue
        .comments
        .thread
        .as_mut()
        .and_then(|t| t.page.as_mut())
    {
        page.actor = None;
        page.no_channel = true;
    }
}

#[cfg(feature = "probe")]
pub(crate) fn ready(s: &State) -> bool {
    s.queue
        .comments
        .thread
        .as_ref()
        .is_some_and(|t| t.page.is_some())
}

#[cfg(all(test, feature = "probe"))]
mod tests;
