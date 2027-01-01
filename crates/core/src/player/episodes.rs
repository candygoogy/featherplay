//! Local podcast positions. Only a fresh queue entry looks up a bookmark. A seek, a
//! restored session and a stream retry already know where to start.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{Phase, Player, Track, TrackId, VideoType};
use crate::model::{PlaylistId, saved_part};

pub const PLAYBACK_SPEEDS: [u8; 6] = [50, 75, 100, 125, 150, 200];
pub const SPEED_RANGE: std::ops::RangeInclusive<u8> = 50..=200;
const SHOWS: usize = 64;

fn show_id(id: &str) -> bool {
    id.strip_prefix("MPSP").is_some_and(|tail| {
        !tail.is_empty()
            && id.len() <= 128
            && tail
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}

impl Track {
    pub fn podcast_id(&self) -> Option<&PlaylistId> {
        if self.video_type != VideoType::Episode {
            return None;
        }
        let id = &self.episode.as_ref()?.show.as_ref()?.id;
        show_id(&id.0).then_some(id)
    }
}

const CAP: usize = 256;
const FINISHED: usize = 1_000;
const RECENT: usize = 12;
/// Reject implausible offsets even before duration is known.
const MAX_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// The anonymous library has its own key. Signed-in keys are the account switcher's
/// (empty for the session's default, otherwise a number and optional page id).
pub const SIGNED_OUT: &str = "signed-out";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Mark {
    owner: String,
    id: TrackId,
    position_ms: u64,
    // A speed row has a show ID and a zero position. Older readers ignore
    // all zeroes before deduplication and before applying the position cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    show_speed: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    played: bool,
    #[serde(
        default,
        deserialize_with = "saved_part",
        skip_serializing_if = "Option::is_none"
    )]
    card: Option<Arc<Track>>,
}

/// The window sees one library, without the account keys. A present zero is
/// always an explicit completion. The live clock supplies the running position.
#[derive(Default, Debug, Clone)]
pub struct EpisodeProgress {
    pub available: bool,
    pub tracking: Option<TrackId>,
    pub recent: Vec<Arc<Track>>,
    /// Older local offsets eligible for a title when the user visits a show.
    pub missing: Vec<TrackId>,
    pub speeds: HashMap<PlaylistId, u8>,
    positions: HashMap<TrackId, Duration>,
}

impl EpisodeProgress {
    pub fn position(&self, id: &TrackId) -> Option<Duration> {
        self.positions.get(id).copied()
    }

    pub fn played(&self, id: &TrackId) -> bool {
        self.position(id) == Some(Duration::ZERO)
    }
}

/// Keep only display and playback fields. Never save a rating, a library
/// token, a counterpart or an unbounded list of artists in a bookmark.
fn card(track: &Track) -> Option<Arc<Track>> {
    if track.title.trim().is_empty()
        || track.title.len() > 1024
        || track.video_type != VideoType::Episode
    {
        return None;
    }
    let mut t = track.clone();
    t.counterpart = None;
    t.album = None;
    t.clear_account_data();
    t.artists.truncate(1);
    t.artists
        .retain(|a| a.name.len() <= 512 && a.id.as_ref().is_none_or(|id| id.0.len() <= 128));
    t.thumbnail = t.thumbnail.filter(|url| url.len() <= 2048);
    t.episode = t.episode.filter(|e| {
        e.date.as_ref().is_none_or(|d| d.len() <= 128)
            && e.show
                .as_ref()
                .is_none_or(|s| s.title.len() <= 512 && s.id.0.len() <= 128)
    });
    if let Some(episode) = &mut t.episode
        && episode
            .show
            .as_ref()
            .and_then(|s| s.thumbnail.as_ref())
            .is_some_and(|url| url.len() > 2048)
        && let Some(show) = &mut Arc::make_mut(episode).show
    {
        Arc::make_mut(show).thumbnail = None;
    }
    Some(Arc::new(t))
}

struct Undo {
    id: TrackId,
    before: Option<Mark>,
    resume: bool,
}

/// Oldest first, across all identities on this installation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EpisodeMarks {
    positions: Arc<Vec<Mark>>,
    // The preference rows share the wire format only. They never enter
    // position lookup, recent ordering, completion counts or undo.
    speeds: Arc<Vec<Mark>>,
}

impl<'de> Deserialize<'de> for EpisodeMarks {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Row(#[serde(deserialize_with = "saved_part")] Option<Mark>);
        let rows = Vec::<Row>::deserialize(d)?;
        Ok(Self::from(
            rows.into_iter().filter_map(|row| row.0).collect::<Vec<_>>(),
        ))
    }
}

impl Serialize for EpisodeMarks {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.positions.iter().chain(self.speeds.iter()))
    }
}

impl Mark {
    fn speed(&self) -> Option<u8> {
        let speed = u8::try_from(self.show_speed?).ok()?;
        SPEED_RANGE.contains(&speed).then_some(speed)
    }
}

#[derive(Default)]
pub(super) struct Episodes {
    marks: EpisodeMarks,
    timing: u64,
    dirty: bool,
    publish: bool,
    undo: Option<Undo>,
    edit: u64,
    card: Option<Arc<Track>>,
    owner: Option<String>,
    waiting: bool,
    current: Option<TrackId>,
    /// Until the stream confirms the length or a seek supersedes the saved start.
    pub(super) automatic: bool,
}

impl From<Vec<Mark>> for EpisodeMarks {
    fn from(marks: Vec<Mark>) -> Self {
        // Keep only the newest occurrence of each key, including in hand-edited files.
        let mut seen = HashSet::new();
        let mut kept = Vec::new();
        let mut shows = Vec::new();
        let mut known = HashSet::new();
        let (mut offsets, mut finished) = (0, 0);
        for mut mark in marks.into_iter().rev() {
            if mark.show_speed.is_some() {
                if shows.len() < SHOWS
                    && mark.owner.len() <= 64
                    && show_id(&mark.id.0)
                    && !mark.played
                    && mark.position_ms == 0
                    && mark.speed().is_some()
                    && known.insert((mark.owner.clone(), mark.id.clone()))
                {
                    mark.card = None;
                    shows.push(mark);
                }
                continue;
            }
            if mark.owner.len() > 64
                || !(1..=128).contains(&mark.id.0.len())
                || mark.position_ms > MAX_MS
                || mark.played != (mark.position_ms == 0)
                || !seen.insert((mark.owner.clone(), mark.id.clone()))
            {
                continue;
            }
            if mark.played {
                if finished == FINISHED {
                    continue;
                }
                finished += 1;
                mark.card = None;
            } else {
                if offsets == CAP {
                    continue;
                }
                offsets += 1;
                mark.card = mark
                    .card
                    .as_deref()
                    .filter(|t| offsets <= RECENT && t.id == mark.id)
                    .and_then(card);
            }
            kept.push(mark);
        }
        kept.reverse();
        shows.reverse();
        Self {
            positions: Arc::new(kept),
            speeds: Arc::new(shows),
        }
    }
}

impl EpisodeMarks {
    pub fn progress(&self, owner: &str) -> EpisodeProgress {
        let mut progress = EpisodeProgress {
            available: true,
            ..Default::default()
        };
        progress.speeds = self
            .speeds
            .iter()
            .filter(|m| m.owner == owner)
            .filter_map(|m| Some((PlaylistId(m.id.0.clone()), m.speed()?)))
            .collect();
        progress.missing = self
            .positions
            .iter()
            .rev()
            .filter(|m| !m.played)
            .take(RECENT)
            .filter(|m| m.owner == owner && m.card.is_none())
            .map(|m| m.id.clone())
            .collect();
        for m in self.positions.iter().rev().filter(|m| m.owner == owner) {
            progress
                .positions
                .insert(m.id.clone(), Duration::from_millis(m.position_ms));
            if let Some(t) = &m.card {
                progress.recent.push(t.clone());
            }
        }
        progress
    }

    /// For an unusually large escaped file the store can shed metadata,
    /// then older completions, without spending any of the resume budget.
    pub fn compact(&mut self, keep_finished: usize) {
        if keep_finished == 0 {
            self.speeds = Default::default();
        }
        let marks = Arc::make_mut(&mut self.positions);
        let mut drop = marks
            .iter()
            .filter(|m| m.played)
            .count()
            .saturating_sub(keep_finished);
        marks.retain_mut(|m| {
            m.card = None;
            if m.played && drop > 0 {
                drop -= 1;
                return false;
            }
            true
        });
    }

    /// Only the anonymous library survives replacement of the stored credentials.
    pub fn forget_signed_in(&mut self) {
        for items in [&mut self.positions, &mut self.speeds] {
            if items.iter().any(|m| m.owner != SIGNED_OUT) {
                Arc::make_mut(items).retain(|m| m.owner == SIGNED_OUT);
            }
        }
    }
}

impl Player {
    pub fn show_speed(&self) -> Option<u8> {
        let owner = self.episodes.owner.as_deref()?;
        let id = self.queue.current()?.podcast_id()?;
        self.episodes
            .marks
            .speeds
            .iter()
            .rev()
            .find(|m| m.owner == owner && m.id.0 == id.0)?
            .speed()
    }

    pub fn set_show_speed(&mut self, id: &PlaylistId, speed: Option<u8>) -> bool {
        let Some(owner) = self.episodes.owner.as_ref() else {
            return false;
        };
        if owner.len() > 64
            || self.queue.current().and_then(Track::podcast_id) != Some(id)
            || speed.is_some_and(|v| !SPEED_RANGE.contains(&v))
            || speed == self.show_speed()
        {
            return false;
        }
        let shows = Arc::make_mut(&mut self.episodes.marks.speeds);
        shows.retain(|m| m.owner != *owner || m.id.0 != id.0);
        if let Some(value) = speed {
            if shows.len() == SHOWS {
                shows.remove(0);
            }
            shows.push(Mark {
                owner: owner.clone(),
                id: TrackId(id.0.clone()),
                position_ms: 0,
                played: false,
                card: None,
                show_speed: Some(u64::from(value)),
            });
        }
        self.episodes.timing += 1;
        self.episodes.dirty = true;
        self.episodes.publish = true;
        true
    }

    /// Keep listening time in step with the audio engine at track and identity changes.
    pub fn update_speed(&mut self, percent: u8) -> bool {
        if self.prefs.speed_percent == u16::from(percent) {
            return false;
        }
        self.prefs.speed_percent = u16::from(percent);
        true
    }

    /// Install the local file at startup, before the first input.
    pub fn restore_episode_marks(&mut self, marks: EpisodeMarks) {
        self.episodes.marks = marks;
        self.episodes.timing += 1;
        self.episodes.publish = true;
        self.episodes.undo = None;
    }

    /// None while a room owns playback. Never transfer the running episode's
    /// position to the next identity.
    pub fn set_episode_owner(&mut self, owner: Option<&str>) {
        self.episode_context(owner, false);
    }

    /// Remember a local selection during startup without reading a position from
    /// either library. A successful refresh starts tracking it where it is.
    pub fn wait_for_episode_login(&mut self) {
        self.episode_context(None, true);
    }

    fn episode_context(&mut self, owner: Option<&str>, waiting: bool) {
        if self.episodes.owner.as_deref() != owner || self.episodes.waiting != waiting {
            self.checkpoint_episode();
            if !self.episodes.waiting || owner.is_none() || owner == Some(SIGNED_OUT) {
                self.episodes.current = None;
            }
            if self.episodes.automatic
                && let Phase::Resolving { start, .. } = &mut self.phase
            {
                // A room or another account took over before the stream arrived.
                *start = Duration::ZERO;
                self.position = Duration::ZERO;
            }
            self.episodes.automatic = false;
            self.episodes.timing += 1;
            self.episodes.owner = owner.map(str::to_owned);
            self.episodes.waiting = waiting;
            self.episodes.undo = None;
            self.episodes.publish = true;
        }
    }

    /// Account slots can be reused by an entirely different login.
    pub fn forget_signed_in_episodes(&mut self) {
        self.set_episode_owner(None);
        self.episodes.current = None;
        self.episodes.marks.forget_signed_in();
        // Replacing credentials can cancel an anonymous save or block a completion.
        // Republish the surviving positions even if there were no signed-in marks.
        self.episodes.dirty = true;
    }

    /// The writer shares this checkpoint. A later change copies the marks only
    /// if a previous save is still holding them.
    pub fn changed_episode_marks(&mut self) -> Option<EpisodeMarks> {
        std::mem::take(&mut self.episodes.dirty).then(|| self.episodes.marks.clone())
    }

    /// The account picker may have cleared the UI even if it confirmed the
    /// previous identity. Keep its active bookmark and publish the snapshot again.
    pub fn refresh_episode_progress(&mut self) {
        self.episodes.publish = true;
    }

    /// Enrich existing offsets only. A late answer must never create a new
    /// position, claim a different owner's offset or reorder the recent list.
    pub fn supply_episode_cards(&mut self, tracks: &[Track]) {
        let e = &mut self.episodes;
        let Some(owner) = e.owner.as_deref() else {
            return;
        };
        let marks = Arc::make_mut(&mut e.marks.positions);
        for m in marks.iter_mut().rev().filter(|m| !m.played).take(RECENT) {
            if m.owner == owner
                && m.card.is_none()
                && let Some(t) = tracks.iter().find(|t| t.id == m.id).and_then(card)
            {
                if t.duration.is_some() {
                    e.timing += 1;
                }
                m.card = Some(t);
                e.publish = true;
                e.dirty = true;
            }
        }
    }

    /// A list estimate depends on this listener's saved starts and show speeds.
    pub fn episode_timing_revision(&self) -> u64 {
        self.episodes.timing
    }

    pub fn episode_progress(&self) -> EpisodeProgress {
        let e = &self.episodes;
        e.owner
            .as_deref()
            .map_or_else(EpisodeProgress::default, |owner| {
                let mut progress = e.marks.progress(owner);
                progress.tracking.clone_from(&e.current);
                progress
            })
    }

    pub fn changed_episode_progress(&mut self) -> Option<EpisodeProgress> {
        std::mem::take(&mut self.episodes.publish).then(|| self.episode_progress())
    }

    /// Edit only the bookmark. The running entry relinquishes it until
    /// Undo or a fresh selection, even if it subsequently reaches the end.
    pub fn mark_episode(&mut self, id: TrackId, played: bool) -> Option<u64> {
        let resume = self.episodes.current.as_ref() == Some(&id);
        if resume {
            self.checkpoint_episode();
        }
        let e = &mut self.episodes;
        let owner = e.owner.as_ref()?;
        if owner.len() > 64 || !(1..=128).contains(&id.0.len()) {
            return None;
        }
        let before = e
            .marks
            .positions
            .iter()
            .find(|m| m.id == id && m.owner == *owner)
            .cloned();
        if resume {
            e.current = None;
        }
        e.replace(
            &id,
            played.then(|| Mark {
                owner: owner.clone(),
                id: id.clone(),
                position_ms: 0,
                played: true,
                show_speed: None,
                card: None,
            }),
        );
        e.edit = e.edit.wrapping_add(1);
        e.undo = Some(Undo { id, before, resume });
        e.publish = true;
        Some(e.edit)
    }

    pub fn undo_episode(&mut self, edit: u64) -> bool {
        let e = &mut self.episodes;
        if e.edit != edit {
            return false;
        }
        let Some(undo) = e.undo.take() else {
            return false;
        };
        e.replace(&undo.id, undo.before);
        if undo.resume {
            e.current = Some(undo.id);
        }
        e.publish = true;
        true
    }

    pub(super) fn checkpoint_episode(&mut self) {
        if self.announced {
            self.episodes.record(self.position);
        }
    }
}

impl Episodes {
    pub(super) fn local(&self, t: &Track) -> bool {
        (self.waiting || self.owner.is_some()) && t.video_type == VideoType::Episode
    }

    pub(super) fn enter(&mut self, track: Option<&Track>, explicit: Option<Duration>) -> Duration {
        let episode = track.filter(|t| self.local(t));
        self.publish |= self.current.is_some() || episode.is_some();
        self.current = episode.map(|t| t.id.clone());
        self.card = episode.and_then(card);
        if let Some(undo) = &mut self.undo {
            undo.resume = false;
            if self.current.as_ref() == Some(&undo.id) {
                self.undo = None;
            }
        }
        self.automatic = false;
        if let Some(position) = explicit {
            return position;
        }
        // A show can list "10 min" for a 10:50 episode. Only the resolved
        // stream can tell us whether a saved point in that last minute fits.
        if let Some(i) = self.index() {
            let at = Duration::from_millis(self.marks.positions[i].position_ms);
            if !at.is_zero() {
                self.automatic = true;
                return at;
            }
        }
        Duration::ZERO
    }

    pub(super) fn resolved_start(
        &mut self,
        start: Duration,
        duration: Option<Duration>,
    ) -> Duration {
        if let (Some(t), Some(end)) = (&mut self.card, duration)
            && t.duration != Some(end)
        {
            Arc::make_mut(t).duration = Some(end);
        }
        if std::mem::take(&mut self.automatic) && duration.is_some_and(|end| start >= end) {
            Duration::ZERO
        } else {
            start
        }
    }

    fn index(&self) -> Option<usize> {
        let owner = self.owner.as_ref()?;
        let id = self.current.as_ref()?;
        self.marks
            .positions
            .iter()
            .rposition(|m| &m.id == id && &m.owner == owner)
    }

    fn replace(&mut self, id: &TrackId, mark: Option<Mark>) {
        let Some(owner) = self.owner.as_ref() else {
            return;
        };
        let marks = Arc::make_mut(&mut self.marks.positions);
        if let Some(index) = marks.iter().position(|m| &m.id == id && &m.owner == owner) {
            marks.remove(index);
        }
        if let Some(mark) = mark {
            let cap = if mark.played { FINISHED } else { CAP };
            if let Some((i, _)) = marks
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, m)| m.played == mark.played)
                .nth(cap - 1)
            {
                marks.remove(i);
            }
            if !mark.played
                && let Some(old) = marks.iter_mut().rev().filter(|m| !m.played).nth(RECENT - 1)
            {
                old.card = None;
            }
            marks.push(mark);
        }
        self.timing += 1;
        self.dirty = true;
    }

    fn update(&mut self, at: Duration, played: bool) {
        let (Some(owner), Some(id)) = (&self.owner, &self.current) else {
            return;
        };
        if owner.len() > 64 || !(1..=128).contains(&id.0.len()) {
            return;
        }
        let position_ms = at.as_millis().min(u128::from(MAX_MS)) as u64;
        let previous = self.index().map(|i| &self.marks.positions[i]);
        if previous.is_some_and(|m| m.position_ms == position_ms && m.played == played)
            || (!played && position_ms == 0 && previous.is_none_or(|m| m.played))
        {
            return;
        }
        self.publish |= played || position_ms == 0 || previous.is_none_or(|m| m.played);
        let mark = (played || position_ms > 0).then(|| Mark {
            owner: owner.clone(),
            id: id.clone(),
            position_ms,
            played,
            show_speed: None,
            card: if played {
                None
            } else {
                self.card.clone().or_else(|| previous?.card.clone())
            },
        });
        self.replace(&id.clone(), mark);
    }

    pub(super) fn record(&mut self, at: Duration) {
        self.update(at, false);
    }

    pub(super) fn complete(&mut self) {
        self.update(Duration::ZERO, true);
        if let Some(undo) = &mut self.undo {
            undo.resume = false;
        }
        self.publish |= self.current.is_some();
        self.current = None;
        self.automatic = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn show_speeds_keep_the_latest_supported_choice_without_inventing_progress(
            entries in prop::collection::vec((0..4u8, 0..24u8, any::<u8>(),any::<bool>()),0..200)
        ) {
            let mut rows=Vec::new();
            let mut wanted=Vec::new();
            for (who,what,speed,valid) in entries {
                let owner=who.to_string();
                let id=TrackId(format!("MPSPPL{what}"));
                let row=Mark { owner, id, position_ms:u64::from(!valid),played:false,
                    show_speed:Some(u64::from(speed)), card:None };
                if valid && (50..=200).contains(&speed) {
                    wanted.retain(|m:&Mark| m.owner!=row.owner || m.id!=row.id);
                    wanted.push(row.clone());
                }
                rows.push(row);
            }
            let saved=EpisodeMarks::from(rows);
            prop_assert!(saved.positions.is_empty());
            prop_assert_eq!(saved.speeds.as_slice(),&wanted[wanted.len().saturating_sub(SHOWS)..]);
        }

        #[test]
        fn episode_resume_keeps_only_the_latest_valid_mark_per_key(
            marks in prop::collection::vec((0..4u8, 0..240u8, 0..=MAX_MS * 2), 0..800),
        ) {
            let mut input = Vec::new();
            let mut expected = std::collections::HashMap::new();
            for (i, (owner, id, ms)) in marks.into_iter().enumerate() {
                let key = (owner.to_string(), TrackId(id.to_string()));
                if (1..=MAX_MS).contains(&ms) {
                    expected.insert(key.clone(), i);
                }
                input.push(Mark { owner: key.0, id: key.1, position_ms: ms, played:false, show_speed:None, card:None });
            }
            // Evict the least recently updated keys, even when an old key was refreshed.
            let mut latest: Vec<_> = expected.into_values().collect();
            latest.sort_unstable();
            let skip = latest.len().saturating_sub(CAP);
            let wanted: Vec<_> = latest[skip..].iter().map(|&i| input[i].clone()).collect();
            let stored = EpisodeMarks::from(input);
            prop_assert_eq!(stored.positions.as_ref(), &wanted);
        }
    }
}
