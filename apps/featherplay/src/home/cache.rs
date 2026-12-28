//! Home's first shelves use the existing per-identity home.json format.
//! Only a live, persisted login has a known owner. Never persist page tokens.

use std::sync::Arc;
use std::time::SystemTime;

use featherplay_controller::{catalog::Source, task};
use featherplay_store::{LibraryCache, LibraryList};
use featherplay_ytm::{HomeItem, HomeShelf};
use serde::{Deserialize, Serialize};

use super::{Page, State, shortcuts};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct CachedFeed {
    saved: u64,
    pub(super) shelves: Vec<HomeShelf>,
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn recent(saved: u64, now: u64) -> bool {
    now.checked_sub(saved).is_some_and(|age| age < 24 * 60 * 60)
}

// Exclude malformed URLs, literal IP hosts and stream-style ip parameters.
fn public_art(value: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(value) else {
        return false;
    };
    matches!(url.scheme(), "https" | "http")
        && url.domain().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && !url
            .query_pairs()
            .any(|(key, _)| key.eq_ignore_ascii_case("ip"))
}

impl CachedFeed {
    fn clean(&mut self) {
        super::clean_feed(&mut self.shelves);
        let strip = |url: &mut Option<String>| {
            if url.as_deref().is_some_and(|u| !public_art(u)) {
                *url = None;
            }
        };
        for item in self.shelves.iter_mut().flat_map(|s| &mut s.items) {
            match item {
                HomeItem::Track(t) => {
                    let mut version = Some(t);
                    while let Some(track) = version {
                        strip(&mut track.thumbnail);
                        if let Some(episode) = &mut track.episode
                            && let Some(show) = &mut Arc::make_mut(episode).show
                        {
                            strip(&mut Arc::make_mut(show).thumbnail);
                        }
                        version = track.counterpart.as_deref_mut();
                    }
                }
                HomeItem::Album(a) => strip(&mut a.thumbnail),
                HomeItem::Artist(a) => strip(&mut a.thumbnail),
                HomeItem::Playlist(p) => {
                    strip(&mut p.thumbnail);
                    strip(&mut p.avatar);
                }
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct Cache {
    permit: LibraryCache,
    key: String,
}

pub(super) fn reserve(s: &State, source: &Source) -> Option<Cache> {
    let (permit, key) = shortcuts::storage(s, source)?;
    Some(Cache { permit, key })
}

impl Cache {
    pub(super) fn active(&self) -> bool {
        self.permit.active()
    }

    pub(super) fn preview(&self, s: &State, source: Arc<Source>) {
        let cache = self.clone();
        let asked = std::time::Instant::now();
        let generation = s.home.generation;
        let post = s.post();
        task::blocking_detached(&s.transport.runtime, move || {
            let Some(mut feed) = cache
                .permit
                .load::<CachedFeed>(&cache.key, LibraryList::Home)
            else {
                return;
            };
            feed.clean();
            post.send(move |s| {
                // A live success, auth failure or navigation advances generation.
                // A network failure may arrive first and still use this preview.
                if s.home.generation == generation
                    && s.library() == Page::Home
                    && s.home.feed.shelves.is_empty()
                    && (!feed.shelves.is_empty() || s.home.error.is_none())
                    && recent(feed.saved, now())
                    && cache.active()
                    && s.transport.catalog.accepts_write(&source)
                {
                    s.home.error = None;
                    s.browse.saves.shelves(&mut feed.shelves, asked);
                    s.home.origin = Some(source);
                    s.home.cached_at = Some(feed.saved);
                    s.home.feed.shelves = feed.shelves;
                    s.home.arrange();
                }
            });
        });
    }

    pub(super) fn save(self, shelves: Vec<HomeShelf>) {
        let mut feed = CachedFeed {
            saved: now(),
            shelves,
        };
        task::write_in_order(move || {
            feed.clean();
            if let Err(e) = self.permit.save(&self.key, LibraryList::Home, &feed) {
                log::warn!("saving Home: {}", e.kind());
            }
        });
    }

    pub(super) fn forget(self) {
        task::write_in_order(move || {
            if let Err(e) = self.permit.forget(LibraryList::Home) {
                log::warn!("removing saved Home: {}", e.kind());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn cache_expires_at_one_day_and_rejects_clock_reversal() {
        assert!(recent(100, 100 + 86_399));
        assert!(!recent(100, 100 + 86_400));
        assert!(!recent(100, 99));
        assert!(!recent(u64::MAX, 0));
    }

    proptest! {
        #[test]
        fn saved_art_excludes_addresses(v4 in any::<u32>(), v6 in any::<u128>()) {
            let v4 = std::net::Ipv4Addr::from(v4);
            let v6 = std::net::Ipv6Addr::from(v6);
            let cover = "https://i.ytimg.com/vi/a/hq.jpg?size=120";
            prop_assert!(public_art(cover));
            let literal4 = format!("https://{v4}/avatar");
            let literal6 = format!("https://[{v6}]/avatar");
            let query = format!("{cover}&%69p={v4}");
            prop_assert!(!public_art(&literal4));
            prop_assert!(!public_art(&literal6));
            prop_assert!(!public_art(&query));
        }
    }

    #[cfg(feature = "probe")]
    #[tokio::test]
    async fn home_is_private_to_the_identity_and_a_revoked_login_cannot_erase_it() {
        use featherplay_controller::fixtures::{FixtureSet, Fixtures};
        use featherplay_store::Paths;
        use std::{path::PathBuf, time::Duration};

        let root = PathBuf::from(std::env::var_os("FEATHERPLAY_HOME").unwrap());
        assert!(root.is_absolute());
        std::fs::create_dir_all(&root).unwrap();
        let dir = tempfile::TempDir::new_in(root).unwrap();
        let paths = Paths::from_home(dir.path());
        let permit = LibraryCache::new(&paths);
        let cache = Cache {
            permit: permit.clone(),
            key: "2".into(),
        };
        let mut feed = Fixtures::load_set(FixtureSet::Demo)
            .unwrap()
            .home()
            .unwrap();
        let HomeItem::Playlist(p) = &mut feed.shelves[0].items[0] else {
            panic!()
        };
        p.avatar = Some("https://192.0.2.1/avatar".into());
        p.thumbnail = Some("https://i.ytimg.com/cover.jpg".into());
        let HomeItem::Track(t) = &mut feed.shelves[1].items[0] else {
            panic!()
        };
        let mut video = t.clone();
        video.thumbnail = Some("https://i.ytimg.com/art?ip=192.0.2.1".into());
        t.counterpart = Some(Box::new(video));
        cache.clone().save(feed.shelves);
        let wait = || task::writes_done(Duration::from_secs(10));
        assert!(wait().await);
        assert!(permit.load::<CachedFeed>("", LibraryList::Home).is_none());
        let saved = permit.load::<CachedFeed>("2", LibraryList::Home).unwrap();
        let HomeItem::Playlist(p) = &saved.shelves[0].items[0] else {
            panic!()
        };
        assert!(p.avatar.is_none());
        assert_eq!(
            p.thumbnail.as_deref(),
            Some("https://i.ytimg.com/cover.jpg")
        );
        let HomeItem::Track(t) = &saved.shelves[1].items[0] else {
            panic!()
        };
        assert!(t.counterpart.as_ref().unwrap().thumbnail.is_none());
        permit.revoke();
        let next = Cache {
            permit: LibraryCache::new(&paths),
            key: "2".into(),
        };
        cache.forget();
        assert!(wait().await);
        assert!(
            next.permit
                .load::<CachedFeed>("2", LibraryList::Home)
                .is_some()
        );
        next.clone().forget();
        assert!(wait().await);
        assert!(
            next.permit
                .load::<CachedFeed>("2", LibraryList::Home)
                .is_none()
        );
    }
}
