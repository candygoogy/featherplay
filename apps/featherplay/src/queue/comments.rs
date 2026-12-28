//! One discussion, requested only while the listener can see it.
pub(crate) mod compose;
mod pictures;
mod view;
use super::{State, Tab, tab, there};
use featherplay_controller::{catalog::Source, controller::UiEvent, task};
use featherplay_core::{model::TrackId, queue::EntryId};
use featherplay_ytm::comments::{Comment, Cursor, Failure, Page};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;
pub(super) use view::view;

#[derive(Clone, PartialEq, Eq)]
struct Target(TrackId, Option<EntryId>);
fn target(s: &State) -> Option<Target> {
    let p = s.player.as_ref()?;
    Some(Target(p.current.as_ref()?.id.clone(), p.queue.current))
}

#[derive(Clone)]
enum Read {
    First,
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
    long: HashSet<String>,
    menu: Option<String>,
    open: Option<String>,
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
            long: HashSet::new(),
            menu: None,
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
            Read::Earlier => self.previous.back()?.clone(),
            Read::Sort(newest) => Some(self.page.as_ref()?.sorts[usize::from(*newest)].clone()?),
            Read::Next => Some(self.page.as_ref()?.more.clone()?),
            Read::Replies(id) => Some(self.row(id)?.more.clone()?),
        })
    }

    fn accept(&mut self, read: &Read, at: Option<Cursor>, mut page: Page) -> Result<Rows, Failure> {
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
        // Continuations can omit the heading, even when going back a page.
        if matches!(read, Read::Sort(_) | Read::Earlier)
            && let Some(old) = &self.page
        {
            page.newest = old.newest;
            if page.sorts.iter().all(Option::is_none) {
                if page
                    .actor
                    .as_ref()
                    .zip(old.actor.as_ref())
                    .is_some_and(|(a, b)| a.scope() == b.scope())
                {
                    page.forms = old.forms.clone();
                }
                page.sorts = old.sorts.clone();
            }
            if page.count.is_empty() {
                page.count.clone_from(&old.count)
            }
        }
        if let Read::Sort(newest) = read {
            page.newest = *newest;
        }
        if append {
            let old = self.page.as_mut().ok_or(Failure::Invalid)?;
            if page.actor.as_ref().map(|a| &a.id) != old.actor.as_ref().map(|a| &a.id) {
                return Err(Failure::Unverified);
            }
            page.rows.retain(|r| !old.rows.iter().any(|o| o.id == r.id));
            if page.rows.is_empty() && !empty_end {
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
                old.rows.extend(page.rows);
                return Ok(Rows::Extended);
            }
            if self.previous.len() == 32 {
                self.previous.pop_front();
            }
            self.previous.push_back(self.start.take());
            page.sorts = old.sorts.clone();
            page.newest = old.newest;
            page.count.clone_from(&old.count);
        } else if matches!(read, Read::Earlier) {
            self.previous.pop_back();
        } else {
            self.previous.clear()
        }
        self.start = at;
        self.expanded.clear();
        self.long.clear();
        self.menu = None;
        self.open = None;
        self.page = Some(page);
        Ok(Rows::Replaced)
    }
}

fn visible(s: &State) -> bool {
    tab(s) == Tab::Comments && !s.hidden && there(s)
}

impl Discussion {
    fn cancel(&mut self) {
        self.active = false;
        self.compose.cancel();
        if self.pending.take().is_some() {
            self.generation = self.generation.wrapping_add(1);
            if let Some(t) = self.thread.as_mut() {
                t.reading = None
            }
        }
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
    let d = &mut s.queue.comments;
    if matches!(
        event,
        UiEvent::Account { signed_in: false } | UiEvent::Identity(_) | UiEvent::AskIdentity
    ) {
        d.compose = Default::default();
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
    if d.pending.is_some() || d.compose.busy() {
        return;
    }
    let Some(t) = d.thread.as_mut() else { return };
    if d.cooldown.is_some_and(|at| at > Instant::now()) {
        t.failed = Some((read, Failure::Wait(0)));
        return;
    }
    let Some(cursor) = t.cursor(&read) else {
        return;
    };
    let source = t.source.clone();
    let video = t.target.0.0.clone();
    t.failed = None;
    t.reading = Some(read.clone());
    d.pending = Some(Pending(task::boxed_on(&s.transport.runtime, async move {
        let parent = if let Read::Replies(id) = &read {
            Some(id.as_str())
        } else {
            None
        };
        let result = source.comments(&video, cursor.as_ref(), parent).await;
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
                    // A delete prompt opened during this read belongs to
                    // the old rows. The new page may not even contain it.
                    d.compose.delete = None;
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
                        d.compose.delete = None;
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
