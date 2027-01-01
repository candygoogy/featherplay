//! The transport, current track and Now playing page share the controller's projection.

mod bar;
mod beside;
pub(crate) use bar::{
    Lit, Place, bar, cover_middle, cover_slot, foot, measured, outer, page_end, page_stop, place,
    play_middle, queue_middle,
};
mod cover;
pub(crate) use cover::{
    BARE, Slip, home_cover, home_fields, pending as pending_cover, poll as poll_cover,
    view as playing_cover,
};
mod flow;
mod light;
pub(crate) use flow::{Flow, Pace, Run, Way, poll as poll_colours};
#[cfg(all(test, feature = "probe"))]
pub(crate) use light::on_page;
pub(crate) use light::{Tones, even, own, tone};
mod more;
mod now_playing;
pub(crate) mod order;
#[cfg(all(test, feature = "probe"))]
pub(crate) use now_playing::metadata_ready;
pub(crate) use now_playing::{artist_photo, release};
mod panels;
pub(crate) use panels::speed_label;
#[cfg(feature = "probe")]
pub(crate) fn listening_panel(s: &mut State, speed: bool) {
    let choice = if speed {
        panels::Panel::Speed
    } else {
        panels::Panel::Sleep
    };
    panels::open(s, choice, "more");
}
#[cfg(all(test, feature = "probe"))]
mod parity;
#[cfg(all(test, feature = "probe"))]
pub(crate) use panels::toggle_more;
pub(crate) use panels::{active_speaker, network_speakers, pick_device, pick_speaker};
pub(crate) use panels::{close as close_panel, play_on, popup};
mod sliders;
pub(crate) use sliders::{
    Turned, flush_volume, shows as volume_shows, step as step_volume, turned as turn_volume,
    wheel_step,
};
pub(crate) use volume::speaker;
mod visualizer;
#[cfg(all(test, feature = "probe"))]
pub(crate) use visualizer::listens;
mod volume;
mod words;
pub(crate) use words::{failed, stream_format, why_order};

use std::cell::{Cell, OnceCell};
use std::mem::discriminant;
use std::sync::Arc;

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{SleepState, SpeakersState, UiEvent};
use featherplay_core::model::{ArtistRef, LikeStatus, Track, TrackId};
use featherplay_core::queue::EntryId;
use rune::live::LiveValue;
use rune::{El, Live, LiveShape, LiveText, Shape, Tx};

use crate::State;
use crate::ui::motion::{self, Followers, Swell, Trail};
use crate::ui::parts::pop::Aimed;
use crate::ui::parts::slide::Slide;

#[derive(Default)]
pub(crate) struct Controls {
    releases: now_playing::Releases,
    cover: cover::Sleeves,
    pub(crate) names: cover::Names,
    morph_play: bool,
    /// Play into Pause and back.
    play: Swell,
    /// The heart as it fills, and the song it is for.
    like: Swell,
    liked: Option<TrackId>,
    /// What follows the moves in the last view of the bar.
    followers: Followers<Moves>,
    pub(crate) flow: Flow,
    light: light::Light,
    /// Rune has one help look for the whole window. Only the bar and Up next are lit.
    bar_tip: bool,
    pub(crate) queue_tip: Cell<bool>,
    /// Where the cover and Shuffle are along the bar, from the last view.
    along: Cell<[f32; 2]>,
    order: order::Order,
    /// What stands beside the artist, on its way.
    beside: Box<beside::Way>,
    /// How wide the window was in the last view of the bar.
    window: Cell<f32>,
    /// The line on its way to another place.
    run: sliders::Run,
    /// The song a drag on the seek line began in.
    scrub: Option<Playing>,
    seek: Slide,
    /// When the line moves on by a pixel.
    seek_due: Option<f64>,
    /// The time beside the line, which runs on without a new view.
    clock: OnceCell<LiveText>,
    /// The second it shows.
    second: Cell<Option<u64>>,
    volume: Slide,
    /// Its knob, on the way to a level that no hand holds it at.
    level: Trail,
    /// How far it is off: the speaker's waves, its cross and the hollow knob.
    off: Swell,
    /// How far a hand has taken the knob.
    taken: Swell,
    volume_popup: volume::Popup,
    more_volume: Slide,
    fine: panels::fine::Fine,
    silences: Vec<featherplay_controller::controller::Mark>,
    volume_hint: sliders::VolumeHint,
    /// The level a drag began at, and whether it was off by Mute.
    volume_drag: Option<sliders::Before>,
    /// The same for a drag in another window of the app.
    far_drag: Option<sliders::Before>,
    volume_wake: Option<f64>,
    unmuted: Option<f32>,
    /// Off by Mute, rather than turned down to nothing.
    silenced: bool,
    panel: Option<panels::Open>,
    last_panel: Option<Box<panels::Closing>>,
    pop: crate::ui::parts::pop::Pop,
    /// The song that could not be played.
    failed: Option<TrackId>,
    /// Something changed that the bar may have to tell.
    news: bool,
    told_song: Option<TrackId>,
    told_word: String,
    sleep: Option<SleepState>,
    sleep_at: String,
    speakers: Option<SpeakersState>,
    speaker_ui: panels::SpeakerUi,
    visualizer: visualizer::Visualizer,
}

/// What moves in the bar without a new view, each from 0 to 1.
#[derive(Clone, Copy, PartialEq)]
struct Moves {
    play: f32,
    like: f32,
    /// The capsule's size, and what it holds.
    volume: [f32; 2],
    off: f32,
    /// The volume, as its waves show it.
    level: f32,
    order: order::Drawn,
    /// How far the words are gone that go, and the rest at its place.
    beside: [f32; 2],
}

impl Controls {
    /// Whether the song's colours are on their way through the bar.
    pub(crate) fn colours_move(&self) -> bool {
        self.light.moving()
    }

    fn moves(&self) -> Moves {
        Moves {
            play: self.play.value(),
            like: self.like.value(),
            volume: self.volume_popup.opening().at(),
            off: self.off.value(),
            level: self.level.value(),
            order: self.order.drawn(self.light.song()),
            beside: self.beside.at(),
        }
    }

    fn shape(&self, draw: impl Fn(&Moves, Shape) -> Shape + 'static) -> LiveShape {
        self.followers.shape(&self.moves(), draw)
    }

    fn live<T: LiveValue>(&self, value: impl Fn(&Moves) -> T + 'static) -> Live<T> {
        self.followers.live(&self.moves(), value)
    }
}

pub(crate) fn busy(s: &State) -> bool {
    s.controls.panel.is_some() || s.controls.scrub.is_some() || s.controls.volume_drag.is_some()
}

/// Escape gives a drag up, or else closes the volume's capsule.
pub(crate) fn let_go(s: &mut State, tx: &mut rune::Tx) -> bool {
    sliders::let_go(s) || volume::escape(s, tx)
}

/// A press anywhere in the window.
pub(crate) fn pressed(s: &mut State, at: [f32; 2]) {
    volume::pressed(s, at);
}

/// One of the bar's menus or panels is open.
pub(crate) fn opened(s: &State) -> bool {
    s.controls.panel.is_some()
}

fn visible(s: &State) -> bool {
    !s.hidden && !crate::account::pending(s) && crate::lyrics::controls_visible(s)
}

pub(crate) fn poll(s: &mut State, tx: &mut rune::Tx, clock_due: Option<f64>) -> bool {
    // The controller acknowledges a toggle on a later poll. Rune normally
    // snaps changes on frames without input, including a media-key toggle.
    let flips = std::mem::take(&mut s.controls.morph_play) && visible(s);
    if flips {
        tx.animated();
    }
    let was = s.controls.moves();
    let playing = crate::imports::bar(s).is_some()
        || (s.player.as_deref()).is_some_and(|p| p.current.is_some() && p.playing);
    let turns = visible(s) && (flips || s.controls.play.moving());
    s.controls
        .play
        .step(playing, motion::speed::MARK, (&*tx).into(), turns);
    let likes = like(s, (&*tx).into());
    now_playing::poll(s);
    words::poll(s, tx);
    sliders::poll(s, tx, clock_due);
    panels::fine::preview(s);
    let dirty = visualizer::poll(s, tx) | sliders::poll_hint(s, tx) | volume::poll(s, tx);
    let dirty = dirty | beside::poll(s, tx);
    let shuffled = order::poll(s, tx);
    let along = s.controls.along.get();
    light::poll(s, tx, along, shuffled);
    let moves = s.controls.moves();
    if moves != was {
        s.controls.followers.at(&moves);
    }
    let (open, reduced) = (s.controls.panel.is_some(), s.wheel.reduced.get());
    let gone = s.controls.pop.poll(open, tx, reduced, s.art.unseen);
    if open && !s.controls.pop.turning() {
        s.controls.last_panel = None;
    }
    let c = &s.controls;
    let volume =
        c.volume_popup.opening().moving() || c.level.moving() || c.off.moving() || c.taken.moving();
    let song = c.light.moving() || c.order.moving() || c.run.moving() || c.beside.moving();
    if likes || c.play.moving() || volume || song {
        tx.wake_after(std::time::Duration::ZERO);
    }
    dirty | gone
}

/// The heart fills from inside, but not for the next song. True while it does.
fn like(s: &mut State, tick: motion::Tick) -> bool {
    let track = s.current();
    let on = track.is_some_and(|t| t.like == LikeStatus::Like);
    let same = track.map(|t| &t.id) == s.controls.liked.as_ref();
    if !same {
        s.controls.liked = track.map(|t| t.id.clone());
    }
    let travel = same && visible(s) && !s.wheel.reduced.get();
    s.controls.like.step(on, motion::speed::MARK, tick, travel);
    s.controls.like.moving()
}

pub(crate) fn event(s: &mut State, event: &UiEvent) {
    words::event(s, event);
    match event {
        UiEvent::Player(p) => {
            cover::change(s, p);
            if p.queue.current != s.player.as_ref().and_then(|p| p.queue.current) {
                panels::fine::cancel(s);
            }
            if p.live().is_some() {
                panels::close_speed(s);
            }
            let changed = s.current().map(|t| &t.id) != p.current.as_ref().map(|t| &t.id);
            if p.live().is_some() && s.live().is_none() {
                s.mini.live_note = crate::mini::expanded(s);
            }
            // A poll can drain several updates. A second flip cancels the
            // first, and a track replacement starts afresh.
            if let Some(old) = &s.player
                && let (Some(a), Some(b)) = (&old.current, &p.current)
                && a.id == b.id
            {
                s.controls.morph_play ^= old.playing != p.playing;
            } else {
                s.controls.morph_play = false;
            }
            if s.controls.scrub.as_ref().is_some_and(|(entry, id)| {
                p.queue.current != *entry
                    || p.current
                        .as_ref()
                        .is_none_or(|t| &t.id != id || t.duration.is_none_or(|d| d.is_zero()))
            }) {
                s.controls.scrub = None;
                s.controls.seek.let_go();
            }
            if changed {
                s.controls.speaker_ui.see_lost();
            }
        }
        UiEvent::Silences(marks) => s.controls.silences.clone_from(marks),
        UiEvent::Sleep(timer) => panels::sleep_changed(s, *timer),
        UiEvent::Speakers(state) => panels::speakers_changed(s, state),
        UiEvent::Together(_) => panels::room_changed(s),
        UiEvent::EpisodeProgress(progress, _)
            if progress.available != s.browse.episodes.available =>
        {
            panels::fine::cancel(s);
        }
        UiEvent::Account { .. }
        | UiEvent::Identity(_)
        | UiEvent::AskIdentity
        | UiEvent::Unreachable => {
            panels::fine::cancel(s);
            s.controls.releases = Default::default();
            s.controls.cover.drop_all();
        }
        _ => {}
    }
}

/// Imported names can have a local id even when there is no catalogue page.
pub(crate) fn page_id(id: &str) -> bool {
    let id = id.trim();
    !id.is_empty() && !id.starts_with(featherplay_controller::stats::import::NAMED)
}

/// One link for the whole credit. Individual names keep their own targets.
pub(crate) fn first_artist_page(artists: &[ArtistRef]) -> Option<&str> {
    artists
        .iter()
        .filter_map(|artist| artist.id.as_ref().map(|id| id.0.trim()))
        .find(|id| page_id(id))
}

pub(crate) fn artists(track: &Track) -> String {
    let Some((first, rest)) = track.artists.split_first() else {
        return String::new();
    };
    let extra: usize = rest.iter().map(|a| 2 + a.name.len()).sum();
    let mut by = String::with_capacity(first.name.len() + extra);
    by.push_str(&first.name);
    for artist in rest {
        by.push_str(", ");
        by.push_str(&artist.name);
    }
    by
}

/// Each name and comma is laid out separately. Kerning across a comma can
/// make the joined credit narrower than those individual links.
pub(crate) fn artist_width(track: &Track, joined: &str, style: rune::TextStyle) -> f32 {
    let width = |s: &str| rune::text::measure(s, &[], style, None).0;
    let whole = width(joined).ceil();
    if track.artists.len() < 2 {
        return whole;
    }
    let parts = artist_parts_width(&track.artists, width);
    // Keep the existing spacing when the last name already fits.
    if parts > whole + 0.5 {
        parts.ceil()
    } else {
        whole
    }
}

fn artist_parts_width(artists: &[ArtistRef], width: impl Fn(&str) -> f32) -> f32 {
    let comma = width(", ");
    let names = artists
        .iter()
        .map(|a| a.name.trim())
        .filter(|s| !s.is_empty());
    names
        .enumerate()
        .map(|(i, name)| {
            width(&featherplay_core::text::plain(name)) + if i == 0 { 0. } else { comma }
        })
        .sum()
}

/// Only the names we draw get targets. Keep the comma with the next name.
pub(crate) fn artist_line(
    track: &Track,
    style: rune::TextStyle,
    room: f32,
    text: impl Fn(&str) -> El,
    credit: impl Fn(usize, &ArtistRef, &str) -> El,
) -> El {
    let width = |s: &str| rune::text::measure(s, &[], style, None).0;
    let mut line = rune::row().w(room);
    let mut left = room;
    let mut names = track
        .artists
        .iter()
        .enumerate()
        .filter(|(_, a)| !a.name.trim().is_empty())
        .peekable();
    while let Some((i, artist)) = names.next() {
        let name = featherplay_core::text::plain(artist.name.trim());
        let next = left < room;
        if next {
            left -= width(", ");
        }
        let wide = width(&name);
        // A comma and a short final name can be narrower than the ellipsis.
        // Allow the same rounding difference as artist_width.
        let cut = wide > left + 0.5
            || (names.peek().is_some()
                && wide + width("…") > left
                && artist_parts_width(&track.artists[i..], width) > left + 0.5);
        let short = cut.then(|| {
            let end = format!("{name}…");
            crate::song::cut(&end, style, left).unwrap_or(end)
        });
        if short.as_deref() == Some("…") {
            return line.child(text("…").shrink_by(0.).a11y_hidden());
        }
        if next {
            line = line.child(text(", ").shrink_by(0.).a11y_hidden());
        }
        let label = short.as_deref().unwrap_or(&name);
        let part = credit(i, artist, label).shrink_by(0.);
        if short.is_some() {
            return line.child(part.w(left));
        }
        line = line.child(part);
        left -= wide;
    }
    line
}

/// The song that plays, and which entry of the queue it is.
pub(crate) type Playing = (Option<EntryId>, TrackId);

fn playing(s: &State) -> Option<Playing> {
    let p = s.player.as_ref()?;
    Some((p.queue.current, p.current.as_ref()?.id.clone()))
}

/// A press on something for the song that plays. If another one has come before
/// the pointer is up, nothing happens: it was not meant.
pub(crate) fn of_song(base: El, act: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    base.on_aimed_press(playing, act)
}

/// A press on the like or the dislike of a song. What it does was settled as it
/// went down, by the rating that was shown then.
pub(crate) fn of_rating(
    base: El,
    shown: impl Fn(&State) -> Option<(TrackId, LikeStatus)> + 'static,
    act: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let rated = move |s: &State| shown(s).map(|(id, like)| (id, discriminant(&like)));
    base.on_aimed_press(rated, act)
}

/// The same for the song that plays. Not for me skips it, and a second copy may
/// come next.
fn of_current_rating(base: El, act: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let rated = |s: &State| {
        let like = discriminant(&s.current()?.like);
        Some((playing(s)?, like))
    };
    base.on_aimed_press(rated, act)
}

fn rate_like(s: &mut State, track: &Track, source: Arc<Source>) {
    let status = if track.like == LikeStatus::Like {
        LikeStatus::Indifferent
    } else {
        LikeStatus::Like
    };
    s.rate(track, status, source);
}

fn rate_dislike(s: &mut State, track: Track, source: Arc<Source>) {
    if !crate::menus::current(s, &source) {
        return;
    }
    if track.like == LikeStatus::Dislike {
        s.rate(&track, LikeStatus::Indifferent, source);
    } else {
        crate::undo::skip(s, track);
    }
}
