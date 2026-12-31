//! Once the sound has settled, put the sleeve and then the next one on disk.
//! A tile that comes sooner shares the transfer and does its own decoding.

use super::{Artwork, State, load, request_edge};
use featherplay_controller::{catalog::Source, task};
use featherplay_core::model::{RepeatMode, Track, VideoType};
use rune::{Tx, WakeKey};
use tokio::task::AbortHandle;

const WAIT: WakeKey = WakeKey::new(u64::from_be_bytes(*b"art-next"));

pub(super) struct Ahead {
    urls: [Option<Box<str>>; 2],
    edge: u32,
    due: f64,
    work: Option<AbortHandle>,
}

impl Drop for Ahead {
    fn drop(&mut self) {
        if let Some(work) = &self.work {
            work.abort();
        }
    }
}

fn wanted(s: &State) -> Option<([Option<&str>; 2], u32)> {
    fn url(t: &Track) -> Option<&str> {
        // A room's songs can remain in the saved queue after leaving.
        if matches!(t.video_type, VideoType::Room | VideoType::Live) {
            return None;
        }
        t.square_thumbnail()
            .filter(|u| !u.is_empty() && u.len() <= 2048)
    }
    let p = s.player.as_ref()?;
    if !p.playing
        || !p.audible
        || p.loading
        || p.live().is_some()
        || s.hidden
        || s.art.unseen
        || s.song.width() <= 0.
        || s.rooms.view.is_some()
        || !s.signed_in
        || crate::account::pending(s)
        || crate::lyrics::karaoke(s)
        || !matches!(&*s.source(), Source::Live(_))
    {
        return None;
    }
    let current = url(p.current.as_ref()?)?;
    let next = p
        .upcoming
        .first()
        .and_then(url)
        .filter(|&u| u != current && p.repeat != RepeatMode::One);
    // The bar reopens the last choice of Cover or Lyrics. A medium window
    // takes its card from the visible sheet, even before the song opens.
    let words = if s.page.is_stage() {
        crate::song::showing(s)
    } else {
        crate::lyrics::destination(s) == crate::Page::Lyrics
    };
    let card = if s.class() == crate::ui::size::Class::Medium {
        s.queue_visible()
    } else {
        s.scene.card().open()
    };
    let size = crate::song::measures(s, s.song.window.get())[usize::from(words)][usize::from(card)]
        .cover[2];
    let edge = request_edge(size, s.art.scale.get());
    (edge > 120).then_some(([Some(current), next], edge))
}

pub(super) fn poll(s: &mut State, tx: &mut Tx) {
    let Some((urls, edge)) = wanted(s) else {
        if s.art.ahead.take().is_some() {
            tx.cancel_wake(WAIT);
        }
        return;
    };
    if !s
        .art
        .ahead
        .as_ref()
        .is_some_and(|a| a.edge == edge && a.urls.each_ref().map(Option::as_deref) == urls)
    {
        let due = tx.clock() + 1.;
        s.art.ahead = Some(Ahead {
            urls: urls.map(|u| u.map(Box::from)),
            edge,
            due,
            work: None,
        });
        tx.wake_at_key(WAIT, due);
        return;
    }
    let Artwork {
        ahead,
        disk,
        entries,
        ..
    } = &mut s.art;
    let a = ahead.as_mut().unwrap();
    if a.work.is_some() || tx.clock() < a.due {
        return;
    }
    // A row can still be waiting for its small file. An actual request for
    // this size will be joined by the disk loader.
    let urls = a.urls.each_ref().map(|u| {
        u.as_ref()
            .filter(|url| {
                entries
                    .get(url.as_ref())
                    .is_none_or(|e| e.needs(edge, false))
            })
            .cloned()
    });
    let disk = disk.clone();
    let job = task::boxed_on(&s.transport.runtime, async move {
        for url in urls.into_iter().flatten() {
            load::warm(&disk, &url, edge).await;
        }
    });
    a.work = Some(job.abort_handle());
}
