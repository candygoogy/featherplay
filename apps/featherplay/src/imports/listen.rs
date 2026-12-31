//! Listening to an answer before it is chosen. The player holds its song meanwhile, and the
//! bar shows this one.
use featherplay_core::model::{Track, TrackId};

use super::*;

/// How often the bar's time is looked at.
const LOOKS: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct Listens {
    /// Asked for, and not heard of yet.
    asked: Option<TrackId>,
    now: Option<(Aside, Instant)>,
    second: u64,
}

impl Listens {
    pub(super) fn is(&self, id: &TrackId) -> bool {
        match &self.asked {
            Some(asked) => asked == id,
            None => self
                .now
                .as_ref()
                .is_some_and(|(now, _)| now.track.id == *id),
        }
    }
}

/// In a room nobody listens beside it: the host's pause would be everybody's.
pub(super) fn offered(s: &State, track: &Track) -> bool {
    !track.is_live() && s.rooms.view.is_none()
}

pub(super) fn toggle(s: &mut State, track: &Track) {
    if !offered(s, track) {
        return;
    }
    if s.imports.listens.is(&track.id) {
        ends(s);
        return;
    }
    s.imports.listens.asked = Some(track.id.clone());
    s.imports.page.version += 1;
    s.send(Action::Listen(track.clone()));
}

/// Back to what was playing.
pub(crate) fn ends(s: &mut State) {
    let listens = &mut s.imports.listens;
    if listens.asked.take().is_some() || listens.now.is_some() {
        s.imports.page.version += 1;
        s.send(Action::ListenedEnough);
    }
}

pub(super) fn heard(s: &mut State, aside: Option<Aside>) {
    let listens = &mut s.imports.listens;
    listens.asked = None;
    listens.second = aside.as_ref().map_or(0, |aside| aside.at.as_secs());
    listens.now = aside.map(|aside| (aside, Instant::now()));
    s.imports.page.version += 1;
}

pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let Some((aside, _)) = &s.imports.listens.now else {
        return false;
    };
    if !aside.sounds || s.hidden {
        return false;
    }
    tx.wake_after_key(TIME, LOOKS);
    let second = bar(s).map_or(0, |heard| heard.at.as_secs());
    second != std::mem::replace(&mut s.imports.listens.second, second)
}

const TIME: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"impListn"));

/// What the bar shows instead of the player's song.
pub(crate) struct Heard<'a> {
    pub track: &'a Track,
    pub at: Duration,
}

pub(crate) fn bar(s: &State) -> Option<Heard<'_>> {
    let (aside, since) = s.imports.listens.now.as_ref()?;
    let on = if aside.sounds {
        since
            .elapsed()
            .mul_f32(s.player.as_ref().map_or(1., |p| p.speed))
    } else {
        Duration::ZERO
    };
    let end = aside.track.duration.unwrap_or(Duration::MAX);
    Some(Heard {
        track: &aside.track,
        at: (aside.at + on).min(end),
    })
}
