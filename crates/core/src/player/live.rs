use super::{Duration, Effect, LiveState, Phase, Player, Session, Status, TrackId};
use std::sync::Arc;

impl Player {
    pub fn live(&self) -> Option<LiveState> {
        self.live
    }

    pub(super) fn start_live(&mut self, id: TrackId, out: &mut Vec<Effect>) {
        self.position = Duration::ZERO;
        self.stream = None;
        self.fade_in = None;
        if self.play_intent {
            self.live = Some(LiveState::Connecting);
            self.phase = Phase::Loaded {
                id: id.clone(),
                started: false,
                crossfaded: false,
            };
            out.push(Effect::StartLive(id));
            out.push(Effect::Play);
            self.set_status(Status::Loading, out);
        } else {
            self.live = Some(LiveState::Paused);
            self.wait_for(Phase::Empty, out);
        }
    }

    pub(super) fn live_update(&mut self, state: LiveState, out: &mut Vec<Effect>) {
        if self.live.is_none()
            || !matches!(self.phase, Phase::Loaded { .. })
            || !self.wants_play()
            || self.live == Some(state)
        {
            return;
        }
        self.live = Some(state);
        if state.stopped() {
            if state.ended() {
                self.pause_at_end = false;
            }
            self.phase = Phase::Empty;
            self.play_intent = false;
            out.push(Effect::Pause);
            self.set_status(Status::Paused, out);
        } else {
            out.push(Effect::StateChanged);
        }
    }
}

impl Session {
    // All four index lists refer to the unfiltered queue. Keep their order,
    // including the original order behind Shuffle. Never write a live entry.
    pub(super) fn omit_stations(&mut self, stations: &[usize]) {
        if stations.is_empty() {
            return;
        }
        for list in [
            &mut self.continued,
            &mut self.picked,
            &mut self.promised,
            &mut self.queued,
        ] {
            list.retain_mut(|i| {
                let Err(skipped) = stations.binary_search(i) else {
                    return false;
                };
                *i -= skipped;
                true
            });
        }
        self.queue = Arc::new(
            self.queue
                .iter()
                .filter(|t| !t.is_live())
                .cloned()
                .collect(),
        );
    }
}
