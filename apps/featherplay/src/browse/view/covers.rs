//! A playlist without a cover of its own shows those of its first four songs.
//! Its songs are asked for once it is drawn, a few playlists at a time.
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use featherplay_core::model::{PlaylistId, Track};
use featherplay_ytm::ApiError;
use featherplay_ytm::convert::{bare_playlist_id, podcast_playlist};
use rune::{El, el};

use super::{Detail, Layout, State};
use crate::menus;

/// As many are asked for at a time.
const AT_ONCE: usize = 3;

/// Keep the URLs from the press. The playlist can change while its page loads.
pub(in crate::browse) enum CardCover {
    Picture(String),
    Songs(Vec<String>),
}

impl CardCover {
    pub(in crate::browse) fn from_card(
        s: &State,
        detail: &Detail,
        url: Option<&str>,
    ) -> Option<Self> {
        if let Some(url) = url.filter(|url| !url.is_empty()) {
            return Some(Self::Picture(url.to_owned()));
        }
        let (Detail::Playlist(id) | Detail::SavedShow(id, _)) = detail else {
            return None;
        };
        let urls = s.browse.covers.held(&id.0);
        (!urls.is_empty()).then(|| Self::Songs(urls.to_vec()))
    }

    pub(in crate::browse) fn is(&self, url: &str) -> bool {
        matches!(self, Self::Picture(held) if held == url)
    }

    pub(in crate::browse) fn draw(&self, s: &State, side: f32, corner: f32) -> El {
        match self {
            Self::Picture(url) => s.image_in(Some(url), side, corner),
            Self::Songs(urls) => songs(s, urls, side, 2.).clip_rounded(corner),
        }
    }
}

/// Only an empty header can use the smaller placeholder. Keep the page's
/// request mounted while the picture from the card stands in for it.
pub(super) fn header(s: &State, side: f32, empty: impl FnOnce() -> (El, f32)) -> El {
    let b = &s.browse;
    let corner = Layout::cover_corner(side, b.detail.as_ref());
    let url = b.content.cover.as_deref().filter(|url| !url.is_empty());
    let (picture, side) = if let Some(card) = &b.card_cover
        && url.is_none_or(|url| !card.is(url) && !crate::art::here(s, url))
    {
        let mut picture = card.draw(s, side, corner);
        if let Some(url) = url {
            picture = picture.child(
                s.image_in(Some(url), side, corner)
                    .absolute(0., 0.)
                    .opacity(0.),
            );
        }
        (picture, side)
    } else if url.is_some() {
        (s.image_in(url, side, corner), side)
    } else {
        empty()
    };
    crate::browse::flight::head(s, picture, side)
}

#[derive(Default)]
pub(crate) struct Covers {
    /// Only successful reads, including playlists that really have no pictures.
    found: HashMap<String, Vec<String>>,
    failed: HashSet<String>,
    /// Those that are being read, each with the number of its request.
    asked: HashMap<String, u64>,
    count: u64,
    /// What a view had no covers for.
    wanted: RefCell<Vec<String>>,
}

impl Covers {
    /// A message can use the pictures already found, without requesting any.
    pub(crate) fn held(&self, id: &str) -> &[String] {
        self.found
            .get(bare_playlist_id(id))
            .map_or(&[], Vec::as_slice)
    }

    pub(in crate::browse) fn visit(&mut self) {
        self.failed.clear();
    }

    /// Its songs are others now, also than those that are on their way.
    pub(in crate::browse) fn forget(&mut self, id: &PlaylistId) {
        let id = bare_playlist_id(&id.0);
        self.found.remove(id);
        self.failed.remove(id);
        self.asked.remove(id);
    }

    fn of(&self, id: &str) -> Option<&[String]> {
        let found = self.found.get(id);
        let mut wanted = self.wanted.borrow_mut();
        if found.is_none()
            && !self.failed.contains(id)
            && !self.asked.contains_key(id)
            && !wanted.iter().any(|x| x == id)
        {
            wanted.push(id.to_owned());
        }
        found.map(Vec::as_slice)
    }
}

/// The covers of its songs, `gap` apart, for a playlist that has no picture.
pub(crate) fn of_songs(s: &State, id: &PlaylistId, side: f32, gap: f32) -> Option<El> {
    let id = bare_playlist_id(&id.0);
    if podcast_playlist(id) {
        return None;
    }
    let covers = s.browse.covers.of(id)?;
    (!covers.is_empty()).then(|| songs(s, covers, side, gap))
}

fn songs(s: &State, covers: &[String], side: f32, gap: f32) -> El {
    if covers.len() < 4 {
        return s.image(covers.first().map(String::as_str), side);
    }
    let part = (side - gap) * 0.5;
    let four = covers.iter().take(4).enumerate().map(|(i, url)| {
        let (x, y) = ((i % 2) as f32, (i / 2) as f32);
        let at = part + gap;
        s.image(Some(url), part).absolute(x * at, y * at)
    });
    el().size(side, side).children(four)
}

/// Its picture in a row or a dialog: its own, the covers of its songs, or a note.
pub(crate) fn sleeve(s: &State, id: &PlaylistId, art: Option<&str>, side: f32) -> El {
    match art {
        None => of_songs(s, id, side, 1.).map(|four| four.clip_rounded(5.).a11y_hidden()),
        Some(_) => None,
    }
    .unwrap_or_else(|| crate::ui::parts::dialog::sleeve(s, art, side))
}

async fn pictures<F: Future<Output = Result<Vec<Track>, ApiError>>>(
    recent: bool,
    mut read: impl FnMut() -> F,
) -> Result<Vec<String>, ApiError> {
    let first = read().await;
    let tracks = if recent {
        crate::browse::until_listed(first, read).await
    } else {
        first
    }?;
    let mut urls = Vec::new();
    for url in tracks.into_iter().filter_map(|t| t.thumbnail) {
        if !urls.contains(&url) {
            urls.push(url);
            if urls.len() == 4 {
                break;
            }
        }
    }
    Ok(urls)
}

pub(super) fn poll(s: &mut State) {
    let covers = &mut s.browse.covers;
    let wanted = covers.wanted.get_mut();
    let room = AT_ONCE.saturating_sub(covers.asked.len());
    if wanted.is_empty() || room == 0 || !s.signed_in {
        return;
    }
    let next: Vec<_> = wanted.drain(..room.min(wanted.len())).collect();
    covers.count += 1;
    let nth = covers.count;
    covers.asked.extend(next.iter().map(|id| (id.clone(), nth)));
    let source = s.source();
    for id in next {
        let list = PlaylistId(id.clone());
        let recent = crate::playlists::made(s, &id);
        let catalog = s.transport.catalog.clone();
        let work = move |src: std::sync::Arc<super::Source>| async move {
            pictures(recent, || async {
                if !catalog.accepts_write(&src) {
                    return Err(ApiError::AuthExpired);
                }
                src.playlist_first(&list).await.map(|(p, _)| p.tracks)
            })
            .await
        };
        menus::request(s, source.clone(), work, move |s, result| {
            if s.browse.covers.asked.get(&id) != Some(&nth) {
                return;
            }
            let covers = &mut s.browse.covers;
            covers.asked.remove(&id);
            if let Ok(urls) = result {
                covers.found.insert(id, urls);
            } else {
                covers.failed.insert(id);
            }
        });
    }
}

#[cfg(all(test, feature = "probe"))]
#[tokio::test(start_paused = true)]
async fn a_missing_first_page_of_a_new_playlist_can_still_give_four_covers() {
    use featherplay_controller::fixtures::{FixtureSet, Fixtures};
    let source = Fixtures::load_set(FixtureSet::Demo).unwrap();
    let list = PlaylistId("VLfixture".into());
    for recent in [true, false] {
        let mut calls = 0;
        let result = pictures(recent, || {
            calls += 1;
            std::future::ready(if calls == 1 {
                Err(ApiError::NotFound)
            } else {
                source.playlist(&list).map(|p| p.tracks)
            })
        })
        .await;
        if recent {
            assert_eq!(result.unwrap().len(), 4);
            assert_eq!(calls, 2);
        } else {
            assert!(matches!(result, Err(ApiError::NotFound)));
            assert_eq!(calls, 1);
        }
    }
}

#[test]
fn redraws_do_not_repeat_a_failed_read_but_a_new_visit_can() {
    let mut covers = Covers::default();
    covers.failed.insert("late".into());
    covers.found.insert("empty".into(), vec![]);
    for _ in 0..3 {
        assert!(covers.of("late").is_none());
        assert!(covers.wanted.borrow().is_empty());
    }
    covers.visit();
    assert_eq!(covers.of("empty"), Some([].as_slice()));
    assert!(covers.of("late").is_none());
    assert_eq!(&*covers.wanted.borrow(), &["late"]);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_playlist_without_a_picture_shows_four_of_its_songs_and_asks_once() {
    use rune::{Env, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("library", true).unwrap();
    let id = PlaylistId("VLfixture".into());
    fn view(s: &State, _: &mut rune::Cx<State>) -> El {
        let four = of_songs(s, &PlaylistId("VLfixture".into()), 100., 2.);
        four.unwrap_or_else(|| el().size(1., 1.)).key("four")
    }
    let mut rt = rune::Runtime::new(s, view, (100., 100.), Env::new(true, 1.));
    rt.frame(0.);
    rt.update(|s, _| poll(s));
    rt.frame(0.);
    assert!(rt.state.browse.covers.asked.contains_key("fixture"));
    for _ in 0..1000 {
        rt.update(|s, _| _ = s.drain());
        if rt.state.browse.covers.asked.is_empty() {
            break;
        }
        std::thread::park_timeout(std::time::Duration::from_millis(5));
    }
    rt.frame(0.);
    assert_eq!(rt.presented("four").map(|(r, _)| r[2]), Some(100.));
    assert_eq!(rt.state.browse.covers.found["fixture"].len(), 4);
    rt.update(|s, _| poll(s));
    assert!(
        rt.state.browse.covers.asked.is_empty(),
        "it was asked again"
    );
    rt.update(|s, _| s.browse.forget_playlist(&id));
    rt.frame(0.);
    rt.update(|s, _| poll(s));
    // Its songs change once more while they are read. The older answer is not
    // for the ones it has now.
    let nth = |rt: &rune::Runtime<State>| rt.state.browse.covers.asked.get("fixture").copied();
    let first = nth(&rt).unwrap();
    rt.update(|s, _| s.browse.forget_playlist(&id));
    let mut second = None;
    for _ in 0..1000 {
        rt.update(|s, _| {
            _ = s.drain();
            poll(s);
        });
        assert!(!rt.state.browse.covers.found.contains_key("fixture") || second.is_some());
        second = second.or(nth(&rt));
        if second.is_some() && nth(&rt).is_none() {
            break;
        }
        rt.frame(0.);
        std::thread::park_timeout(std::time::Duration::from_millis(5));
    }
    assert!(second.is_some_and(|second| second > first));
    assert_eq!(rt.state.browse.covers.found["fixture"].len(), 4);
}
