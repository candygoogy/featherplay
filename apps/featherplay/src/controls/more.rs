//! Everything the bar has no room for at its width, always in the same order.

use featherplay_controller::controller::{Action, SleepKind, SpeakerOutput};
use featherplay_core::model::{LikeStatus, RepeatMode};
use featherplay_core::tr;
use rune::{El, Tx};

use super::bar::Places;
use super::panels::{self, Panel, close};
use super::volume;
use super::words::Whys;
use crate::ui::parts::button::On;
use crate::ui::parts::choice::Turn;
use crate::ui::parts::menu::{self, Row};
use crate::ui::parts::pop::{self, Entry as _};
use crate::ui::parts::{Can, Glyph, Say};
use crate::ui::size::Class;
use crate::{Page, State, mini, rooms};

/// How a mark on the song shows, in the bar and here.
pub(super) struct Mark {
    pub name: String,
    pub glyph: Glyph,
    pub on: On,
}

fn mark(s: &State, on: bool, names: [&'static str; 2], glyphs: [Glyph; 2]) -> Mark {
    let i = usize::from(on);
    Mark {
        name: s.tr(names[i]),
        glyph: glyphs[i],
        on: if on { On::Icon } else { On::Off },
    }
}

// While listening to an import, the player's rating belongs to another song.
pub(super) fn like(s: &State, whys: &Whys) -> Mark {
    let on = whys.song() == Can::Yes && s.current().is_some_and(|t| t.like == LikeStatus::Like);
    let glyphs = [Glyph::Heart, Glyph::Liked];
    mark(s, on, ["Like", "Remove like"], glyphs)
}

fn dislike(s: &State, whys: &Whys) -> Mark {
    let on = whys.song() == Can::Yes && s.current().is_some_and(|t| t.like == LikeStatus::Dislike);
    let glyphs = [Glyph::ThumbDown, Glyph::Disliked];
    mark(s, on, ["Not for me", "Remove “Not for me”"], glyphs)
}

pub(super) fn toggle_like(s: &mut State) {
    if let Some(track) = s.current().cloned() {
        super::rate_like(s, &track, s.source());
    }
}

pub(super) fn toggle_dislike(s: &mut State) {
    if let Some(track) = s.current().cloned() {
        super::rate_dislike(s, track, s.source());
    }
}

struct Rows<'a> {
    s: &'a State,
    items: Vec<El>,
}

impl Rows<'_> {
    fn add(&mut self, say: Say<'_>, glyph: Glyph, end: &str, act: impl Fn(&mut State) + 'static) {
        self.lead(say, glyph, end, move |s, _| act(s));
    }

    /// The same for one that leads to something the keyboard has at once.
    fn lead(
        &mut self,
        say: Say<'_>,
        glyph: Glyph,
        end: &str,
        act: impl Fn(&mut State, &mut Tx) + 'static,
    ) {
        let row = Row {
            end,
            ..Row::default()
        };
        self.put(say, glyph, row, |base| base.on_entry(act));
    }

    /// The same for what is about the song that plays.
    fn of_song(&mut self, say: Say<'_>, glyph: Glyph, act: impl Fn(&mut State) + 'static) {
        self.put(say, glyph, Row::default(), |base| {
            super::of_song(base, move |s, tx| {
                if pop::meant(s, tx) {
                    close(s);
                    act(s);
                }
            })
        });
    }

    /// The same for the like and the dislike of that song.
    fn of_rating(&mut self, say: Say<'_>, glyph: Glyph, act: fn(&mut State)) {
        self.put(say, glyph, Row::default(), |base| {
            super::of_current_rating(base, move |s, tx| {
                if pop::meant(s, tx) {
                    close(s);
                    act(s);
                }
            })
        });
    }

    fn put(&mut self, say: Say<'_>, glyph: Glyph, of: Row<'_>, on: impl FnOnce(El) -> El) {
        let row = Row {
            glyph: Some(glyph),
            ..of
        };
        let base = menu::item(&self.s.look, say, row);
        let base = if say.can == Can::Yes { on(base) } else { base };
        self.items.push(base);
    }
}

pub(super) fn view(s: &State, p: &Places) -> Vec<El> {
    let whys = Whys::new(s);
    let narrow = p.class == Class::Narrow;
    let player = s.player.as_deref();
    let mut rows = Rows {
        s,
        items: Vec::new(),
    };
    if narrow {
        let name = s.tr("Up next");
        let say = Say::new("more-queue", &name);
        rows.lead(say, Glyph::Queue, "", |s, tx| {
            close(s);
            s.toggle_queue_by(tx);
        });
    }
    if !p.likes() {
        let like = like(s, &whys);
        let say = Say::new("more-like", &like.name).can(whys.song());
        rows.of_rating(say, like.glyph, toggle_like);
    }
    if super::order::is_episode(s.current()) {
        let name = s.tr("Episode details");
        rows.of_song(
            Say::new("more-episode", &name).can(whys.song()),
            Glyph::Info,
            |s| {
                if let Some(t) = s.current() {
                    crate::browse::episode_details(s, t.clone());
                }
            },
        );
        if s.current()
            .and_then(|t| t.episode.as_ref()?.show.as_ref())
            .is_some()
        {
            let name = s.tr("Go to show");
            rows.of_song(
                Say::new("more-show", &name).can(whys.song()),
                Glyph::Link,
                |s| {
                    if let Some(show) = s.current().and_then(|t| t.episode.as_ref()?.show.as_ref())
                    {
                        crate::browse::open_place(
                            s,
                            featherplay_controller::place::Place::Playlist(show.id.clone()),
                        );
                    }
                },
            );
        }
    }
    let no = dislike(s, &whys);
    let say = Say::new("more-dislike", &no.name).can(whys.song());
    rows.of_rating(say, no.glyph, toggle_dislike);
    if narrow {
        rows.items.push(menu::line(&s.look));
        let name = s.tr("Previous");
        let say = Say::new("more-previous", &name)
            .hint("Ctrl ←")
            .can(whys.previous());
        rows.of_song(say, Glyph::Previous, |s| {
            s.send(Action::Previous);
        });
        if super::order::is_episode(s.current()) {
            let name = s.tr("Back 15 seconds");
            rows.of_song(
                Say::new("more-back-15", &name).can(whys.skip()),
                Glyph::Back15,
                |s| s.seek_by(-15_000),
            );
            let name = s.tr("Forward 30 seconds");
            rows.of_song(
                Say::new("more-forward-30", &name).can(whys.skip()),
                Glyph::Forward30,
                |s| s.seek_by(30_000),
            );
        }
    }
    if narrow || super::order::is_episode(s.current()) {
        // These two are often set together, so the menu stays.
        let on = player.is_some_and(|p| p.shuffle);
        let name = s.tr("Shuffle");
        let say = Say::new("more-shuffle", &name).can(whys.order());
        let turn = Some(Turn::of(s, say.key, on));
        let row = Row {
            turn,
            ..Row::default()
        };
        rows.put(say, Glyph::Shuffle, row, |base| {
            base.on_entry(move |s, _| {
                s.send(Action::SetShuffle(!on));
            })
        });
        let mode = player.map_or(RepeatMode::Off, |p| p.repeat);
        let (glyph, end) = match mode {
            RepeatMode::Off => (Glyph::Repeat, "Off"),
            RepeatMode::All => (Glyph::Repeat, /* tr */ "The list"),
            RepeatMode::One => (Glyph::RepeatOne, /* tr */ "This song"),
        };
        let name = s.tr("Repeat");
        let say = Say::new("more-repeat", &name).can(whys.order());
        rows.add(say, glyph, &s.tr(end), move |s| {
            s.send(Action::SetRepeat(mode.next_for(s.live().is_some())));
        });
    }
    rows.items.push(menu::line(&s.look));
    let end = match s.controls.speakers.as_ref().map(|v| &v.output) {
        Some(SpeakerOutput::Playing { name, .. } | SpeakerOutput::Connecting { name, .. }) => {
            name.clone()
        }
        _ => s.tr("This PC"),
    };
    let name = s.tr("Play on");
    let say = Say::new("more-play-on", &name);
    rows.lead(say, Glyph::Speaker, &end, |s, tx| {
        panels::turn(s, tx, Panel::PlayOn, Some("more-play-on"));
    });
    if s.live().is_none() {
        let off = rooms::speed_off(s);
        let name = s.tr("Playback speed");
        let say = Say::new("more-speed", &name).can(off.as_deref().map_or(Can::Yes, Can::No));
        // What is heard. The person's own speed comes back after the room.
        let speed = off.as_ref().map_or_else(|| panels::speed_now(s), |_| 100);
        let end = panels::speed_label(speed);
        let short = s.tr("Speed");
        let speed = Row {
            end: &end,
            short: Some(&short),
            ..Row::default()
        };
        rows.put(say, Glyph::Speed, speed, |base| {
            base.on_entry(|s, tx| panels::turn(s, tx, Panel::Speed, Some("more-speed")))
        });
    }
    if s.settings.sleep_timer || s.controls.sleep.is_some() {
        let end = match s.controls.sleep {
            None => s.tr("Off"),
            Some(t) if t.fading => s.tr("Fading out"),
            Some(t) => match t.kind {
                SleepKind::Time => tr!("{} min", t.minutes),
                SleepKind::ChapterEnd => s.tr("End of chapter"),
                SleepKind::SongEnd if super::order::is_episode(s.current()) => {
                    s.tr("End of episode")
                }
                SleepKind::SongEnd => s.tr("End of song"),
                SleepKind::ListEnd if panels::album(s) => s.tr("End of album"),
                SleepKind::ListEnd => s.tr("End of list"),
            },
        };
        let name = s.tr("Sleep timer");
        let say = Say::new("more-sleep", &name).can(whys.song());
        rows.lead(say, Glyph::Timer, &end, |s, tx| {
            panels::turn(s, tx, Panel::Sleep, Some("more-sleep"))
        });
    }
    if s.live().is_none() {
        let end = s.rooms.view.as_ref().map(|_| rooms::label(s));
        let name = s.tr("Listen together");
        let say = Say::new("more-room", &name);
        rows.add(say, Glyph::People, end.as_deref().unwrap_or(""), |s| {
            close(s);
            s.navigate(Page::Room);
        });
    }
    let name = s.tr("Mini player");
    let say = Say::new("bar-mini", &name).hint("Ctrl M");
    rows.add(say, Glyph::Mini, "", |s| {
        close(s);
        mini::toggle(s);
    });
    if narrow {
        rows.items.push(menu::line(&s.look));
        rows.items.push(volume::in_more(s, menu::WIDTH - 16.));
    }
    rows.items
}
