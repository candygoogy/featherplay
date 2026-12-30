//! What moves in Mini, and its own clock. The state it is drawn from changes a
//! few times in a song. In between, only live values are set.

use std::cell::{Cell, OnceCell};

use featherplay_core::model::LikeStatus;
use rune::{Live, LiveText, Tx, WakeKey};

use super::cover::{Picture, Sleeves};
use super::seek;
use super::volume::Volume;
use super::{Frame, Layout};
use crate::controls::order::{Drawn, Order};
use crate::controls::{Playing, Way};
use crate::lyrics::MiniLines;
use crate::lyrics::page::{Inks, Page, Place, Stage};
use crate::ui::motion::{Followers, Motion, Swell, Trail, speed};
use crate::ui::parts::slide::{self, Slide};
use crate::ui::small::{self, Clock, RISE, Start, Turn};
use crate::ui::times::moment;

const TIME: WakeKey = WakeKey::new(u64::from_be_bytes(*b"mini-sec"));
/// The words come when there is this much of the room for them.
const AFTER: f32 = 0.25;
const LEAST: f32 = 0.002;

/// Where everything is, for the formulas in a view.
#[derive(Clone, Copy)]
pub(super) struct At {
    /// How far the window is there.
    pub open: f32,
    pub tools: f32,
    pub play: f32,
    pub name: f32,
    /// How much of the room for the words is there, and of themselves.
    pub room: f32,
    pub words: f32,
    pub volume: [f32; 2],
    pub level: f32,
    pub off: f32,
    pub order: Drawn,
    /// How far the next song's colour is.
    pub way: Way,
}

#[derive(Default)]
pub(super) struct Moves {
    pub followers: Followers<At>,
    /// A frame has been told of. Until then everything is where it belongs.
    began: bool,
    open: Swell,
    tools: Swell,
    play: Swell,
    order: Order,
    name: Trail,
    /// The room for the words. They come and go with it, and turn round.
    room: Swell,
    /// The desktop's material lies behind the whole window, as the view found.
    pub glass: Cell<bool>,
    /// The room is there at once, and only the words fade.
    whole: bool,
    turn: Turn,
    pub sleeves: Sleeves,
    pub volume: Volume,
    pub seek: Slide,
    pub elapsed: OnceCell<LiveText>,
    /// The song that a seek lands in and how long it is, and the one the line
    /// was grabbed for.
    lands: Option<(Playing, u64)>,
    scrub: Option<Playing>,
    pub jump: Option<Playing>,
    /// How the song was rated that a pointer went down on.
    pub pressed: Option<(Playing, LikeStatus)>,
    second: Option<u64>,
    pub clock: Clock,
    /// The pointer is over the window, a finger was, or the keyboard is in it.
    pub inside: bool,
    pub touched: bool,
    pub within: bool,
    pub page: Page,
    made: Option<MiniLines>,
    song: Option<String>,
}

impl Moves {
    /// Nothing is drawn yet: everything opens from here.
    #[cfg(not(feature = "probe"))]
    pub(super) fn begin(&mut self) {
        self.began = true;
    }

    /// The window comes back and was never meant to go: it is there at once.
    #[cfg(not(feature = "probe"))]
    pub(super) fn stand(&mut self, tx: &Tx) {
        self.began = true;
        self.open.step(true, 0., tx.into(), false);
    }

    pub(super) fn at(&self) -> At {
        if !self.began {
            return At {
                open: 1.,
                tools: 1.,
                room: 1.,
                words: 1.,
                ..self.values()
            };
        }
        self.values()
    }

    /// Whether any of the window is still to be seen.
    #[cfg(feature = "probe")]
    pub(super) fn shown(&self) -> bool {
        self.began && self.open.value() > 0.
    }

    fn values(&self) -> At {
        let (volume, level, off) = self.volume.at();
        let room = self.room.value();
        let (room, words) = if self.whole {
            (f32::from(self.roomy()), room)
        } else {
            (room, ((room - AFTER) / (1. - AFTER)).max(0.))
        };
        At {
            open: self.open.value(),
            tools: self.tools.value(),
            play: self.play.value(),
            name: self.name.value(),
            room,
            words,
            volume,
            level,
            off,
            order: self.order.drawn(self.turn.song()),
            way: self.turn.way(),
        }
    }

    /// Whether there is any room for the words, or will be.
    pub(super) fn roomy(&self) -> bool {
        self.room.open() || self.room.value() > 0.
    }

    /// The words, which stay until their room is gone.
    pub(super) fn words(&self) -> Option<&MiniLines> {
        self.made.as_ref()
    }

    fn moving(&self) -> bool {
        [self.open, self.tools, self.play, self.room]
            .iter()
            .any(|s| s.moving())
            || self.turn.leaves().is_some()
            || self.order.moving()
            || self.name.moving()
            || self.sleeves.moving()
            || self.volume.moving()
    }

    /// The colour of the last song, while it is still seen.
    pub(super) fn leaves(&self) -> Option<&Start> {
        self.turn.leaves()
    }

    /// The elapsed time, or where a drag would go.
    pub(super) fn said(&self, frame: &Frame, now_ms: u64) -> String {
        if frame.track.is_none() {
            return String::new();
        }
        let (end, ms) = if self.seek.held() {
            let end = frame.landing();
            (end, seek::place(self.seek.at(), end))
        } else {
            (frame.end(), slide::told(now_ms as f64) as u64)
        };
        moment(if end > 0 { ms.min(end) } else { ms })
    }

    /// The line is in the hand now, for the song that it leads into.
    pub(super) fn grab(&mut self) {
        self.scrub = self.lands.as_ref().map(|(id, _)| id.clone());
    }

    /// How long that song is.
    pub(super) fn lands_in(&self) -> u64 {
        self.lands.as_ref().map_or(0, |(_, end)| *end)
    }

    fn song(&mut self, frame: &Frame, picture: &Picture, jump: bool, tx: &mut Tx) -> bool {
        let now = tx.clock();
        let id = frame.id().map(|id| id.0.clone());
        let moves = !jump && !frame.reduced;
        if self.song != id {
            self.song = id;
            if moves {
                self.name.jump(0.);
                self.name.push(RISE * frame.side, now);
                self.name.go(0., speed::MOVE, now);
            }
        }
        // A drag ends with the song that it was for.
        self.lands.clone_from(&frame.lands);
        if self.seek.held() && self.scrub.as_ref() != self.lands.as_ref().map(|(id, _)| id) {
            self.seek.let_go();
        }
        self.name.step(now);
        let from = if moves { frame.side } else { 0. };
        self.sleeves.side = frame.layout.cover;
        let shown = self.sleeves.show(picture, from, tx);
        self.sleeves.step(now) || shown
    }

    /// The seek line and the time beside it.
    fn time(&mut self, frame: &Frame, clock: f64, tx: &mut Tx) -> bool {
        let end = frame.end() as f64;
        let ms = if end > 0. { clock.min(end) } else { clock };
        if !self.seek.held() {
            self.seek
                .set(if end > 0. { (ms / end) as f32 } else { 0. }, &[]);
        }
        let said = self.said(frame, ms as u64);
        let second = (slide::told(ms) / 1000.) as u64;
        let ticked = self.second.replace(second) != Some(second);
        if let Some(live) = self.elapsed.get().filter(|_| ticked || self.seek.held()) {
            live.set(said.as_str());
        }
        match self.clock.speed.filter(|_| end <= 0. || ms < end) {
            Some(speed) => {
                // Without an end there is no line, only the seconds.
                let pixels = if end > 0. {
                    frame.line().1 * tx.scale()
                } else {
                    0.
                };
                let wait = slide::next_step(ms, end, pixels, speed);
                tx.wake_at_key(TIME, tx.clock() + wait);
            }
            None => tx.cancel_wake(TIME),
        }
        // The line's value tells the time to whoever listens to it.
        ticked && (tx.focused() == Some("mini-seek") || tx.assistive_technology())
    }

    fn lines(&mut self, frame: &Frame, open: bool, clock: f64, jump: bool, tx: &mut Tx) -> bool {
        self.whole = self.glass.get() || frame.reduced;
        let had = self.roomy();
        let pace = if self.whole {
            speed::REVEAL
        } else {
            speed::MOVE
        };
        (self.room).step(frame.stage.is_some(), pace, (&*tx).into(), !jump);
        let turned = had != self.roomy();
        let Some(lines) = &frame.stage else {
            // They stand still on their way out.
            self.page.sleep(tx);
            if !self.roomy() && self.made.take().is_some() {
                self.page.forget();
            }
            return turned;
        };
        if frame.track.is_none() {
            if self.made.take().is_some() {
                self.page.forget();
            }
            self.page.sleep(tx);
            return turned;
        }
        if self.made.as_ref() != Some(lines) {
            self.page.show(lines.body());
            self.made = Some(lines.clone());
        }
        let [ink, ink2, ink3] = frame.tone.lyrics;
        let forced = frame.theme.high_contrast || frame.theme.system;
        let halo = if frame.theme.dark {
            [ink.alpha(0.42), ink2.alpha(0.64)]
        } else {
            crate::song::pale()
        };
        let inks = Inks {
            voice: ink,
            name: ink,
            pale: !frame.theme.dark,
            ahead: ink2,
            near: ink3,
            soft: ink3,
            softer: ink3,
            read: ink3,
            quiet: ink2,
            halo: (!forced).then_some(halo),
        };
        let stage = Stage {
            inks: &inks,
            place: place(frame.layout),
            drive: Motion::default(),
            open: None,
            over: None,
            // The overlay has its own clock. Count from when the frame
            // was sent, including time already spent in the queue.
            due: (self.clock.since + frame.lyrics_delay) * 1000.,
            side: frame.side,
            reduced: frame.reduced,
            raised: 0.,
            pair: false,
            effects: lines.effects,
            romanized: lines.extras[0],
            translated: lines.extras[1],
            seen: open,
            position_ms: clock,
            running: self.clock.speed.is_some(),
            playing: frame.playing,
            speed: self.clock.speed.unwrap_or(1.),
            act: lines.act,
        };
        self.page.poll(&stage, tx) || turned
    }

    /// Move everything on. `open` is false while the window goes away. Whether
    /// the view changed.
    pub(super) fn poll(
        &mut self,
        frame: &Frame,
        picture: &Picture,
        open: bool,
        tx: &mut Tx,
    ) -> bool {
        let now = tx.clock();
        self.began = true;
        // What a window opens with is there at once.
        let jump = self.turn.fresh();
        let clock = self.clock.at(now);
        small::reveal(&mut self.open, open, (&*tx).into());
        let plain = frame.look.edge.is_some() || jump;
        let mut dirty = (self.turn).poll(
            (frame.tone, frame.pace),
            plain,
            frame.reduced,
            (&*tx).into(),
        );
        dirty |= self.song(frame, picture, jump, tx);
        dirty |= self.volume.poll(frame, jump, frame.reduced, tx);
        let tools = (self.inside || self.within || self.touched) && !self.volume.open();
        self.tools
            .step(tools, speed::TOUCH, (&*tx).into(), !frame.reduced);
        let plays = frame.playing && frame.track.is_some();
        self.play
            .step(plays, speed::MARK, (&*tx).into(), !jump && !frame.reduced);
        self.order.step(
            frame.order,
            crate::controls::order::is_episode(frame.track.as_deref()),
            (&*tx).into(),
            !jump,
            frame.reduced,
        );
        dirty |= self.time(frame, clock, tx);
        dirty |= self.lines(frame, open, clock, jump, tx);
        self.followers.at(&self.values());
        if self.moving() {
            tx.wake_after(std::time::Duration::ZERO);
        }
        dirty || jump
    }

    /// The opacity of what comes up with its box.
    pub(super) fn risen(
        &self,
        at: &At,
        read: fn(&At) -> f32,
        rise: f32,
    ) -> (Live<f32>, Live<[f32; 2]>) {
        let ink = self.followers.live(at, move |at| read(at).clamp(LEAST, 1.));
        let way = self
            .followers
            .live(at, move |at| [0., rise * (1. - read(at))]);
        (ink, way)
    }
}

/// Where the words lie, in the box that is theirs.
pub(super) fn place(layout: Layout) -> Place {
    let top = layout.art[0];
    let sung = 56. + 12. * layout.fraction;
    let h = layout.words - top;
    Place {
        window: [layout.width, layout.deck + layout.words],
        x: 0.,
        y: top,
        w: layout.width,
        h,
        pads: [top; 2],
        size: 16. + layout.fraction * 3.,
        hold: (sung - top) / h,
        row: true,
        ends: [4., sung + 11. - top],
        dock: [8., layout.words - 52.],
        blur: [0.; 2],
        middle: false,
        pair: None,
    }
}
