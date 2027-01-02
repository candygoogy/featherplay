use std::time::Duration;

use featherplay_controller::controller::UiEvent;
use featherplay_controller::task;
use featherplay_ytm::ApiError;
use tokio::task::JoinHandle;

use super::{Detail, Page, Source, State, Tab};
use crate::home;

const PAUSES: [u64; 3] = [5, 15, 45];

/// One visible request owns both the deadline and the network subscription.
pub(crate) struct Recovery {
    page: Page,
    generation: u64,
    attempts: usize,
    wait: Option<JoinHandle<()>>,
    ready: bool,
    hidden: bool,
}

impl Drop for Recovery {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Recovery {
    fn cancel(&mut self) {
        if let Some(task) = self.wait.take() {
            task.abort();
        }
    }
}

/// Keep the attempt count while the retry is in flight, then check its own reply.
fn read(s: &State) -> Option<(u64, bool)> {
    let b = &s.browse;
    match s.page {
        Page::Home | Page::Explore => return s.home.recoverable(s.page),
        Page::Search if b.content.videos.is_none() => {}
        Page::List
            if !matches!(b.detail, Some(Detail::Episode(..))) && b.content.show_retry.is_none() => {
        }
        Page::Library => {}
        _ => return None,
    }
    let lost = if b.content.all {
        b.content.groups.iter().any(|g| g.fill.unanswered())
    } else {
        b.error.as_ref().is_some_and(ApiError::unanswered)
    };
    if !(lost || b.loading() && b.tried.is_some()) {
        return None;
    }
    let pending = b.content.all && (b.web.pending(Tab::Playlists) || b.web.pending(Tab::Podcasts));
    Some((b.generation, b.loading() || pending))
}

/// One more failed try to connect changes nothing on the page. At the start no page was
/// asked for yet, and this answer opens the first.
pub(crate) fn still_lost(s: &State, event: &UiEvent) -> bool {
    matches!(event, UiEvent::Unreachable)
        && matches!(&*s.source(), Source::Unreachable)
        && s.browse.generation != 0
}

/// Whether this is about the connection and not about who is signed in. The pages that were
/// open come back only if the login is still the same one.
pub(crate) fn connection(s: &State, event: &UiEvent) -> bool {
    let connection = match event {
        UiEvent::Unreachable => true,
        UiEvent::Account { signed_in } => *signed_in && matches!(&*s.source(), Source::Unreachable),
        _ => false,
    };
    connection && !crate::account::pending(s)
}

/// A successful catalogue read can bring the next attempt forward only once.
pub(crate) fn online(s: &mut State) {
    if let Some(r) = &mut s.page_retry
        && r.wait.is_some()
    {
        r.ready = true;
    }
}

pub(crate) fn poll(s: &mut State) -> bool {
    let Some((generation, loading)) = read(s) else {
        s.page_retry = None;
        return false;
    };
    let page = s.page;
    let previous = s
        .page_retry
        .take()
        .filter(|r| (r.page, r.generation) == (page, generation));
    if loading {
        s.page_retry = previous;
        return false;
    }
    let mut r = previous.unwrap_or_else(|| {
        Box::new(Recovery {
            page,
            generation,
            attempts: 0,
            wait: None,
            ready: false,
            hidden: false,
        })
    });
    if s.hidden || s.desktop.hidden {
        r.cancel();
        r.hidden = true;
        s.page_retry = Some(r);
        return false;
    }
    if r.hidden {
        r.hidden = false;
        r.ready = true;
        r.attempts = PAUSES.len() - 1;
    }
    if !r.ready {
        if r.wait.is_none()
            && let Some(&delay) = PAUSES.get(r.attempts)
        {
            r.wait = Some(wait(s, page, generation, delay));
        }
        s.page_retry = Some(r);
        return false;
    }
    let source = s.source();
    if matches!(&*source, Source::Unreachable) || !crate::menus::current(s, &source) {
        return false;
    }
    r.cancel();
    r.attempts += 1;
    r.ready = false;
    if matches!(page, Page::Home | Page::Explore) {
        home::retry(s);
    } else {
        // Keep the shared website result alive. Only the Music request went unanswered.
        let _grid = s.browse.web.fallback.take();
        if s.browse.content.all {
            let tried = s.browse.error.take();
            super::start(s, Page::Library, true);
            s.browse.error = tried.clone().filter(|e| !e.unanswered());
            s.browse.tried = tried;
        } else {
            super::view::retry(s);
        }
    }
    if let Some((generation, true)) = read(s) {
        r.generation = generation;
        s.page_retry = Some(r);
    }
    true
}

fn wait(s: &State, page: Page, generation: u64, delay: u64) -> JoinHandle<()> {
    let post = s.post();
    task::boxed_on(&s.transport.runtime, async move {
        tokio::select! {
            Ok(()) = featherplay_platform::network::reconnected() => {}
            _ = tokio::time::sleep(Duration::from_secs(delay)) => {}
        }
        post.send(move |s| {
            if s.page_retry
                .as_ref()
                .is_some_and(|r| (r.page, r.generation) == (page, generation))
            {
                online(s);
            }
        });
    })
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::{UiEvent, online, poll};
    use crate::browse::{
        ApiError, Fill, Page, SearchFilter, State, Tab, Update, receive, tests::unread,
    };
    use crate::{home, probe};
    use featherplay_controller::catalog::Source;
    use featherplay_controller::fixtures::{FixtureSet, Fixtures};
    use std::sync::Arc;

    fn lost() -> ApiError {
        ApiError::Network("error sending request for url".into())
    }

    fn failed(error: ApiError) -> State {
        let mut s = probe::start("still-search", true).unwrap();
        unread(&mut s);
        let (generation, source) = (s.browse.generation, s.source());
        receive(&mut s, generation, source, Update::End(Err(error)));
        assert!(s.browse.error.is_some());
        assert!(!poll(&mut s));
        s
    }

    #[test]
    fn a_successful_read_recovers_the_visible_search_without_a_click() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut rt = probe::reduced(failed(lost()), (1100., 760.));
        rt.update(|_, tx| tx.focus("browse-retry", true));
        rt.frame(0.);
        let before = rt.presented("browse-retry").unwrap().0;
        let reply = rt
            .state
            .hold_reply(|s| crate::home::enter(s, Page::Explore, None));
        rt.state.post().send(reply);
        rt.frame(0.);
        assert!(rt.state.browse.loading(), "search stayed on Try again");
        assert_eq!(rt.presented_focus_key(), Some("browse-retry"));
        assert_eq!(rt.presented("browse-retry").unwrap().0, before);
        crate::browse::tests::wait_for(&mut rt, "search", |rt| !rt.state.browse.loading());
        assert!(rt.state.browse.error.is_none());
        assert!(!rt.state.browse.content.groups.is_empty());
    }

    #[test]
    fn the_visible_page_reuses_its_own_request() {
        for page in ["home", "explore", "playlist", "album", "artist", "podcast"] {
            let mut s = probe::start(page, true).unwrap();
            let home = matches!(s.page, Page::Home | Page::Explore);
            if home {
                probe::wait(&mut s, crate::home::perf_ready).unwrap();
                crate::home::preview(&mut s, "offline").unwrap();
            } else {
                crate::browse::preview(&mut s, "offline").unwrap();
            }
            assert!(!poll(&mut s));
            online(&mut s);
            assert!(poll(&mut s), "{page} stayed offline");
            if home {
                probe::wait(&mut s, crate::home::perf_ready).unwrap();
                assert!(!s.home.shelves().is_empty(), "{page}");
            } else {
                probe::wait(&mut s, crate::browse::perf_ready).unwrap();
                assert!(!s.browse.content.groups.is_empty(), "{page}");
            }
        }
    }

    #[test]
    fn a_start_without_a_connection_opens_home() {
        let mut s = probe::start("still-home", true).unwrap();
        s.transport.catalog.set(Source::Unreachable);
        s.event(UiEvent::Unreachable);
        *s.browse = Default::default();
        crate::home::reset(&mut s);
        s.event(UiEvent::Unreachable);
        let said = probe::wait(&mut s, crate::home::perf_ready).unwrap_err();
        assert!(said.contains("failed to load"), "{said}");
    }

    #[test]
    fn a_search_outlives_the_loss_and_the_return_of_the_connection() {
        let mut s = failed(lost());
        let asked = s.browse.search.clone();
        let found = s.source();
        s.transport.catalog.set(Source::Unreachable);
        s.event(UiEvent::Unreachable);
        assert!(s.page == Page::Search && s.browse.search == asked, "lost");
        s.navigate(Page::Library);
        s.back();
        let generation = s.browse.generation;
        s.event(UiEvent::Unreachable);
        assert!(
            s.page == Page::Search && s.browse.search == asked,
            "tried again"
        );
        assert_eq!(s.browse.generation, generation, "asked for it twice");
        s.forward();
        assert!(
            s.page == Page::Library,
            "the way through the pages was cleared"
        );
        s.back();
        let Source::Fixtures(set) = &*found else {
            unreachable!()
        };
        s.transport.catalog.set(Source::Fixtures(set.clone()));
        s.event(UiEvent::Account { signed_in: true });
        assert!(s.page == Page::Search && s.browse.search == asked, "back");
        probe::wait(&mut s, crate::browse::perf_ready).unwrap();
        s.transport.catalog.set(Source::Unreachable);
        s.event(UiEvent::Unreachable);
        let other = Fixtures::load_set(FixtureSet::Demo).unwrap();
        s.transport.catalog.set(Source::Fixtures(Arc::new(other)));
        s.event(UiEvent::Account { signed_in: true });
        assert!(
            s.page == Page::Home && s.browse.search.is_none() && !s.can_back(),
            "another login got the search"
        );
    }

    #[test]
    fn up_next_stays_open_over_the_page_through_a_lost_connection() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let s = probe::start("still-queue", true).unwrap();
        let source = s.transport.catalog.source();
        let mut rt = probe::reduced(s, (480., 600.));
        rt.update(|s, _| {
            if !s.queue_visible() {
                s.toggle_queue();
            }
        });
        for (next, event) in [
            (Source::Unreachable, UiEvent::Unreachable),
            (source, UiEvent::Account { signed_in: true }),
        ] {
            rt.step_headless(0.1);
            assert!(rt.state.queue_sheet_open());
            rt.update(|s, _| {
                s.transport.catalog.set(next);
                s.event(event);
            });
            assert!(rt.state.queue_visible(), "Up next closed");
        }
    }

    #[test]
    fn every_page_and_the_way_back_outlive_a_lost_connection() {
        let search = |s: &mut State| {
            crate::browse::search_filtered(s, "music".into(), SearchFilter::Albums);
        };
        type Go = fn(&mut State);
        let pages: [(Page, Go); 5] = [
            (Page::Library, |s| {
                crate::browse::library(s);
                crate::browse::select_library(s, Tab::Albums);
            }),
            (Page::Explore, |s| {
                s.navigate(Page::Explore);
                home::enter(s, Page::Explore, Some(home::Tab::Charts));
            }),
            (Page::History, |s| s.navigate(Page::History)),
            (Page::Stats, |s| s.navigate(Page::Stats)),
            (Page::NowPlaying, |s| s.navigate(Page::NowPlaying)),
        ];
        for (page, go) in pages {
            let mut s = probe::start("still-home", true).unwrap();
            s.event(UiEvent::Account { signed_in: true });
            let source = s.transport.catalog.source();
            search(&mut s);
            go(&mut s);
            let open = (s.browse.tab, s.home.tab.clone());
            for event in [UiEvent::Unreachable, UiEvent::Account { signed_in: true }] {
                let lost = matches!(event, UiEvent::Unreachable);
                let next = if lost {
                    Source::Unreachable
                } else {
                    source.clone()
                };
                s.transport.catalog.set(next);
                s.event(event);
                assert!(s.page == page, "page {} closed", page as u8);
                assert!(
                    open == (s.browse.tab, s.home.tab.clone()),
                    "page {}",
                    page as u8
                );
            }
            s.back();
            let asked = s.browse.search.clone();
            assert!(
                s.page == Page::Search && asked == Some(("music".into(), SearchFilter::Albums)),
                "no way back from page {}",
                page as u8
            );
        }
    }

    #[test]
    fn repeated_network_notices_cannot_exhaust_more_than_three_tries() {
        let mut s = failed(lost());
        for _ in 0..3 {
            online(&mut s);
            online(&mut s);
            drop(s.hold_reply(|s| assert!(poll(s))));
            assert!(!poll(&mut s));
            let (generation, source) = (s.browse.generation, s.source());
            receive(&mut s, generation, source, Update::End(Err(lost())));
            assert!(!poll(&mut s));
        }
        online(&mut s);
        assert!(!poll(&mut s));
        assert!(s.browse.error.is_some());
        crate::browse::view::retry(&mut s);
        probe::wait(&mut s, crate::browse::perf_ready).unwrap();
    }

    #[test]
    fn only_a_read_without_an_answer_can_restart() {
        for error in [
            ApiError::AuthExpired,
            ApiError::SignInRequired,
            ApiError::ConsentRequired,
            ApiError::NotFound,
            ApiError::Parse("invalid".into()),
            ApiError::Network("API error code 429".into()),
            ApiError::Network("API error code 403".into()),
            ApiError::Network("API error code 503".into()),
            ApiError::Network("the stored session couldn't connect yet".into()),
            lost(),
        ] {
            let mut s = failed(error.clone());
            online(&mut s);
            assert_eq!(poll(&mut s), error.unanswered(), "{error}");
        }
    }

    #[test]
    fn a_queued_notice_cannot_follow_a_visit_or_login() {
        for change in ["leave", "hide", "account", "same"] {
            let mut s = failed(lost());
            online(&mut s);
            match change {
                "leave" => s.navigate(Page::Settings),
                "hide" => s.hidden = true,
                "account" => {
                    let other = Fixtures::load_set(FixtureSet::Demo).unwrap();
                    s.transport.catalog.set(Source::Fixtures(Arc::new(other)));
                }
                _ => {}
            }
            assert_eq!(poll(&mut s), change == "same", "{change}");
        }
    }

    #[test]
    fn a_refused_library_shelf_is_never_retried_with_an_unanswered_one() {
        for first in [1, 2] {
            let mut s = probe::start("still-library", true).unwrap();
            s.browse.task = Some(s.transport.runtime.spawn(std::future::pending()));
            let refused = ApiError::Network("API error code 429".into());
            let failure = |i| if i == 1 { lost() } else { refused.clone() };
            for update in [
                Update::ShelfFailed(first, failure(first)),
                Update::ShelfFailed(3 - first, failure(3 - first)),
                Update::End(Err(failure(first))),
            ] {
                let (generation, source) = (s.browse.generation, s.source());
                receive(&mut s, generation, source, update);
            }
            assert!(!poll(&mut s));
            online(&mut s);
            assert!(poll(&mut s), "first failed shelf {first}");
            probe::wait(&mut s, |s| Ok(!s.browse.loading())).unwrap();
            let groups = &s.browse.content.groups;
            assert_eq!(groups[1].fill, Fill::Ready);
            assert!(groups[2].fill.broken(), "retried the refused shelf");
        }
    }
}
