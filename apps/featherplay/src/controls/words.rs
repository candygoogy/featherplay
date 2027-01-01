//! What the bar has to say, always in one place after the artist. Each word
//! opens the control it speaks of. What finds no room there is told by More.

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{Action, SleepKind, SpeakerOutput, UiEvent};
use featherplay_core::model::{LikeStatus, RepeatMode};
use featherplay_core::tr;
use rune::{El, LiveRegion, Tx, row};

use super::bar::{Places, cut_label, lid};
use super::beside;
use super::panels::{self, Panel};
use crate::ui::parts::{self, Can, Inks, Say, button};
use crate::ui::size::Class;
use crate::ui::tokens::Type;
use crate::{Page, State, rooms};

/// Now playing and Sound path share the actual loaded format.
pub(crate) fn stream_format(
    format: featherplay_controller::controller::SoundPathFormat,
) -> Option<String> {
    use featherplay_store::StreamingQuality;
    let codec = match format.itag {
        774 | 251 => "Opus",
        141 | 140 => "AAC",
        234 => "AAC · HLS",
        _ => return None,
    };
    let quality = match format.quality {
        StreamingQuality::Premium => tr!("Premium"),
        StreamingQuality::High => tr!("High"),
        StreamingQuality::Standard => tr!("Standard"),
    };
    let mut value = format!("{quality} · {codec}");
    if format.kbps != 0 {
        value.push_str(&format!(" · {}\u{a0}kbps", format.kbps));
    }
    Some(value)
}

/// Why the bar's controls cannot be used now.
pub(super) struct Whys {
    song: Option<String>,
    skip: Option<String>,
    previous: Option<String>,
    order: Option<String>,
}

impl Whys {
    pub(super) fn new(s: &State) -> Self {
        let song = if crate::imports::bar(s).is_some() {
            Some(s.tr("You're listening to a song from an import"))
        } else {
            s.current().is_none().then(|| s.tr("Nothing playing"))
        };
        let skip =
            rooms::controls_hidden(s).then(|| tr!("{} chooses the songs", rooms::host_name(s)));
        // A guest never sets these, whoever may skip.
        let order =
            rooms::following(s).then(|| tr!("Only {} can change this", rooms::host_name(s)));
        let previous = s
            .player
            .as_ref()
            .is_some_and(|p| !p.can_previous())
            .then(|| s.tr("Nothing before this station"));
        Self {
            song,
            skip,
            previous,
            order,
        }
    }

    /// For what needs a song and nothing else.
    pub(super) fn song(&self) -> Can<'_> {
        can(self.song.as_deref())
    }

    /// For what goes to another song or another place in this one.
    pub(super) fn skip(&self) -> Can<'_> {
        can(self.song.as_deref().or(self.skip.as_deref()))
    }

    pub(super) fn previous(&self) -> Can<'_> {
        self.previous
            .as_deref()
            .map_or_else(|| self.skip(), Can::No)
    }

    pub(super) fn order(&self) -> Can<'_> {
        can(self.song.as_deref().or(self.order.as_deref()))
    }
}

/// Why Shuffle and Repeat cannot be changed now.
pub(crate) fn why_order(s: &State) -> Option<String> {
    let why = Whys::new(s);
    why.song.or(why.order)
}

fn can(why: Option<&str>) -> Can<'_> {
    why.map_or(Can::Yes, Can::No)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Opens {
    #[default]
    Nothing,
    Panel(Panel),
    Room,
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct Word {
    key: &'static str,
    opens: Opens,
    pub text: String,
    /// In a narrow bar it takes the artist's place.
    pub(super) loud: bool,
}

impl Word {
    pub(super) fn opens(&self) -> bool {
        self.opens != Opens::Nothing
    }

    /// Whether this is the other one, whose figures may have changed.
    pub(super) fn same(&self, other: &Self) -> bool {
        self.key == other.key && self.letters().eq(other.letters())
    }

    fn letters(&self) -> impl Iterator<Item = u8> + '_ {
        self.text.bytes().filter(|b| !b.is_ascii_digit())
    }

    /// A figure that is cut would be another one.
    pub(super) fn may_be_cut(&self) -> bool {
        self.loud || !self.text.contains(|c: char| c.is_ascii_digit())
    }
}

/// The song itself does not play.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Trouble {
    Failed,
    Refused,
}

/// Follows what the controller says about the song, before the state takes it.
pub(super) fn event(s: &mut State, event: &UiEvent) {
    match event {
        UiEvent::Stopped { .. } | UiEvent::HelpersFailed(_) => {
            s.controls.failed = s.current().map(|t| t.id.clone());
        }
        UiEvent::Player(p) => {
            let id = p.current.as_ref().map(|t| &t.id);
            if p.playing || p.loading || id != s.controls.failed.as_ref() {
                s.controls.failed = None;
            }
        }
        UiEvent::Speakers(_) | UiEvent::Sleep(_) | UiEvent::Together(_) | UiEvent::Refused(_) => {}
        _ => return,
    }
    s.controls.news = true;
}

/// Whether the song couldn't be played, and waits.
pub(crate) fn failed(s: &State) -> bool {
    trouble(s) == Some(Trouble::Failed)
}

pub(super) fn trouble(s: &State) -> Option<Trouble> {
    let p = s.player.as_deref()?;
    let id = &p.current.as_ref()?.id;
    if p.playing || p.loading {
        None
    } else if s.controls.failed.as_ref() == Some(id) {
        Some(Trouble::Failed)
    } else {
        s.refused.contains(id).then_some(Trouble::Refused)
    }
}

/// The song is on its way. A wide bar shows it on the line.
fn waits(s: &State) -> Option<String> {
    let p = s.player.as_deref()?;
    (p.current.is_some() && p.loading).then(|| {
        s.tr(if s.position_ms == 0 {
            "Loading…"
        } else {
            /* tr */
            "Buffering…"
        })
    })
}

/// The most important first.
pub(super) fn words(s: &State, class: Class) -> Vec<Word> {
    let mut out = Vec::new();
    let Some(p) = s.player.as_deref().filter(|p| p.current.is_some()) else {
        return out;
    };
    let mut add = |key, opens, text, loud| {
        out.push(Word {
            key,
            opens,
            text,
            loud,
        });
    };
    let narrow = class == Class::Narrow;
    if narrow && p.live().is_some() {
        return out;
    }
    if narrow && let Some(text) = waits(s) {
        add("word-loading", Opens::Nothing, text, true);
        return out;
    }
    let output = Opens::Panel(Panel::PlayOn);
    match s.controls.speakers.as_ref().map(|v| &v.output) {
        Some(SpeakerOutput::Connecting { name, .. }) => {
            add("word-out", output, tr!("Connecting to {}…", name), true);
        }
        Some(SpeakerOutput::Playing { name, .. }) => {
            add("word-out", output, tr!("On {}", name), true);
        }
        Some(SpeakerOutput::Lost { name, .. }) if !s.controls.speaker_ui.seen_lost() => {
            add("word-out", output, tr!("Lost {}", name), true);
        }
        _ => {}
    }
    if matches!(&*s.source(), Source::Unreachable) {
        add("word-offline", Opens::Nothing, s.tr("Offline"), true);
    }
    let more = Opens::Panel(Panel::More);
    if narrow && p.volume <= 0. {
        add("word-muted", more, s.tr("Muted"), true);
    }
    if s.rooms.view.is_some() {
        add("word-room", Opens::Room, rooms::label(s), false);
    }
    if let Some(timer) = s.controls.sleep {
        let text = if timer.fading {
            s.tr("Fading out")
        } else {
            match timer.kind {
                SleepKind::Time => tr!("Pauses in {} min", timer.minutes),
                SleepKind::ChapterEnd => s.tr("Pauses after this chapter"),
                SleepKind::SongEnd if super::order::is_episode(s.current()) => {
                    s.tr("Pauses after this episode")
                }
                SleepKind::SongEnd => s.tr("Pauses after this song"),
                SleepKind::ListEnd if panels::album(s) => s.tr("Pauses after this album"),
                SleepKind::ListEnd => s.tr("Pauses after this list"),
            }
        };
        add("word-sleep", Opens::Panel(Panel::Sleep), text, false);
    }
    if p.live().is_none() && panels::speed_now(s) != 100 && !rooms::paced(s) {
        let text = panels::speed_label(panels::speed_now(s));
        add("word-speed", Opens::Panel(Panel::Speed), text, false);
    }
    let disliked = s.current().is_some_and(|t| t.like == LikeStatus::Dislike);
    if disliked {
        add("word-dislike", more, s.tr("Not for me"), false);
    }
    if narrow && p.shuffle {
        add("word-shuffle", more, s.tr("Shuffle"), false);
    }
    if narrow && p.repeat != RepeatMode::Off {
        let text = if p.repeat == RepeatMode::One {
            "Repeat this song"
        } else {
            "Repeat the list"
        };
        add("word-repeat", more, s.tr(text), false);
    }
    out
}

/// The word in a bar of this class, over which its tip and its list stand.
pub(super) fn draw(s: &State, inks: Inks, word: &Word, p: &Places) -> El {
    let say = Say::new(word.key, &word.text);
    let style = if p.class == Class::Narrow {
        Type::Time
    } else {
        Type::Button
    };
    let opens = word.opens;
    if opens == Opens::Nothing {
        return parts::say(&word.text, style, inks.ink2)
            .key(word.key)
            .pt(if style == Type::Time { 2. } else { 1. });
    }
    let key = word.key;
    // It can be pressed, and says so by its ink.
    let inks = Inks {
        ink2: inks.ink,
        ..inks
    };
    let base = button::word(inks, &s.look, say, style, false);
    lid(s, key, base, p.second()).on_press(move |s: &mut State, tx: &mut Tx| match opens {
        Opens::Panel(Panel::More) => panels::open_by(s, tx, Panel::More, "more"),
        Opens::Panel(panel) => panels::open_by(s, tx, panel, key),
        Opens::Room => s.navigate(Page::Room),
        Opens::Nothing => {}
    })
}

/// What happened, and the one thing to do about it.
fn sentence(s: &State, trouble: Trouble, short: bool) -> [String; 2] {
    // Beside a short sentence, a language may also need a shorter action.
    match (trouble, short) {
        (Trouble::Failed, false) => [s.tr("Couldn't play this song."), s.tr("Try again")],
        (Trouble::Failed, true) => [
            s.tr("Couldn't play it."),
            tr!("short" => "Try again").into(),
        ],
        (Trouble::Refused, false) => [s.tr("This song isn't available."), s.tr("Next song")],
        (Trouble::Refused, true) => [s.tr("Not available."), tr!("short" => "Next song").into()],
    }
}

const GAP: f32 = 9.;

/// The longer sentence if it has room, and how much that takes.
fn fitting(s: &State, trouble: Trouble, room: f32) -> ([String; 2], f32) {
    let long = |[what, act]: &[String; 2]| {
        beside::wide(what, Type::Time) + GAP + beside::wide(act, Type::Label)
    };
    let measure = |short| {
        let words = sentence(s, trouble, short);
        let width = long(&words);
        (words, width)
    };
    let whole = measure(false);
    if whole.1 <= room {
        whole
    } else {
        measure(true)
    }
}

pub(super) fn failure_width(s: &State, trouble: Trouble, room: f32) -> f32 {
    fitting(s, trouble, room).1
}

pub(super) fn failure(s: &State, inks: Inks, trouble: Trouble, p: &Places, room: f32) -> El {
    let ([what, act], width) = fitting(s, trouble, p.name);
    // Bring the link closer before shortening the explanation.
    let gap = if p.class == Class::Narrow {
        GAP
    } else {
        (GAP + room - width).clamp(4., GAP)
    };
    let say = Say::new("word-act", &act);
    // Let a long translation shorten the explanation before the action.
    let act = button::word(inks, &s.look, say, Type::Label, true)
        .min_w(beside::wide(&act, Type::Label).min(room - gap));
    let act = super::of_song(act, move |s, _| {
        s.send(match trouble {
            Trouble::Failed => Action::Toggle,
            Trouble::Refused => Action::Next,
        });
    });
    row()
        .gap(gap)
        .child(
            cut_label(s, parts::say(&what, Type::Time, inks.ink), &what)
                .key("bar-error")
                .pt(2.)
                .shrink(),
        )
        .child(act)
}

/// Tells a new song and the first word to assistive technology, each once, and
/// keeps the keyboard in the bar when the word it was on is gone.
pub(super) fn poll(s: &mut State, tx: &mut Tx) {
    if !std::mem::take(&mut s.controls.news) {
        return;
    }
    let words = words(s, s.class());
    if let Some(key) = tx.focused()
        && key.starts_with("word-")
        && key != "word-act"
        && !words.iter().any(|w| w.key == key)
    {
        let ring = tx.focus_visible();
        tx.focus("more", ring);
    }
    let id = s.current().map(|t| &t.id);
    // The song an earlier run left is told when it plays, not at the start.
    let starts = s.player.as_deref().is_some_and(|p| p.playing || p.loading);
    let known = s.controls.told_song.is_some() || starts || id.is_none();
    if s.controls.told_song.as_ref() != id && known {
        if let Some(track) = s.current() {
            let name = track.display_title();
            let line = tr!("Now playing: {}, {}", name, super::artists(track));
            tx.announce(line, LiveRegion::Polite);
        }
        s.controls.told_song = id.cloned();
    }
    let word = match trouble(s) {
        Some(Trouble::Failed) => s.tr("Couldn't play this song."),
        Some(Trouble::Refused) => s.tr("This song isn't available."),
        None => s
            .live()
            .map(|state| s.tr(crate::radio::status(state)))
            .or_else(|| waits(s))
            .or_else(|| words.into_iter().next().map(|w| w.text))
            .unwrap_or_default(),
    };
    if s.controls.told_word != word {
        if !word.is_empty() {
            tx.announce(&word, LiveRegion::Polite);
        }
        s.controls.told_word = word;
    }
}
