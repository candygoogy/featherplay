//! One controller import at a time. Stop is a request, so removal must
//! wait for Done or Failed, including after a ListenBrainz disconnect.
use featherplay_controller::controller::{
    AccountEvent, Action, ListenBrainzStatus, PastListens, UiEvent,
};
#[cfg(not(feature = "probe"))]
use featherplay_controller::{
    controller::{AccountAction, Change},
    stats, task,
};
use featherplay_core::{tr, trn};
use rune::{El, col, el};

use super::{count, date, enter, reset};
use crate::messages::Message;
use crate::ui::{body, button, muted};
use crate::{Page, State};

#[derive(Default)]
pub(super) struct Past {
    connection: Option<ListenBrainzStatus>,
    revision: u64,
    saved: Option<(u32, Option<i64>)>,
    import: Option<Progress>,
    failed: bool,
    pub(super) removing: bool,
}

#[derive(Default)]
struct Progress {
    counts: Option<(u32, Option<u32>)>,
    stopping: bool,
}

impl Past {
    /// Only a terminal event releases the import lock. Late progress cannot
    /// restart a stopped job or replace an earlier failure.
    fn finished(&mut self, news: &PastListens) -> bool {
        let Some(job) = &mut self.import else {
            return false;
        };
        match *news {
            PastListens::Going(n, total) => {
                if !job.stopping {
                    job.counts = Some((n, total));
                }
                false
            }
            PastListens::Done(_) | PastListens::Failed => {
                self.failed = !job.stopping && matches!(news, PastListens::Failed);
                self.import = None;
                true
            }
        }
    }

    fn can_start(&self) -> bool {
        !cfg!(feature = "probe")
            && self.connection == Some(ListenBrainzStatus::SignedIn)
            && self.import.is_none()
            && !self.removing
            && matches!(self.saved, Some((0, _)))
    }

    fn line(&self) -> String {
        if let Some(job) = &self.import {
            if job.stopping {
                return tr!("Stopping…").into();
            }
            return match job.counts {
                None => tr!("Asking ListenBrainz…").into(),
                Some((n, Some(total))) => tr!("Bringing in… {} of {}", count(n), count(total)),
                Some((n, None)) => tr!("Bringing in… {}", count(n)),
            };
        }
        match self.saved {
            Some((n, Some(last))) if n > 0 => trn!(
                "{} listen brought in, the latest from {}."
                    | "{} listens brought in, the latest from {}." % n,
                count(n),
                date(last.div_euclid(86_400))
            ),
            None => tr!("Loading").into(),
            _ if self.connection == Some(ListenBrainzStatus::SignedIn) => {
                tr!("Bring in your ListenBrainz listens from before featherplay.").into()
            }
            _ => tr!(
                "Connect ListenBrainz in Settings > Scrobbling to bring in your earlier listens."
            )
            .into(),
        }
    }
}

/// The controller checks both scrobblers in response to LastfmStatus.
/// The user may visit an empty Stats page before opening Scrobbling.
#[cfg(not(feature = "probe"))]
pub(super) fn check_connection(s: &mut State) {
    if s.stats.past.connection.is_none() {
        s.send(Action::Account(AccountAction::LastfmStatus));
    }
}

/// Also builds the index used by song menus and artist and album pages.
pub(crate) fn warm(s: &mut State) {
    if !s.settings.keep_listening_stats || s.stats.past.removing || s.stats.past.import.is_some() {
        return;
    }
    #[cfg(feature = "probe")]
    {
        s.stats.past.saved = Some((0, None));
    }
    #[cfg(not(feature = "probe"))]
    {
        let past = &mut s.stats.past;
        past.revision = past.revision.wrapping_add(1);
        let revision = past.revision;
        let post = s.post();
        task::blocking_detached(&s.transport.runtime, move || {
            let saved = stats::brought_in(&super::directory());
            post.send(move |s: &mut State| {
                if s.stats.past.revision == revision && s.settings.keep_listening_stats {
                    s.stats.past.saved = Some(saved);
                }
            });
        });
    }
}

fn refresh(s: &mut State) {
    s.stats.past.saved = None;
    warm(s);
    if s.library() == Page::Stats && s.settings.keep_listening_stats {
        enter(s);
    }
}

pub(crate) fn event(s: &mut State, event: &UiEvent) {
    let past = &mut s.stats.past;
    match event {
        UiEvent::AccountNotice(AccountEvent::ListenBrainz(status, _)) => {
            past.connection = Some(*status);
            if *status != ListenBrainzStatus::SignedIn {
                stop(s);
            }
        }
        // Stop and failure can both leave a useful partial import.
        UiEvent::PastListens(news) if past.finished(news) => refresh(s),
        UiEvent::StatsCleared { from_settings, ok } => {
            if *from_settings {
                past.removing = false;
            }
            if *ok {
                s.stats.ask = Default::default();
                #[cfg(feature = "probe")]
                {
                    s.stats.cleared = true;
                }
                reset(s);
                if *from_settings {
                    s.tell(Message::new(tr!("Listening stats cleared")).done());
                }
            } else {
                s.notice(tr!(
                    "Some listening stats couldn't be cleared. Another program may be using them."
                ));
            }
            refresh(s);
        }
        _ => {}
    }
}

fn start(s: &mut State) {
    if s.settings.keep_listening_stats
        && s.stats.past.can_start()
        && s.send(Action::PastListens(true))
    {
        let past = &mut s.stats.past;
        past.revision = past.revision.wrapping_add(1);
        past.failed = false;
        past.import = Some(Progress::default());
    }
}

fn stop(s: &mut State) {
    if let Some(job) = &mut s.stats.past.import
        && !job.stopping
    {
        job.stopping = true;
        s.send(Action::PastListens(false));
    }
}

pub(crate) fn toggle(s: &mut State) {
    let on = !s.settings.keep_listening_stats;
    #[cfg(not(feature = "probe"))]
    if !s.send(Action::Account(AccountAction::Set(
        Change::KeepListeningStats(on),
    ))) {
        return;
    }
    s.settings.keep_listening_stats = on;
    recording_changed(s);
}

pub(crate) fn recording_changed(s: &mut State) {
    reset(s);
    if s.settings.keep_listening_stats {
        warm(s);
    } else {
        stop(s);
        s.stats.past.saved = None;
        s.stats.past.failed = false;
    }
}

fn removing(s: &mut State) {
    let past = &mut s.stats.past;
    past.removing = true;
    past.revision = past.revision.wrapping_add(1);
    past.failed = false;
    reset(s);
}

fn remove_imported(s: &mut State) {
    if s.page != Page::Settings || busy(s) || !matches!(s.stats.past.saved, Some((1.., _))) {
        return;
    }
    removing(s);
    #[cfg(feature = "probe")]
    removed(s, true);
    #[cfg(not(feature = "probe"))]
    {
        let post = s.post();
        // Queue the clear behind any plays already waiting to be written.
        task::blocking_detached(&s.transport.runtime, move || {
            task::write_in_order(move || {
                let dir = super::directory();
                let result = stats::remove(&dir, Some(&|r| r.src.is_some()));
                post.send(move |s: &mut State| removed(s, result.is_ok()));
            });
        });
    }
}

fn removed(s: &mut State, ok: bool) {
    s.stats.past.removing = false;
    if !ok {
        s.notice(tr!("The listens couldn't be taken out"));
    }
    refresh(s);
}

/// For a page without any plays yet.
pub(super) fn past_controls(s: &State) -> El {
    let t = &s.theme;
    let past = &s.stats.past;
    let mut group = col().gap(6.);
    if past.import.is_some() {
        group = group.child(muted(t, &past.line()).max_lines(0).wrap_anywhere());
    }
    if past.failed {
        group = group.child(
            body(
                t,
                tr!("The listens couldn't be brought in. Try again later."),
            )
            .max_lines(0)
            .wrap_anywhere(),
        );
    }
    if let Some(job) = &past.import {
        if let Some((n, Some(total))) = job.counts
            && total > 0
        {
            let fraction = (n as f32 / total as f32).min(1.);
            group = group.child(
                el().max_w(300.)
                    .h(3.)
                    .fill(t.border)
                    .role("progressbar")
                    .label(format!("{:.0}%", fraction * 100.))
                    .child(el().w_frac(fraction).h(3.).fill(t.accent)),
            );
        }
        if !job.stopping {
            group = group.child(
                button(t, "stats-stop", tr!("Stop"), false)
                    .self_start()
                    .on_press(|s: &mut State| stop(s)),
            );
        }
    } else if past.can_start() {
        let label = tr!("Bring in past listens from ListenBrainz");
        group = group.child(
            button(t, "stats-import", label, false)
                .self_start()
                .max_w_frac(1.)
                .on_press(|s: &mut State| start(s)),
        );
    }
    group
}

/// The key of a button, its name and what it does.
type Act = (&'static str, &'static str, fn(&mut State));

/// Past listens in Settings: how it stands, and the one thing to do about it.
pub(crate) struct PastRow {
    pub line: String,
    pub failed: bool,
    /// How much of an import is done.
    pub share: Option<f32>,
    pub act: Option<Act>,
}

pub(crate) fn past(s: &State) -> PastRow {
    let past = &s.stats.past;
    let share = past.import.as_ref().and_then(|job| match job.counts {
        Some((n, Some(total))) if total > 0 => Some(n as f32 / total as f32),
        _ => None,
    });
    let act: Option<Act> = match &past.import {
        Some(job) => (!job.stopping).then_some(("stats-stop", tr!("Stop"), stop)),
        None if past.can_start() => Some(("stats-import", tr!("Bring in"), start)),
        None if !past.removing && matches!(past.saved, Some((1.., _))) => {
            Some(("stats-remove", tr!("Take them out"), remove_imported))
        }
        None => None,
    };
    PastRow {
        line: past.line(),
        failed: past.failed,
        share,
        act,
    }
}

/// Nothing can be cleared while listens come in or go.
pub(crate) fn busy(s: &State) -> bool {
    s.stats.past.removing || s.stats.past.import.is_some()
}

pub(crate) fn clear(s: &mut State) {
    if s.page == Page::Settings && !busy(s) && s.send(Action::ClearStats) {
        removing(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_keeps_the_import_locked_until_the_controller_finishes() {
        let mut past = Past {
            import: Some(Progress {
                stopping: true,
                counts: None,
            }),
            ..Past::default()
        };
        let progress = PastListens::Going(20, Some(40));
        assert!(!past.finished(&progress));
        assert!(
            past.import
                .as_ref()
                .is_some_and(|job| job.stopping && job.counts.is_none())
        );
        assert!(past.finished(&PastListens::Done(20)));
        assert!(!past.finished(&progress));
        assert!(!past.finished(&PastListens::Failed));
        assert!(past.import.is_none());
        assert!(!past.failed);
    }
}
