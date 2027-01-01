//! The play record belongs to this PC. Catalog actions still belong to the
//! source that supplied the page, even if an old row survives an account switch.
mod charts;
mod format;
mod page;
mod settings;
mod tops;

use std::{sync::Arc, time::Duration};

use featherplay_controller::catalog::Source;
use featherplay_controller::stats::{self, Ask, CountOf, Now, View};
use featherplay_controller::task;
use featherplay_core::{tr, trn};

use crate::{Page, State};
use format::plays;

pub(crate) use format::{count, date};
pub(crate) use page::view;
pub(crate) use settings::{busy, clear, event, past, recording_changed, toggle, warm};
pub(crate) use tops::{activate, top_song};

#[derive(Default)]
pub(crate) struct Stats {
    ask: Ask,
    generation: u64,
    data: Option<View>,
    origin: Option<Arc<Source>>,
    photos: tops::Photos,
    loading: bool,
    expanded: bool,
    past: settings::Past,
    #[cfg(feature = "probe")]
    cleared: bool,
    #[cfg(all(test, feature = "probe"))]
    hold: Option<std::sync::mpsc::Receiver<()>>,
}

#[derive(Clone, Copy)]
pub(crate) struct Position {
    ask: Ask,
    expanded: bool,
}

impl Stats {
    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn hold_count(&mut self, loading: bool) {
        self.invalidate();
        self.loading = loading;
    }

    pub(crate) fn position(&self) -> Position {
        Position {
            ask: self.ask,
            expanded: self.expanded,
        }
    }

    pub(crate) fn waiting(&self) -> bool {
        self.data.is_none() && (self.loading || self.past.removing)
    }

    /// The figures on screen are those last asked for.
    pub(crate) fn counted(&self) -> bool {
        self.data.as_ref().is_some_and(|v| v.ask == self.ask)
    }

    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.data = None;
        self.origin = None;
        self.photos.cancel();
        self.loading = false;
        self.expanded = false;
    }
}

pub(crate) fn reset(s: &mut State) {
    // ListenBrainz is independent of the music account. Keep its connection
    // and the single in-flight job, including the lock against concurrent clear.
    s.stats.invalidate();
    s.stats.photos = tops::Photos::default();
}

#[cfg(not(feature = "probe"))]
fn directory() -> std::path::PathBuf {
    featherplay_store::stats::dir(&featherplay_store::Paths::resolve())
}

/// Count again and show the last figures until then.
pub(crate) fn uncovered(s: &mut State) {
    let (data, expanded) = (s.stats.data.take(), s.stats.expanded);
    // Once Loading has appeared, a second request must not bring the old rows back.
    let waiting = s.stats.loading && data.as_ref().is_some_and(|v| v.ask != s.stats.ask);
    enter(s);
    s.stats.loading &= data.is_none() || waiting;
    s.stats.data = data;
    s.stats.expanded = expanded;
}

pub(crate) fn open(s: &mut State, position: Option<Position>) {
    if let Some(position) = position {
        s.stats.ask = position.ask;
    }
    enter(s);
    s.stats.expanded = position.is_some_and(|p| p.expanded);
}

fn enter(s: &mut State) {
    s.stats.invalidate();
    if !s.settings.keep_listening_stats || s.stats.past.removing {
        return;
    }
    let generation = s.stats.generation;
    let ask = s.stats.ask;
    s.stats.loading = true;
    let source = s.source();
    #[cfg(feature = "probe")]
    let demo = (!s.stats.cleared).then(|| source.clone());
    s.stats.origin = Some(source);
    let post = s.post();
    #[cfg(all(test, feature = "probe"))]
    let hold = s.stats.hold.take();
    task::boxed_on(&s.transport.runtime, async move {
        let count = task::blocking(move || {
            // On the first morning of a month the demo has no plays in it yet, so the
            // tests count on an evening late in one.
            let now = if cfg!(all(test, feature = "probe")) {
                let day = featherplay_store::stats::days_from_civil(2026, 11, 25);
                Now((day * 24 + 20) * 3600)
            } else {
                Now::current()
            };
            #[cfg(feature = "probe")]
            {
                let tracks = match demo.as_deref() {
                    Some(Source::Fixtures(f)) => f.library_songs().unwrap_or_default(),
                    _ => Vec::new(),
                };
                #[cfg(test)]
                if let Some(hold) = hold {
                    let _ = hold.recv();
                }
                stats::view_of(&stats::demo(&tracks, now), ask, now)
            }
            #[cfg(not(feature = "probe"))]
            stats::view(&directory(), ask, now)
        });
        // A local count usually arrives in a few frames. Only a slow change
        // needs a loading state. Keep awaiting the same read in either case.
        tokio::pin!(count);
        let data = match tokio::time::timeout(Duration::from_millis(250), &mut count).await {
            Ok(data) => data,
            Err(_) => {
                post.send(move |s: &mut State| {
                    if s.stats.generation == generation
                        && s.stats.data.as_ref().is_some_and(|v| v.ask != ask)
                    {
                        s.stats.loading = true;
                    }
                });
                count.await
            }
        };
        post.send(move |s: &mut State| {
            if s.stats.generation != generation {
                return;
            }
            s.stats.loading = false;
            if s.library() == Page::Stats && s.settings.keep_listening_stats {
                // A fresh count can reorder the songs, even in the same period.
                // Retire presses and portrait requests for the old rows together.
                if let Some(shown) = &s.stats.data {
                    s.stats.generation = s.stats.generation.wrapping_add(1);
                    s.stats.photos.cancel();
                    s.stats.expanded &= shown.ask == ask;
                }
                s.stats.data = data.ok();
                #[cfg(not(feature = "probe"))]
                if s.stats.data.as_ref().is_some_and(|view| view.nothing) {
                    settings::check_connection(s);
                }
            }
        });
    });
}

fn origin(s: &State, generation: u64) -> Option<Arc<Source>> {
    let source = s.stats.origin.as_ref()?;
    (s.library() == Page::Stats
        && s.settings.keep_listening_stats
        && s.stats.generation == generation
        && s.stats.counted()
        && (!cfg!(feature = "probe") || matches!(source.as_ref(), Source::Fixtures(_)))
        && s.transport.catalog.accepts_write(source))
    .then(|| source.clone())
}

pub(crate) fn counts_line(s: &State, of: CountOf, key: &str) -> Option<String> {
    if cfg!(feature = "probe") || !s.settings.keep_listening_stats || s.stats.past.removing {
        return None;
    }
    // Never block a menu or header waiting for the cache or the disk.
    let seen = stats::counts_now(of, key)??;
    let first = date(seen.first.div_euclid(86_400));
    Some(match of {
        CountOf::Song => format!(
            "{} · {}",
            trn!(
                "Played {} time" | "Played {} times" % seen.plays,
                count(seen.plays)
            ),
            tr!("first on {}", first)
        ),
        _ => tr!("{} from you · first heard {}", plays(seen.plays), first),
    })
}
