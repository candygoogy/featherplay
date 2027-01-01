//! Stands in for the player and for the network. It answers what the window
//! asks for, at once or when the journey says so.
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use featherplay_controller::controller::{Action, PlayerState, QueueAction, UiEvent};
use featherplay_core::model::{Track, TrackId};
use tokio::runtime::Handle;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::State;

/// Every worker of the app's runtime waits here, so covers, pages and lyrics
/// that were asked for arrive together once it is dropped.
pub(crate) struct Gate(#[expect(dead_code, reason = "dropped to open")] Vec<mpsc::Sender<()>>);

impl Gate {
    pub fn close(runtime: &Handle) -> Self {
        let count = runtime.metrics().num_workers();
        let (there, arrived) = mpsc::channel();
        let doors = (0..count)
            .map(|_| {
                let (open, wait) = mpsc::channel::<()>();
                let there = there.clone();
                runtime.spawn(async move {
                    let _ = there.send(());
                    let _ = wait.recv();
                });
                open
            })
            .collect();
        for _ in 0..count {
            arrived
                .recv_timeout(Duration::from_secs(10))
                .expect("a worker of the runtime never came");
        }
        Self(doors)
    }
}

/// Wait until the runtime has nothing on its way but the `rest` that always
/// runs. A task that only waits for a timer joins those. One that the window
/// waits for does not: reading a file or a cover leaves the workers idle too.
pub(super) fn answered(s: &State, rest: &mut usize) {
    const STUCK: Duration = Duration::from_millis(40);
    let alive = || s.transport.runtime.metrics().num_alive_tasks();
    let started = Instant::now();
    let (mut count, mut since) = (alive(), started);
    while count > *rest {
        std::thread::park_timeout(Duration::from_micros(200));
        let now = alive();
        if now != count || !idle(s) {
            (count, since) = (now, Instant::now());
        } else if since.elapsed() > STUCK {
            if waits(s) {
                // Its answer may also be there, and then it takes a frame.
                return;
            }
            *rest = count;
        }
        assert!(
            started.elapsed() < Duration::from_secs(8),
            "the answers never came"
        );
    }
}

/// Take all that the window has asked for, and let it come to rest again. Each answer
/// builds a view, whenever it comes. Time stands still if there is none, so whatever
/// else the window does is left for the test to see. Says how many tasks run on.
pub(crate) fn landed(rt: &mut rune::Runtime<State>) -> usize {
    let started = Instant::now();
    let mut rest = 0;
    loop {
        answered(&rt.state, &mut rest);
        let heard = rt.state.heard;
        rt.frame(0.);
        if rt.state.heard == heard && !waits(&rt.state) {
            return rest;
        }
        crate::probe::switches::rest(rt);
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the answers never came"
        );
    }
}

/// Whether the window still waits for something it has asked for.
pub(super) fn waits(s: &State) -> bool {
    !crate::art::perf_ready(s)
        || s.browse.loading()
        || !crate::home::settled(s)
        || (s.page == crate::Page::Stats && s.stats.waiting())
}

/// Answers wait in the window's own queue once their task has ended, so a
/// task that still runs is what counts. A slow one keeps its worker awake.
fn idle(s: &State) -> bool {
    let metrics = s.transport.runtime.metrics();
    // Tokio's count is odd while the worker is parked.
    let parked = |worker| metrics.worker_park_unpark_count(worker) % 2 == 1;
    metrics.global_queue_depth() == 0 && (0..metrics.num_workers()).all(parked)
}

pub(super) struct Desk {
    received: UnboundedReceiver<Action>,
    pub player: Box<PlayerState>,
    tracks: Vec<Track>,
    at: usize,
    answers: Vec<UiEvent>,
    /// Songs it has rated.
    pub rated: Vec<TrackId>,
}

impl Desk {
    pub fn new(s: &mut State) -> Self {
        let player = s.player.clone().unwrap();
        let mut tracks = vec![player.current.clone().unwrap()];
        tracks.extend(player.upcoming.iter().cloned());
        Self {
            received: s.transport.capture_actions(),
            player,
            tracks,
            at: 0,
            answers: Vec::new(),
            rated: Vec::new(),
        }
    }

    /// What the window asked for since the last time, without what it only
    /// prepares or remembers.
    pub fn take(&mut self) -> Vec<Action> {
        let sent = std::iter::from_fn(|| self.received.try_recv().ok());
        let sent: Vec<_> = sent
            .filter(|a| {
                !matches!(
                    a,
                    Action::Prepare(_)
                        | Action::Prefetch { .. }
                        | Action::WakeOutput
                        | Action::TrimMemory
                        | Action::HeadphoneCatalogue(_)
                        | Action::Account(_)
                        | Action::Speakers(_)
                        | Action::SetVolume { .. }
                        | Action::Queue(QueueAction::PanelOpen(_) | QueueAction::SidePanelOpen(_))
                )
            })
            .collect();
        for action in &sent {
            self.act(action);
        }
        sent
    }

    fn act(&mut self, action: &Action) {
        // The controller acknowledges even a no-op. A matching song alone
        // cannot confirm which copy on a playlist was pressed.
        if let Action::QueueFrom(_, _, asked) = action {
            self.player.queue.answered = self.player.queue.answered.max(asked.number);
        }
        match action {
            Action::Toggle => self.player.playing = !self.player.playing,
            Action::Next => return self.go(self.at + 1, None),
            Action::Previous => return self.go(self.at.saturating_sub(1), None),
            Action::QueueFrom(QueueAction::SkipTo(id), ..) => {
                let i = self.player.upcoming.row(*id).unwrap();
                return self.go(self.at + 1 + i, None);
            }
            Action::QueueFrom(QueueAction::PlayFrom { tracks, start, .. }, ..) => {
                self.tracks.clone_from(tracks);
                return self.go(*start, None);
            }
            Action::QueueFrom(..) => return self.show(),
            Action::RateFrom(id, status, _) => {
                self.rated.push(id.clone());
                for track in &mut self.tracks {
                    if track.id == *id {
                        track.like = *status;
                    }
                }
                let answer = UiEvent::RatingResult(id.clone(), Some(*status));
                self.answers.push(answer);
                self.player.crossfade = None;
                return self.show();
            }
            _ => return,
        }
        self.player.crossfade = None;
        self.show();
    }

    fn go(&mut self, to: usize, fade: Option<Duration>) {
        self.at = to % self.tracks.len();
        self.player.crossfade = fade;
        self.show();
    }

    /// The song ended and the next one begins, cut or faded.
    pub fn next(&mut self, fade: bool) {
        self.player.playing |= fade;
        self.go(self.at + 1, fade.then_some(Duration::from_millis(500)));
    }

    /// Marks on the song that plays keep moving, so the window only rests
    /// with a paused one.
    pub fn pause(&mut self) {
        self.player.playing = false;
        self.player.crossfade = None;
        self.show();
    }

    fn show(&mut self) {
        self.player.current = Some(self.tracks[self.at].clone());
        self.player.upcoming = self.tracks[self.at + 1..].to_vec().into();
        self.answers.push(UiEvent::Player(self.player.clone()));
    }

    /// Hand over what is waiting. Says whether there was anything.
    pub fn answer(&mut self, s: &State) -> bool {
        let any = !self.answers.is_empty();
        for event in self.answers.drain(..) {
            s.post().send(move |s: &mut State| s.event(event));
        }
        any
    }
}

/// The same demo songs under another account. Answers from before belong to
/// the old one.
pub(super) fn another_account(s: &State) {
    use featherplay_controller::catalog::Source;
    use featherplay_controller::fixtures::{FixtureSet, Fixtures};
    let set = Fixtures::load_set(FixtureSet::Demo).unwrap();
    s.transport.catalog.set(Source::Fixtures(Arc::new(set)));
    s.post()
        .send(|s: &mut State| s.event(UiEvent::Account { signed_in: true }));
}
