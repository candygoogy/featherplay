//! A late upgrade keeps the old pixels over the new ones as they sharpen.
//! While the sleeve is still small enough for its thumbnail there is no
//! difference to fade.

use super::{Cover, State, physical_width};
use crate::ui::motion::{Trail, speed};
use rune::{El, Live, Pixels, Tx, el};
use std::sync::Arc;
use std::time::Duration;

pub(super) struct Soft {
    url: Arc<str>,
    pixels: Pixels,
    way: Trail,
    opacity: Live<f32>,
}

impl Soft {
    pub(super) fn over(&self, url: &str, physical: u32, side: f32, corner: f32) -> Option<El> {
        if self.url.as_ref() != url || physical <= self.pixels.size().0 {
            return None;
        }
        Some(
            el().key("cover-soft")
                .absolute(0., 0.)
                .size(side, side)
                .radius(corner)
                .pixels(&self.pixels)
                .live_opacity(&self.opacity)
                .inert(),
        )
    }
}

/// At the start of the flight a bar thumbnail can stretch by a quarter
/// before its edges look soft. Use the last size actually shown, even if a
/// slow frame carries the new picture much further.
fn stretched(s: &State, old: &Cover) -> bool {
    let width = physical_width(crate::song::cover_side(s), s.art.scale.get());
    let pixels = old.whole().size().0;
    let rise = s.scene.rise();
    if rise.open() && rise.moving() && pixels <= super::edge_for(0) {
        width > pixels + pixels / 4
    } else {
        width > pixels
    }
}

/// A song first seen on the open page has no previous tile. The worker
/// already made a row-sized copy, so there is no need to fetch one on Back.
fn thumbnail(cover: &Cover) -> Option<Cover> {
    let edge = super::edge_for(0);
    let mut smaller: Vec<_> = cover
        .smaller
        .iter()
        .take_while(|(side, _)| *side <= edge)
        .cloned()
        .collect();
    let bytes = smaller
        .iter()
        .map(|(side, _)| (side * side * 4) as usize)
        .sum();
    Some(Cover {
        edge,
        pixels: smaller.pop()?.1.into(),
        file: Default::default(),
        smaller,
        bytes,
        accent: cover.accent,
        dominant: cover.dominant,
        fields: None,
    })
}

pub(super) fn upgrade(s: &mut State, url: &Arc<str>, previous: Option<Cover>) {
    let song =
        s.scene.song_there() && s.current().and_then(super::track_url).as_deref() == Some(url);
    if !song && !crate::browse::head_cover(s, url) {
        return;
    }
    let fade = !s.art.unseen
        && !s.wheel.reduced.get()
        && previous
            .as_ref()
            .is_some_and(|old| !song || stretched(s, old));
    let Some(entry) = s.art.entries.get_mut(url) else {
        return;
    };
    let Some(cover) = entry.ready.as_mut() else {
        return;
    };
    if fade
        && let Some(previous) = &previous
        && cover.whole().size().0 > previous.whole().size().0
    {
        let mut way = Trail::at(1.);
        way.go(0., speed::MOVE, s.clock);
        s.art.soft = Some(Soft {
            url: url.clone(),
            pixels: previous.whole().clone(),
            way,
            opacity: Live::new(1.),
        });
    }
    if song && entry.before.is_none() && cover.edge > super::edge_for(0) {
        if let Some(old) = &previous {
            cover.bytes += old.bytes;
        }
        entry.before = previous.or_else(|| thumbnail(cover)).map(Box::new);
        s.art.enlarged = true;
        s.art.prune();
    }
}

pub(crate) fn detail(s: &mut State, tx: &mut Tx) -> bool {
    let mut dirty = false;
    if s.art.enlarged && !s.scene.song_there() {
        s.art.enlarged = false;
        for entry in s.art.entries.values_mut() {
            if let Some(mut before) = entry.before.take() {
                if before.fields.is_none()
                    && let Some(full) = &mut entry.ready
                {
                    before.fields = full.fields.take();
                    if before.fields.is_some() {
                        before.bytes += super::field::BYTES;
                    }
                }
                entry.ready = Some(*before);
                dirty = true;
            }
        }
    }
    if let Some(soft) = &mut s.art.soft {
        soft.way.step(tx.clock());
        if soft.way.moving() && !s.art.unseen && !s.wheel.reduced.get() {
            soft.opacity.set(soft.way.value());
            tx.wake_after(Duration::ZERO);
        } else if s.scene.rise().moving() && !s.art.unseen && !s.wheel.reduced.get() {
            // Taking it out builds the page. It can't be seen any more, so
            // that waits until the song has landed.
            soft.opacity.set(0.);
            tx.wake_after(Duration::ZERO);
        } else {
            s.art.soft = None;
            dirty = true;
        }
    }
    dirty
}
