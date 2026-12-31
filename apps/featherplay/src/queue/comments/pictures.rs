//! Visible avatars only. Up to 96 squares at 64px (1.5 MiB), no disk or account.
use super::{Pending, State, current, task};
use crate::ui::{
    parts::{list, say},
    tokens::Type,
};
use rune::{El, Pixels, el};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

#[derive(Default)]
struct Pool {
    route: u64,
    client: OnceLock<Option<reqwest::Client>>,
}
impl Pool {
    fn client(&self) -> Option<&reqwest::Client> {
        self.client
            .get_or_init(|| {
                featherplay_proxy::client()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(8))
                    .build()
                    .ok()
            })
            .as_ref()
    }
}

#[derive(Default)]
pub(super) struct Pictures {
    pool: Arc<Pool>,
    done: VecDeque<(String, Option<Pixels>)>,
    waiting: VecDeque<String>,
    loading: HashMap<String, Pending>,
    /// What the tiles draw whose picture is on its way. It fills them in without a new view.
    empty: RefCell<HashMap<String, Pixels>>,
    /// The last answer is on screen by itself.
    in_place: bool,
}
impl Pictures {
    #[cfg(all(test, feature = "probe"))]
    pub(super) fn waits(&self) -> bool {
        !self.waiting.is_empty()
    }
    pub(super) fn cancel(&mut self) {
        self.waiting.clear();
        self.loading.clear();
    }
}

pub(super) fn avatar(s: &State, url: Option<&str>, name: &str, side: f32) -> El {
    let tile = list::bar(&s.look, side, side).radius(side / 2.).center();
    let fallback = || {
        say(
            &name
                .chars()
                .find(|c| c.is_alphanumeric())
                .unwrap_or('?')
                .to_uppercase()
                .collect::<String>(),
            Type::Label,
            s.look.light.ink,
        )
    };
    // The offline player only knows the pictures of its own long discussion.
    let Some(url) = url.filter(|u| !cfg!(feature = "probe") || u.starts_with("made-up-")) else {
        return tile.child(fallback());
    };
    let d = &s.queue.comments;
    if let Some((_, image)) = d
        .thread
        .as_ref()
        .and_then(|t| t.pictures.done.iter().find(|(u, _)| u == url))
    {
        return match image {
            Some(p) => tile.pixels(p),
            None => tile.child(fallback()),
        };
    }
    let generation = d.generation;
    let url = url.to_owned();
    let mut tile = tile.child(fallback());
    if let Some(t) = &d.thread {
        let mut empty = t.pictures.empty.borrow_mut();
        // A clear dot rather than no picture: Rune would draw that anew in every frame.
        let pixels = empty
            .entry(url.clone())
            .or_insert_with(|| Pixels::from_rgba(1, 1, vec![0; 4]));
        let picture = el().absolute(0., 0.).size(side, side).radius(side / 2.);
        tile = tile.child(picture.pixels(pixels).a11y_hidden());
    }
    tile.on_visible(move |s: &mut State, visible, tx| {
        if current(s, generation)
            && let Some(t) = s.queue.comments.thread.as_mut()
        {
            let p = &mut t.pictures;
            if visible {
                if !p.done.iter().any(|(u, _)| *u == url)
                    && !p.loading.contains_key(&url)
                    && !p.waiting.contains(&url)
                {
                    p.waiting.push_back(url.clone())
                }
            } else {
                p.waiting.retain(|u| u != &url);
                p.loading.remove(&url);
            }
            start(s, generation);
        }
        tx.live_only();
    })
}

fn start(s: &mut State, generation: u64) {
    let post = s.post();
    let Some(t) = s.queue.comments.thread.as_mut() else {
        return;
    };
    let p = &mut t.pictures;
    if !matches!(
        &*t.source,
        super::Source::Live(_) | super::Source::SignedOut(_)
    ) {
        return;
    }
    while p.loading.len() < 3 {
        let Some(url) = p.waiting.pop_front() else {
            break;
        };
        let route = featherplay_proxy::route();
        if route != p.pool.route {
            p.pool = Arc::new(Pool {
                route,
                ..Pool::default()
            });
        }
        let pool = p.pool.clone();
        let post = post.clone();
        p.loading.insert(
            url.clone(),
            Pending(task::boxed_on(&s.transport.runtime, async move {
                let picture = fetch(&pool, &url).await;
                post.send(move |s| {
                    if !current(s, generation) {
                        return;
                    }
                    land(s, url, picture);
                    start(s, generation);
                });
            })),
        );
    }
}

fn land(s: &mut State, url: String, picture: Option<Pixels>) {
    let Some(t) = s.queue.comments.thread.as_mut() else {
        return;
    };
    let p = &mut t.pictures;
    p.loading.remove(&url);
    let waiting = p.empty.get_mut().remove(&url);
    let (picture, in_place) = match (picture, waiting) {
        // The letter stays, which stands there already.
        (None, waiting) => (None, waiting.is_some()),
        // The letter would show through until the next view.
        (Some(new), Some(shown)) if new.with_rgba(|_, _, rgba| opaque(rgba)) == Some(true) => {
            new.with_rgba(|w, h, rgba| shown.set(w, h, rgba.to_vec()));
            (Some(shown), true)
        }
        (new, _) => (new, false),
    };
    p.in_place = in_place;
    if p.done.len() == 96 {
        p.done.pop_front();
    }
    p.done.push_back((url, picture));
}

fn opaque(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().all(|dot| dot[3] == 255)
}

/// Whether the last update only filled in a picture, which needs no new view.
pub(in crate::queue) fn landed_in_place(s: &mut State) -> bool {
    let t = s.queue.comments.thread.as_mut();
    t.is_some_and(|t| std::mem::take(&mut t.pictures.in_place))
}

/// Answers for the picture that was asked for first. Whether one was.
#[cfg(all(test, feature = "probe"))]
pub(super) fn answer(s: &mut State, picture: Pixels) -> bool {
    let t = s.queue.comments.thread.as_mut();
    let Some(url) = t.and_then(|t| t.pictures.waiting.pop_front()) else {
        return false;
    };
    land(s, url, Some(picture));
    true
}

async fn fetch(pool: &Pool, url: &str) -> Option<Pixels> {
    let url = featherplay_ytm::comments::web(url)?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !matches!(
            url.domain()?,
            "yt3.ggpht.com"
                | "yt3.googleusercontent.com"
                | "lh3.googleusercontent.com"
                | "i.ytimg.com"
        )
    {
        return None;
    }
    let mut res = pool.client()?.get(url).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let mut data = Vec::new();
    while let Some(part) = res.chunk().await.ok()? {
        if data.len() + part.len() > 256 * 1024 {
            return None;
        }
        data.extend_from_slice(&part);
    }
    crate::art::comment_picture(&data)
}
