//! The sleep timer (Settings › Playback › Sleep timer, off by default): pauses the music in
//! 15, 30 or 45 minutes or an hour, when the song playing ends, or when the list playing
//! ends (before autoplay carries on). Over the last seconds (the Fade out setting) the
//! volume fades to silence; then playback pauses, and the volume comes back with the next
//! Play, so that one isn't silent. The queue and the position stay as they are.
//!
//! In a room, the pause is the guest's alone, and a song's end is the room going on to
//! another (`together.rs`); a host's pauses the room.
//!
//! A manual pause doesn't stop the timer: paused when it ends, it just goes away (a guest
//! whose host has paused then stops following the room). A pause while it fades ends it then.
//! Quitting drops it; it isn't restored at the next start.
//!
//! One timer: for a time, the loop wakes when the minutes left change, when the fade
//! starts, and at the end (`Controller::sleep_wake`); each `FADE_STEP` while it fades. A
//! song's or list's end follows the position on the ticks that run while it plays, and
//! the song's end itself is the player's (`Input::PauseAtEnd`). Off, nothing runs.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::{Duration, Instant};

use featherplay_core::model::{Track, VideoType};
use featherplay_core::player::{Input, Player, SLOW_TICK};
use featherplay_core::queue::{EntryId, Queue};

use super::{Controller, UiEvent};

/// How often the volume steps down while the music fades out, for a time.
const FADE_STEP: Duration = Duration::from_millis(250);
/// What "+15 min" adds.
const MORE: Duration = Duration::from_secs(15 * 60);
/// The longest timed pause. A song or list can last longer.
const MOST: Duration = Duration::from_secs(12 * 60 * 60);

/// What the bar's popup and the tray menu ask of the timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SleepAction {
    /// Pause in this many minutes, from now.
    Minutes(u16),
    /// Pause when the song playing ends.
    SongEnd,
    /// Pause when the list playing ends.
    ListEnd,
    /// 15 minutes more than what's left; while it fades, the volume comes back.
    AddQuarter,
    /// Turn it off; while it fades, the volume comes back.
    Off,
}

/// What the timer waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SleepKind {
    Time,
    ChapterEnd,
    SongEnd,
    ListEnd,
}

/// The running timer, sent when the bar or the tray needs to change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SleepState {
    pub kind: SleepKind,
    /// The minutes left, rounded up: at least 1.
    pub minutes: u32,
    /// The music is fading out.
    pub fading: bool,
    /// None while a length is missing. A known estimate can reach zero
    /// while the last song is still playing.
    pub left: Option<Duration>,
}

impl SleepState {
    pub fn can_extend(self) -> bool {
        more(self.left).is_some()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Off,
    At(Instant),
    // None means the final chapter. The player supplies the actual end,
    // including for an episode whose length is not yet known.
    Chapter(EntryId, Option<Duration>),
    SongEnd,
    ListEnd,
}

/// The controller's side of the timer.
#[derive(Debug, Default)]
pub(super) struct SleepTimer {
    mode: Mode,
    chapters: Arc<[Duration]>,
    /// The player was told to pause at the song's end (`Input::PauseAtEnd`).
    armed: bool,
    /// The fade turned the engine's volume down: it comes back by the next Play.
    quiet: bool,
    fading: bool,
    /// How long this fade lasts: the Fade out setting, or less when less was left as it
    /// started, so it always starts from the full volume.
    fade_span: Duration,
    /// The extension can become available within the same displayed minute.
    shown: Option<(SleepKind, u32, bool, bool)>,
    list: ListTime,
}

/// The listening time after the current song, until autoplay. Changing
/// listener, speeds or episode starts can change it without a queue edit.
#[derive(Debug, Default)]
struct ListTime {
    revision: u64,
    rules: u64,
    pace: Option<(u8, u64)>,
    index: usize,
    songs: usize,
    length: Duration,
    incomplete: bool,
}

impl ListTime {
    fn left(&mut self, player: &Player, usual: Option<u8>) -> (usize, Duration) {
        // Rooms at a shared pace play every entry at 1x without local starts.
        let pace = usual.map(|speed| (speed, player.episode_timing_revision()));
        let mut episodes = None;
        self.count(player.queue(), player.rules(), pace, |t| {
            if player.passes_over(t) {
                return None;
            }
            let mut length = t.duration.unwrap_or_default();
            let Some(mut speed) = usual else {
                return Some(length);
            };
            if t.video_type == VideoType::Episode {
                let (progress, resumed) = episodes.get_or_insert_with(|| {
                    (player.episode_progress(), std::collections::HashSet::new())
                });
                if let Some(at) = progress.position(&t.id).filter(|at| !at.is_zero()) {
                    // A shelf can round 10:50 down to 10 min. The recent card
                    // keeps the stream's length after the last listen.
                    if let Some(end) = progress
                        .recent
                        .iter()
                        .find(|card| card.id == t.id)
                        .and_then(|card| card.duration)
                        && (length.is_zero()
                            || length == Duration::from_secs(end.as_secs() / 60 * 60))
                    {
                        length = end;
                    }
                    // Finishing the first copy clears the saved start.
                    if progress.tracking.as_ref() != Some(&t.id)
                        && resumed.insert(t.id.clone())
                        && at < length
                    {
                        length -= at;
                    }
                }
                if let Some(rate) = t.podcast_id().and_then(|id| progress.speeds.get(id)) {
                    speed = *rate;
                }
            }
            Some(length.div_f64(f64::from(speed.max(25)) / 100.))
        })
    }

    fn count(
        &mut self,
        queue: &Queue,
        rules: u64,
        pace: Option<(u8, u64)>,
        length: impl FnMut(&Track) -> Option<Duration>,
    ) -> (usize, Duration) {
        let (_, index) = queue.all();
        if self.revision != queue.revision()
            || self.index != index
            || self.rules != rules
            || self.pace != pace
        {
            let upcoming = queue.upcoming();
            let list = &upcoming[..queue.autoplay_start().unwrap_or(upcoming.len())];
            let mut left = Self {
                revision: queue.revision(),
                rules,
                pace,
                index,
                ..Self::default()
            };
            for duration in list.iter().filter_map(length) {
                left.songs += 1;
                left.length += duration;
                left.incomplete |= duration.is_zero();
            }
            *self = left;
        }
        (self.songs, self.length)
    }
}

/// The minutes `left`, rounded up, at least 1: 24 min 1 s is "25 min".
pub fn minutes_left(left: Duration) -> u32 {
    u32::try_from(left.as_secs().div_ceil(60))
        .unwrap_or(u32::MAX)
        .max(1)
}

/// The volume's share (1 is the slider's, 0 silence) with `left` to go and a fade of
/// `fade`; `None` before the fade.
pub fn fade_level(left: Duration, fade: Duration) -> Option<f32> {
    (!fade.is_zero() && left < fade)
        .then(|| (left.as_secs_f32() / fade.as_secs_f32()).clamp(0.0, 1.0))
}

/// What's left of a song `length` long at `position`; `None` while its length isn't known,
/// which is no reason to fade it out at once.
fn song_left(length: Option<Duration>, position: Duration) -> Option<Duration> {
    Some(length?.saturating_sub(position))
}

/// Keep the chosen end unless a timed pause would give the listener more time.
fn more(left: Option<Duration>) -> Option<Duration> {
    let left = left?;
    (left < MOST).then(|| (left + MORE).min(MOST))
}

/// How long until a timer with `left` to go next needs the loop: the minutes shown change,
/// the fade (`fade` long) starts, or it ends; `FADE_STEP` while it `fading`.
pub fn next_wake(left: Duration, fade: Duration, fading: bool) -> Duration {
    if fading {
        return FADE_STEP.min(left);
    }
    let minute = Duration::from_secs(60);
    let next_minute = left.saturating_sub(minute * (minutes_left(left) - 1));
    let fade_start = left.checked_sub(fade).filter(|d| !d.is_zero());
    [Some(next_minute), fade_start, Some(left)]
        .into_iter()
        .flatten()
        .filter(|d| !d.is_zero())
        .min()
        .unwrap_or_default()
}

impl Controller {
    pub(super) fn sleep_action(&mut self, action: SleepAction) {
        log!("sleep timer: {action:?}");
        let now = Instant::now();
        let mode = match action {
            SleepAction::Minutes(m) => {
                Mode::At(now + Duration::from_secs(u64::from(m) * 60).min(MOST))
            }
            SleepAction::SongEnd => Mode::SongEnd,
            SleepAction::ListEnd => Mode::ListEnd,
            SleepAction::AddQuarter => {
                let Some(extended) = more(self.sleep_left(now)) else {
                    return;
                };
                Mode::At(now + extended)
            }
            SleepAction::Off => Mode::Off,
        };
        self.sleep_reset();
        self.sleep.mode = mode;
        self.sleep_check();
    }

    pub(super) fn sleep_chapter(&mut self, entry: EntryId, starts: Arc<[Duration]>) {
        let q = self.player.queue();
        if self.together.in_room()
            || q.current_id() != Some(entry)
            || !q
                .current()
                .is_some_and(|t| t.video_type == VideoType::Episode)
            || !(2..=128).contains(&starts.len())
            || !starts[0].is_zero()
            || !starts.windows(2).all(|pair| pair[0] < pair[1])
            || starts[starts.len() - 1] > Duration::from_secs(7 * 86400)
        {
            return;
        }
        self.sleep_reset();
        self.sleep.chapters = starts;
        self.sleep.mode = Mode::Chapter(entry, None);
        self.sleep_after_seek();
        self.sleep_check();
    }

    /// Retarget only a manual seek. Natural progress and silence skips
    /// crossing the armed cue should pause, not advance to the next cue.
    pub(super) fn sleep_after_seek(&mut self) {
        if let Mode::Chapter(entry, _) = self.sleep.mode {
            let at = self.player.position();
            // A whole-minute listing can end before the final cue. Keep
            // the cue and check it against the live length in sleep_left.
            let end = self.sleep.chapters.iter().copied().find(|&t| t > at);
            self.sleep.mode = Mode::Chapter(entry, end);
        }
    }

    /// When the loop must wake for the timer; `None` when it needn't (off, or a song's or
    /// list's end, which the ticks follow while it plays).
    pub(super) fn sleep_wake(&self) -> Option<Instant> {
        let Mode::At(end) = self.sleep.mode else {
            return None;
        };
        let now = Instant::now();
        let left = end.saturating_duration_since(now);
        Some(now + next_wake(left, self.sleep_fade(), self.sleep.fading))
    }

    /// Whether the ticks must follow a song's or list's end closely: it fades, or nearly.
    pub(super) fn sleep_follows_closely(&mut self) -> bool {
        matches!(
            self.sleep.mode,
            Mode::SongEnd | Mode::ListEnd | Mode::Chapter(..)
        ) && self
            .sleep_left(Instant::now())
            .is_some_and(|left| left <= self.sleep_fade() + 2 * SLOW_TICK)
    }

    /// Brings the timer up to date: run after everything the loop does. Pauses at its end,
    /// fades, sends the window what changed, and gives the volume back once the music plays
    /// again after a pause it made.
    pub(super) fn sleep_check(&mut self) {
        let playing = self.player.wants_play();
        if let ControlFlow::Break(news) = self.sleep.off_tick() {
            if self.sleep.quiet && playing {
                self.sleep_volume_back();
            }
            self.tell_window(news);
            return;
        }
        if let Mode::Chapter(entry, _) = self.sleep.mode
            && (self.player.queue().current_id() != Some(entry) || self.together.in_room())
        {
            self.sleep_done();
            return;
        }
        // The player paused at the song's end.
        if self.sleep.armed && !self.player.pauses_at_end() {
            self.sleep.armed = false;
            log!("sleep timer: paused at the end");
            self.sleep_done();
            self.together_paused_here();
            return;
        }
        let now = Instant::now();
        let known = self.sleep_left(now);
        // Unknown, it's far from a fade.
        let left = known.unwrap_or(Duration::MAX);
        match self.sleep.mode {
            Mode::At(end) if now >= end => {
                self.aside_over();
                if playing {
                    log!("sleep timer: pausing");
                    self.pause_here(Input::Toggle);
                } else {
                    // Paused by the room: it would play again with the host.
                    self.together_paused_here();
                }
                self.sleep_done();
                return;
            }
            Mode::Chapter(_, Some(end)) if self.player.position() >= end => {
                if playing {
                    self.pause_here(Input::Toggle);
                }
                self.sleep_done();
                return;
            }
            Mode::SongEnd | Mode::ListEnd | Mode::Chapter(..) => {
                let arm = self.sleep.mode != Mode::ListEnd || self.list_left().0 == 0;
                if arm != self.sleep.armed {
                    self.sleep.armed = arm;
                    self.feed(Input::PauseAtEnd(arm));
                }
            }
            _ => {}
        }
        if self.sleep.fading && !playing {
            // Play/Pause while it fades, or the host's: paused at once, and the timer has done
            // its job.
            self.sleep_done();
            self.together_paused_here();
            return;
        }
        if playing && !self.sleep.fading && fade_level(left, self.sleep_fade()).is_some() {
            // The fade starts from the full volume, over what's left when that's less than
            // the setting (a song's end picked in its last seconds).
            self.sleep.fade_span = left.max(Duration::from_millis(1));
            self.sleep.fading = true;
        }
        if self.sleep.fading {
            if left > self.sleep.fade_span {
                // Back before the fade (a seek back in the song): the volume comes back.
                self.sleep.fading = false;
                self.sleep_volume_back();
            } else {
                let level = fade_level(left, self.sleep.fade_span).unwrap_or(1.0);
                self.sleep.quiet = true;
                // The slider's value scaled: the engine's curve makes it an even fade.
                self.audio.set_volume(self.engine_volume() * level);
            }
        }
        self.push_sleep(known);
    }

    /// Stops the timer: the window's pill goes, and so does a pause at the song's end not
    /// used yet. A volume a fade turned down comes back with the next Play.
    fn sleep_done(&mut self) {
        self.recovery = None;
        self.sleep_reset_keeping_quiet();
        if self.sleep.quiet && self.player.wants_play() {
            self.sleep_volume_back();
        }
        self.push_sleep(None);
    }

    /// Before a new choice: no fade (the volume back), no pause at the song's end.
    fn sleep_reset(&mut self) {
        self.sleep_reset_keeping_quiet();
        if self.sleep.quiet {
            self.sleep_volume_back();
        }
    }

    fn sleep_reset_keeping_quiet(&mut self) {
        self.sleep.mode = Mode::Off;
        self.sleep.chapters = Default::default();
        self.sleep.fading = false;
        if std::mem::take(&mut self.sleep.armed) {
            self.feed(Input::PauseAtEnd(false));
        }
    }

    fn sleep_volume_back(&mut self) {
        self.sleep.quiet = false;
        self.audio.set_volume(self.engine_volume());
    }

    /// The Fade out setting.
    fn sleep_fade(&self) -> Duration {
        Duration::from_secs(u64::from(self.settings.sleep_fade))
    }

    fn list_left(&mut self) -> (usize, Duration) {
        let usual = (!self.together.at_room_pace()).then_some(self.settings.playback_speed);
        self.sleep.list.left(&self.player, usual)
    }

    /// Time left at the listening speed. A missing length keeps the chosen
    /// end but gives no estimate for a fade or an extension.
    fn sleep_left(&mut self, now: Instant) -> Option<Duration> {
        let length = self.player.queue().current().and_then(|t| t.duration);
        let song = || song_left(length, self.player.position());
        let song_time = match self.sleep.mode {
            Mode::Off => return None,
            Mode::At(end) => return Some(end.saturating_duration_since(now)),
            Mode::Chapter(_, Some(end)) if length.is_none_or(|d| end < d) => {
                end.saturating_sub(self.player.position())
            }
            Mode::Chapter(..) | Mode::SongEnd | Mode::ListEnd => song()?,
        };
        let mut left = song_time.div_f32(self.effective_speed().max(0.25));
        if self.sleep.mode == Mode::ListEnd {
            left += self.list_left().1;
            if self.sleep.list.incomplete {
                return None;
            }
        }
        Some(left)
    }

    /// Sends the window any visible change to the timer.
    fn push_sleep(&mut self, left: Option<Duration>) {
        let news = self.sleep.news(left);
        self.tell_window(news);
    }

    fn tell_window(&self, news: Option<UiEvent>) {
        if let Some(event) = news {
            (self.ui.events)(event);
        }
    }
}

impl SleepTimer {
    /// A tick while the timer is off: `Break` with what to tell the window, `Continue` while
    /// it runs.
    fn off_tick(&mut self) -> ControlFlow<Option<UiEvent>> {
        if self.mode != Mode::Off {
            return ControlFlow::Continue(());
        }
        // Turned off (Turn off, the tray, the setting): the window's pill goes.
        ControlFlow::Break(self.news(None))
    }

    /// Only changes to the countdown or its controls need a new event.
    fn news(&mut self, left: Option<Duration>) -> Option<UiEvent> {
        let state = match self.mode {
            Mode::Off => None,
            Mode::At(_) => Some(SleepKind::Time),
            Mode::Chapter(_, _) => Some(SleepKind::ChapterEnd),
            Mode::SongEnd => Some(SleepKind::SongEnd),
            Mode::ListEnd => Some(SleepKind::ListEnd),
        }
        .map(|kind| SleepState {
            kind,
            minutes: minutes_left(left.unwrap_or_default()),
            fading: self.fading,
            left,
        });
        let key = state.map(|s| (s.kind, s.minutes, s.fading, s.can_extend()));
        (key != self.shown).then(|| {
            self.shown = key;
            UiEvent::Sleep(state)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_without_a_length_has_no_time_left_to_fade_by() {
        let at = Duration::from_secs(30);
        assert_eq!(song_left(None, at), None);
        assert_eq!(
            song_left(Some(Duration::from_secs(200)), at),
            Some(Duration::from_secs(170))
        );
        assert_eq!(fade_level(Duration::MAX, Duration::from_secs(10)), None);
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn list_time_follows_moves_edits_and_the_autoplay_boundary() {
        use crate::controller::tests::track;

        let mut time = ListTime::default();
        let mut left =
            |queue: &Queue| time.count(queue, 0, None, |t| Some(t.duration.unwrap_or_default()));
        let mut queue = Queue::new();
        let mut unknown = track("b");
        unknown.duration = None;
        queue.replace(vec![track("a"), unknown, track("c")], 0, false);
        queue.append_continuation(vec![track("radio")]);
        assert_eq!(left(&queue), (2, secs(200)));
        queue.advance();
        assert_eq!(left(&queue), (1, secs(200)));
        queue.back(Duration::ZERO);
        assert_eq!(left(&queue), (2, secs(200)));
        queue.set_duration(|t| t.id.0 == "b", secs(120));
        assert_eq!(left(&queue), (2, secs(320)));
        queue.remove_items(&[1]);
        assert_eq!(left(&queue), (1, secs(120)));
        queue.advance();
        assert_eq!(left(&queue), (0, Duration::ZERO));
        queue.play_next_upcoming(&[0]);
        assert_eq!(left(&queue), (1, secs(200)));
        assert_eq!(
            time.count(&queue, 0, None, |_| panic!("counted an unchanged list")),
            (1, secs(200))
        );
    }

    /// The list's last song that will play is its end, whatever it's followed by and also
    /// when that changes while it plays.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn the_list_ends_at_its_last_song_that_will_play() {
        use crate::controller::tests::{offline, track};
        use featherplay_core::filters::ListenFilters;
        use featherplay_core::model::LikeStatus;

        let home = crate::test_home("sleep-list-end");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        let mut disliked = track("b");
        disliked.like = LikeStatus::Dislike;
        let mut explicit = track("c");
        explicit.explicit = true;
        c.player.handle(Input::PlayTracks {
            tracks: vec![track("a"), disliked, explicit],
            start: 0,
            radio: false,
        });
        c.sleep_action(SleepAction::ListEnd);
        assert!(!c.player.pauses_at_end(), "c still plays");
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(400)));
        c.player.handle(Input::SetFilters(ListenFilters {
            skip_explicit: true,
            ..ListenFilters::default()
        }));
        c.sleep_check();
        assert!(c.player.pauses_at_end());
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(200)));

        // The listed length can pass before the audio ends.
        c.settings.sleep_fade = 0;
        let now = std::time::SystemTime::now();
        c.player.handle(Input::Resolved {
            id: track("a").id,
            result: Ok(featherplay_core::player::StreamInfo {
                expires_at: now + secs(3600),
                duration: Some(secs(200)),
            }),
        });
        c.player.handle(Input::AudioStarted);
        c.player.handle(Input::Tick {
            position: secs(200),
            now,
            music_end: None,
        });
        c.sleep_check();
        assert_eq!(c.sleep.shown, Some((SleepKind::ListEnd, 1, false, true)));
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_finished_station_finishes_song_end_and_list_end_but_keeps_minutes() {
        use crate::controller::tests::{offline, track};
        use featherplay_core::live::LiveState;

        let live = |id: &str| {
            let mut t = track(id);
            t.video_type = VideoType::Live;
            t.duration = None;
            t
        };

        // SongEnd with a station followed by B: pause and reconnect keep it armed,
        // natural end consumes it so B plays on.
        let home = crate::test_home("sleep-live-song-end");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        c.player.handle(Input::PlayTracks {
            tracks: vec![live("station"), track("b"), track("c")],
            start: 0,
            radio: false,
        });
        c.player.handle(Input::AudioStarted);
        c.sleep_action(SleepAction::SongEnd);
        assert!(c.player.pauses_at_end());
        c.player.handle(Input::Live(LiveState::Reconnecting));
        c.sleep_check();
        assert_eq!(c.sleep.mode, Mode::SongEnd);
        assert!(c.player.pauses_at_end());
        c.player.handle(Input::Toggle);
        c.sleep_check();
        assert_eq!(c.sleep.mode, Mode::SongEnd);
        assert!(c.player.pauses_at_end());
        c.player.handle(Input::Toggle);
        c.player.handle(Input::AudioStarted);
        c.player.handle(Input::AudioEnded);
        c.sleep_check();
        assert_eq!(c.sleep.mode, Mode::Off);
        assert!(!c.player.pauses_at_end());
        assert_eq!(c.player.live(), Some(LiveState::Ended));

        // ListEnd with a station last: arms on the station and finishes when it ends.
        let home = crate::test_home("sleep-live-list-end");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        c.player.handle(Input::PlayTracks {
            tracks: vec![track("a"), live("station")],
            start: 0,
            radio: false,
        });
        c.sleep_action(SleepAction::ListEnd);
        assert!(!c.player.pauses_at_end());
        c.player.handle(Input::Next);
        c.player.handle(Input::AudioStarted);
        c.sleep_check();
        assert!(c.player.pauses_at_end());
        c.player.handle(Input::AudioEnded);
        c.sleep_check();
        assert_eq!(c.sleep.mode, Mode::Off);
        assert!(!c.player.pauses_at_end());

        // Minutes timer stays independent when a station ends.
        let home = crate::test_home("sleep-live-minutes");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        c.player.handle(Input::PlayTracks {
            tracks: vec![live("station"), track("b")],
            start: 0,
            radio: false,
        });
        c.player.handle(Input::AudioStarted);
        c.sleep_action(SleepAction::Minutes(15));
        c.player.handle(Input::AudioEnded);
        c.sleep_check();
        assert!(matches!(c.sleep.mode, Mode::At(_)));
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_chapter_timer_armed_before_resolve_keeps_the_last_minute_cue() {
        use crate::controller::tests::{offline, track};
        use featherplay_core::player::StreamInfo;
        use std::time::SystemTime;

        let home = crate::test_home("chapter-rounded");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        let mut t = track("episode");
        t.video_type = VideoType::Episode;
        t.duration = Some(secs(600));
        c.player.handle(Input::PlayTracks {
            tracks: vec![t.clone()],
            start: 0,
            radio: false,
        });
        let entry = c.player.queue().current_id().unwrap();
        c.sleep_chapter(entry, Arc::from([secs(0), secs(620)]));
        let now = SystemTime::now();
        c.player.handle(Input::Resolved {
            id: t.id,
            result: Ok(StreamInfo {
                expires_at: now + secs(3600),
                duration: Some(secs(650)),
            }),
        });
        c.sleep_check();
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(620)));
        c.player.handle(Input::AudioStarted);
        c.player.handle(Input::Tick {
            position: secs(621),
            now,
            music_end: None,
        });
        c.sleep_check();
        assert!(!c.player.wants_play());
        assert_eq!(c.sleep.mode, Mode::Off);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_saved_start_in_the_last_minute_counts_once_in_the_list() {
        use crate::controller::tests::{offline, track};

        let home = crate::test_home("sleep-same-episode");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        let mut episode = track("twice");
        episode.video_type = VideoType::Episode;
        c.player.restore_episode_marks(
            serde_json::from_value(serde_json::json!([{
                "owner": "signed-out", "id": "twice", "position_ms": 620000
            }]))
            .unwrap(),
        );
        episode.duration = Some(secs(600));
        c.player.handle(Input::PlayTracks {
            tracks: vec![track("song"), episode.clone(), episode.clone()],
            start: 0,
            radio: false,
        });
        c.sync_episode_owner();
        assert_eq!(c.list_left(), (2, secs(1200)));
        episode.duration = Some(secs(650));
        c.player.supply_episode_cards(&[episode]);
        assert_eq!(c.list_left(), (2, secs(30 + 650)));
        c.player.handle(Input::Next);
        assert_eq!(c.list_left(), (1, secs(650)));
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn adding_time_cannot_shorten_a_long_show_or_replace_its_end() {
        use crate::controller::tests::{offline, track};

        let home = crate::test_home("sleep-long-list");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        let episode = |id| Track {
            video_type: VideoType::Episode,
            duration: Some(secs(7 * 3600)),
            ..track(id)
        };
        c.player.handle(Input::PlayTracks {
            tracks: vec![track("song"), episode("first"), episode("second")],
            start: 0,
            radio: false,
        });
        c.sleep_action(SleepAction::ListEnd);
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(50_600)));
        c.sleep_action(SleepAction::AddQuarter);
        assert_eq!(c.sleep.mode, Mode::ListEnd);
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(50_600)));

        // A missing length is not a zero-minute episode.
        let mut later = episode("later");
        later.duration = None;
        c.player.handle(Input::PlayTracks {
            tracks: vec![track("song"), later],
            start: 0,
            radio: false,
        });
        c.sleep_action(SleepAction::ListEnd);
        c.sleep_action(SleepAction::AddQuarter);
        assert_eq!(c.sleep.mode, Mode::ListEnd);
        assert_eq!(c.sleep_left(Instant::now()), None);
        assert!(!c.player.pauses_at_end());
        c.player.handle(Input::SetRefused(track("later").id, true));
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(200)));

        // A stale press arriving after Turn off must not start a new timer.
        c.sleep_action(SleepAction::Off);
        c.sleep_action(SleepAction::AddQuarter);
        assert_eq!(c.sleep.mode, Mode::Off);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn list_time_and_add_quarter_follow_the_speed_of_each_show_and_song() {
        use crate::controller::tests::{offline, track};
        use featherplay_core::model::{EpisodeRef, PlaylistId, ShowRef};

        let home = crate::test_home("sleep-show-speed");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        c.player.restore_episode_marks(
            serde_json::from_str(r#"[{"owner":"signed-out","id":"later","position_ms":30000}]"#)
                .unwrap(),
        );
        let mut episode = track("episode");
        let id = PlaylistId("MPSPPLshow".into());
        episode.video_type = VideoType::Episode;
        episode.duration = Some(secs(120));
        episode.episode = Some(Arc::new(EpisodeRef {
            show: Some(Arc::new(ShowRef {
                id: id.clone(),
                title: "Show".into(),
                thumbnail: None,
            })),
            date: None,
        }));
        let mut music = track("song");
        music.duration = Some(secs(3600));
        c.player.handle(Input::PlayTracks {
            tracks: vec![episode.clone(), music],
            start: 0,
            radio: false,
        });
        c.sync_episode_owner();
        let entry = c.player.queue().current_id();
        for speed in [Some(93), Some(107), None] {
            c.action(crate::controller::Action::PreviewSpeed(entry, speed));
            assert_eq!(
                c.playback_prefs().speed_percent,
                u16::from(speed.unwrap_or(100))
            );
            assert_eq!(c.player.show_speed(), None);
            assert_eq!(c.settings.playback_speed, 100);
        }
        assert!(c.player.set_show_speed(&id, Some(200)));
        c.sync_show_speed();
        c.sleep_action(SleepAction::ListEnd);
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(3660)));
        let before = Instant::now();
        c.sleep_action(SleepAction::AddQuarter);
        let Mode::At(end) = c.sleep.mode else {
            panic!("expected a wall timer")
        };
        assert!((before + secs(4560)..=Instant::now() + secs(4560)).contains(&end));

        episode.id = track("later").id;
        let later = episode.id.clone();
        c.player.handle(Input::Enqueue(vec![episode]));
        c.sleep_action(SleepAction::ListEnd);
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(3705)));
        let edit = c.player.mark_episode(later, true).unwrap();
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(3720)));
        assert!(c.player.undo_episode(edit));
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(3705)));
        assert!(c.player.set_show_speed(&id, Some(93)));
        c.sync_show_speed();
        let expected = 3600. + 210. / 0.93;
        assert!((c.sleep_left(Instant::now()).unwrap().as_secs_f64() - expected).abs() < 0.001);
        assert!(c.player.set_show_speed(&id, Some(50)));
        c.sync_show_speed();
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(4020)));
        c.player.handle(Input::Next);
        c.sync_show_speed();
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(3780)));
        c.settings.playback_speed = 150;
        c.sync_show_speed();
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(2580)));
        c.player.set_episode_owner(Some("2"));
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(2480)));
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn episode_sleep_follows_seeks_fades_and_cancels_when_another_entry_plays() {
        use crate::controller::tests::{offline, track};
        use featherplay_core::model::{EpisodeRef, PlaylistId, ShowRef};
        use featherplay_core::player::StreamInfo;
        use std::time::SystemTime;
        let home = crate::test_home("chapter-end");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        c.settings.sleep_fade = 5;
        let mut t = track("episode");
        let id = PlaylistId("MPSPPLshow".into());
        t.video_type = VideoType::Episode;
        t.episode = Some(
            EpisodeRef {
                show: Some(
                    ShowRef {
                        id: id.clone(),
                        title: "Show".into(),
                        thumbnail: None,
                    }
                    .into(),
                ),
                date: None,
            }
            .into(),
        );
        c.player.handle(Input::PlayTracks {
            tracks: vec![t.clone(), t.clone(), track("song")],
            start: 0,
            radio: false,
        });
        c.sync_episode_owner();
        let entry = c.player.queue().current_id().unwrap();
        let now = SystemTime::now();
        c.player.handle(Input::Resolved {
            id: t.id.clone(),
            result: Ok(StreamInfo {
                expires_at: now + secs(3600),
                duration: Some(secs(200)),
            }),
        });
        c.player.handle(Input::AudioStarted);
        let cues: Arc<[Duration]> = Arc::from([secs(0), secs(30), secs(90)]);
        c.sleep_chapter(entry, Arc::from([secs(0), secs(10), secs(10)]));
        assert_eq!(c.sleep.mode, Mode::Off);
        c.sleep_chapter(entry, cues.clone());
        assert_eq!(c.sleep_wake(), None);
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(30)));
        let source = Arc::new(c.ui.catalog.source());
        let change = |entry| {
            crate::controller::Action::ShowSpeed(entry, id.clone(), Some(150), source.clone())
        };
        c.action(change(c.player.queue().next_entry()));
        assert_eq!(c.player.show_speed(), None);
        c.action(change(entry));
        assert_eq!(c.player.show_speed(), Some(150));
        assert_eq!(c.shown_state.as_ref().unwrap().speed, 1.5);
        assert_eq!(c.sleep_left(Instant::now()), Some(secs(20)));
        assert_eq!(c.playback_prefs().speed_percent, 150);
        c.feed(Input::SeekTo(secs(120)));
        c.sleep_check();
        assert_eq!(c.sleep.mode, Mode::Chapter(entry, None));
        assert!(c.player.pauses_at_end());
        c.feed(Input::SeekTo(secs(87)));
        c.sleep_check();
        assert!(c.sleep.fading);
        c.feed(Input::SeekTo(secs(7)));
        c.sleep_check();
        assert!(!c.sleep.fading && !c.sleep.quiet);
        c.player.handle(Input::Tick {
            position: secs(31),
            now: now + secs(1),
            music_end: None,
        });
        c.sleep_check();
        assert!(!c.player.wants_play());
        assert!(!c.player.pauses_at_end());
        assert_eq!(c.sleep.mode, Mode::Off);
        c.sleep_chapter(entry, cues.clone());
        c.feed(Input::Next);
        c.sleep_check();
        assert_ne!(c.player.queue().current_id(), Some(entry));
        assert_eq!(c.sleep.mode, Mode::Off);
        c.sleep_chapter(entry, cues.clone());
        assert_eq!(c.sleep.mode, Mode::Off);
        let second = c.player.queue().current_id().unwrap();
        c.player.handle(Input::Resolved {
            id: t.id,
            result: Ok(StreamInfo {
                expires_at: now + secs(3600),
                duration: Some(secs(200)),
            }),
        });
        c.player.handle(Input::AudioStarted);
        c.feed(Input::SeekTo(secs(150)));
        c.sleep_chapter(second, cues);
        assert!(c.player.pauses_at_end());
        c.feed(Input::AudioEnded);
        c.sleep_check();
        assert_eq!(c.sleep.mode, Mode::Off);
        assert!(!c.player.wants_play());
        assert_eq!(c.player.queue().current().unwrap().id.0, "song");
        assert_eq!(c.shown_state.as_ref().unwrap().speed, 1.);
        assert_eq!(c.effective_speed(), 1.);
        assert_eq!(c.settings.playback_speed, 100);
        assert_eq!(c.playback_prefs().speed_percent, 100);
    }

    #[test]
    fn the_minutes_left_round_up() {
        assert_eq!(minutes_left(secs(24 * 60)), 24);
        assert_eq!(minutes_left(secs(24 * 60 + 1)), 25);
        assert_eq!(minutes_left(secs(3)), 1);
        assert_eq!(minutes_left(Duration::ZERO), 1);
    }

    #[test]
    fn the_volume_fades_over_the_last_seconds_only() {
        assert_eq!(fade_level(secs(21), secs(20)), None);
        assert_eq!(fade_level(secs(10), secs(20)), Some(0.5));
        assert_eq!(fade_level(Duration::ZERO, secs(20)), Some(0.0));
        assert_eq!(fade_level(secs(5), Duration::ZERO), None, "no fade");
    }

    #[test]
    fn more_time_stops_at_twelve_hours() {
        assert_eq!(more(Some(secs(10 * 60))), Some(secs(25 * 60)));
        assert_eq!(more(Some(secs(12 * 3600 - 60))), Some(secs(12 * 3600)));
        for left in [None, Some(MOST), Some(secs(50_600)), Some(Duration::MAX)] {
            assert_eq!(more(left), None);
        }

        let mut timer = SleepTimer {
            mode: Mode::ListEnd,
            ..Default::default()
        };
        for (left, enabled) in [(MOST, false), (MOST - secs(1), true)] {
            let Some(UiEvent::Sleep(Some(state))) = timer.news(Some(left)) else {
                panic!("the button didn't update with {left:?} left");
            };
            assert_eq!(state.minutes, 720);
            assert_eq!(state.can_extend(), enabled);
        }
        assert!(timer.news(Some(MOST - secs(2))).is_none());
    }

    #[test]
    fn the_loop_wakes_once_a_minute_then_for_the_fade_and_the_end() {
        // 24 min 30 s: "25 min" until 24 min are left.
        assert_eq!(next_wake(secs(24 * 60 + 30), secs(20), false), secs(30));
        assert_eq!(next_wake(secs(24 * 60), secs(20), false), secs(60));
        // The last minute: the fade's start, then its steps.
        assert_eq!(next_wake(secs(50), secs(20), false), secs(30));
        assert_eq!(next_wake(secs(15), secs(20), true), FADE_STEP);
        // No fade: the end.
        assert_eq!(next_wake(secs(50), Duration::ZERO, false), secs(50));
    }

    #[test]
    fn turned_off_the_window_is_told_once() {
        let mut timer = SleepTimer {
            mode: Mode::At(Instant::now() + secs(15 * 60)),
            ..SleepTimer::default()
        };
        assert!(matches!(
            timer.news(Some(secs(15 * 60))),
            Some(UiEvent::Sleep(Some(_)))
        ));
        assert!(timer.off_tick().is_continue(), "running, the tick goes on");

        // Turn off, the tray or the setting.
        timer.mode = Mode::Off;
        assert!(
            matches!(
                timer.off_tick(),
                ControlFlow::Break(Some(UiEvent::Sleep(None)))
            ),
            "the window kept the time left"
        );
        assert!(
            matches!(timer.off_tick(), ControlFlow::Break(None)),
            "the window was told again"
        );
    }
}
