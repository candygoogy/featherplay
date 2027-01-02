//! Starting a stopped output before the press on Play.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::{Engine, REOPEN_IDLE, STOP_AFTER};

/// How long `wake()` keeps a paused output running: from pointing at Play to the press.
const AWAKE: Duration = STOP_AFTER.saturating_mul(3);

impl Engine {
    pub(super) fn wake(&mut self) {
        // A speaker on the network has no device to wake; started early, the remote output
        // would only queue silence ahead of the music. Nor is an output woken while it isn't
        // known yet whether the last one was unplugged.
        if self.remote.is_some()
            || self.switched.is_some()
            || !self.controls.paused.load(Ordering::SeqCst)
        {
            return;
        }
        if REOPEN_IDLE {
            // A new stream, stopped while paused, starts at once on the play.
            if self.stopped_long() {
                let _ = self.open_output(self.device.clone());
            }
        } else if let Some(sink) = &mut self.sink
            && sink.set_playing(true).is_ok()
        {
            self.stop_at = Some(Instant::now() + AWAKE);
        }
    }
}

#[cfg(test)]
#[tokio::test]
async fn pointing_at_play_wakes_nothing_while_a_lost_output_is_looked_for() {
    use super::Msg;

    let controls = std::sync::Arc::new(crate::voice::Controls::new());
    let mut engine = super::carries_on_tests::test_engine(controls);
    engine.handle(Msg::PrepareOutput);
    engine.handle(Msg::Wake);
    assert!(engine.stop_at.take().is_some() || REOPEN_IDLE);
    engine.switched = Some((Instant::now(), "Headphones".into()));
    engine.handle(Msg::Wake);
    assert!(engine.stop_at.is_none());
}
