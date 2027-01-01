use featherplay_core::model::{LikeStatus, RepeatMode, Track};
use featherplay_core::{i18n, text::plain};
use rune::{El, Family, PressActivation, TextStyle, Tx, col, el, row, text};

use super::cover::Picture;
use super::moves::{self, At, Moves};
use super::{Command, Frame, Target, panel_key, volume};
use crate::controls::order;
use crate::lyrics::Match;
use crate::lyrics::page::{Goal, Host};
use crate::ui::look::Look;
use crate::ui::parts::button::{self, On, Spot};
use crate::ui::parts::{self, Can, Glyph, Inks, Say};
use crate::ui::small::{self, RISE};
use crate::ui::tokens::Type;
use crate::ui::{font, motion, plain_scroll};

pub(super) fn tr(message: &'static str) -> &'static str {
    i18n::text("", message)
}

const PLAY: f32 = 46.;
const TOOL: f32 = 36.;

impl Frame {
    /// The window's own view, as high as the window. `now` is the song's time.
    /// The player stays where it is, and the words open away from it.
    pub(super) fn render<T: Target>(
        &self,
        moves: &Moves,
        draw: &dyn Fn(&Picture) -> El,
        now: u64,
        glass: bool,
        h: f32,
    ) -> El {
        let look = &self.look;
        moves.glass.set(glass);
        moves.followers.clear();
        let at = moves.at();
        let layout = self.layout;
        let w = layout.width;
        let window = small::Frame {
            size: [w, h],
            glass,
            round: small::CORNER,
        };
        let over = !self.below;
        let deck_y = if over {
            (h - self.layout.deck).max(0.)
        } else {
            0.
        };
        // The material still fills the native window while a resize is pending.
        let fraction = move |at: &At| {
            if glass {
                1.
            } else {
                ((layout.deck + layout.words * at.room) / h).min(1.)
            }
        };
        let turn = moves.leaves().map(|&last| {
            let to = self.tone;
            let [x, y] = layout.art.map(|v| v + layout.cover * 0.5);
            moves.followers.shape(&at, move |at, shape| {
                let high = h * fraction(at);
                let span = [if over { h - high } else { 0. }, high];
                last.spread(&to, at.way, window, span, [x, y + deck_y], shape)
            })
        });
        let tall = moves.followers.live(&at, fraction);
        let grows = |el: El| el.origin(0.5, f32::from(over)).live_h_frac(&tall);
        let ground = window.ground(&self.tone, turn.as_ref(), grows);
        // It comes from the edge that it hangs on.
        let rise = match self {
            _ if self.reduced || self.away => 0.,
            _ if self.below => -RISE,
            _ => RISE,
        };
        let (open, way) = moves.risen(&at, |at| at.open, rise);
        let mut inside = el()
            .absolute(0., 0.)
            .size(w, h)
            .live_offset(&way)
            .child(self.deck::<T>(moves, &at, draw, now).absolute(0., deck_y));
        if self.stage.is_some() || moves.roomy() {
            let y = if over {
                deck_y - self.layout.words
            } else {
                self.layout.deck
            };
            inside = inside.child(self.words::<T>(moves, &at).absolute(0., y));
        }
        let mut panel = el()
            .key("mini-player")
            .role("group")
            .label(tr("Mini player"))
            .size(w, h)
            .hit()
            .on_key(panel_key::<T>)
            .on_hover_change(|m: &mut T, inside, tx| {
                m.moves().inside = inside;
                tx.live_only();
                tx.request_poll();
            })
            .on_focus_within_change(|m: &mut T, within, tx| {
                m.moves().within = within && tx.focus_visible();
                tx.live_only();
                tx.request_poll();
            })
            .on_any_press(|m: &mut T, _, e, tx| {
                m.moves().touched = e.pointer_kind() == rune::PointerKind::Touch;
                tx.live_only();
                tx.request_poll();
            })
            .child(ground)
            .child(grows(window.light(look)));
        if self.pinned {
            panel = panel.window_drag_only();
        }
        motion::still(small::contents(panel, inside, &open))
    }

    fn deck<T: Target>(
        &self,
        moves: &Moves,
        at: &At,
        draw: &dyn Fn(&Picture) -> El,
        now: u64,
    ) -> El {
        let look = &self.look;
        let contents = if let Some(track) = &self.track {
            let by = crate::controls::artists(track);
            let ratings = if by.is_empty() {
                self.layout.art[1] + self.layout.cover * 0.5
            } else {
                self.layout.ratings
            };
            el().key("mini-song")
                .absolute(0., 0.)
                .size(self.layout.width, self.layout.deck)
                .child(
                    moves
                        .sleeves
                        .view(look, self.layout, draw)
                        .absolute(self.layout.art[0], self.layout.art[1]),
                )
                .child(self.names(moves, at, track, &by))
                // Tab goes this way: what plays first, then what is about the song.
                .children(self.buttons::<T>(moves, at))
                .children(self.seek::<T>(look, moves, now))
                .children(self.ratings::<T>(moves, ratings))
        } else {
            let open = Say::new("mini-open", tr("Open featherplay"));
            col()
                .key("mini-empty")
                .absolute(0., 0.)
                .size(self.layout.width, self.layout.deck)
                .center()
                .gap(16.)
                .child(
                    row()
                        .center_y()
                        .gap(10.)
                        .child(Glyph::Note.el(24., look.ink2).a11y_hidden())
                        .child(parts::say(tr("Nothing playing"), Type::BarTitle, look.ink2)),
                )
                .child(
                    button::pill(look, open, false, Some(Glyph::Open))
                        .tab_index(1)
                        .on_press(|m: &mut T| m.issue(Command::Show)),
                )
        };
        let capsule = self.volume::<T>(look, &moves.volume, &moves.followers, at);
        el().key("mini-deck")
            .size(self.layout.width, self.layout.deck)
            .hit()
            .on_wheel(volume::wheel::<T>)
            .child(motion::answers(contents, self.reduced))
            .children(self.offered.then(|| self.microphone::<T>()))
            .child(capsule.absolute(
                self.layout.width - self.layout.edge - TOOL,
                self.layout.buttons + TOOL * 0.5 - self.layout.volume,
            ))
            .children(self.tools::<T>(moves, at))
    }

    fn names(&self, moves: &Moves, at: &At, track: &Track, by: &str) -> El {
        let look = &self.look;
        let layout = self.layout;
        let [left, wide] = layout.beside;
        let clear = layout.width - layout.edge - TOOL - left;
        let beside = wide.min(clear - TOOL);
        let size = 16. + layout.fraction * 3.;
        let style = TextStyle::new(size, 700.)
            .family(Family::Named("Manrope"))
            .lh(17. + layout.fraction * 3.)
            .tracking(-0.012 * size);
        // Centre the lines together in the space for the longest title.
        // Without a credit, the ratings share the row with the title.
        let gap = 6. * layout.fraction;
        let lines = 2. * style.line_height;
        let (wide, top, height) = if by.is_empty() {
            (beside, layout.art[1], layout.cover)
        } else {
            (wide, layout.title - lines, lines + gap + 18.)
        };
        let way = moves.followers.live(at, |at| [at.name, 0.]);
        let mut group = col()
            .key("mini-names")
            .absolute(left, top)
            .w(wide)
            // A rounded-up last line can grow down, clear of the window buttons.
            .min_h(height)
            .justify_center()
            .gap(gap)
            .live_offset(&way);
        let name = track.display_title();
        let name = plain(&name);
        // Balance only lines we can show. A third line would shorten the
        // second for the sake of words hidden behind the ellipsis.
        let (_, high) = rune::text::measure(&name, &[], style, Some(wide));
        let width = if high > lines + 0.5 {
            wide
        } else {
            small::balanced(&name, style, wide)
        };
        // Keep both lines in place while the volume rises over their ends.
        if moves.volume.shown() && width > clear - 8. {
            let edge = moves.followers.live(at, move |at| {
                let amount = parts::opening::over(at.volume[0], [0.4, 0.72]);
                let full = wide + TOOL;
                [left, top, full + (clear - full) * amount, height]
            });
            group = group.live_rect(&edge).clip_soft(0.).mask_fade_x(0., 0.12);
        }
        let group = group.child(
            text(name.as_ref())
                .font(style)
                .color(look.ink)
                .w(width)
                .wrap_anywhere()
                .max_lines(2)
                .help_when_truncated(name.as_ref()),
        );
        if by.is_empty() {
            return group;
        }
        let by = plain(by);
        group.child(
            text(by.as_ref())
                .font(font(13. + layout.fraction, 400.).lh(18.))
                .color(look.ink2)
                .w(beside)
                .truncate()
                .help_when_truncated(by.as_ref()),
        )
    }

    /// The window's own buttons, in the free line over the names, for a pointer
    /// over it or the keyboard in it. A pinned window always shows that it is.
    fn tools<T: Target>(&self, moves: &Moves, at: &At) -> Vec<El> {
        let look = &self.look;
        let pinned = self.pinned;
        let size = if self.large {
            (/* tr */ "Make smaller", Glyph::Shrink)
        } else {
            (/* tr */ "Make larger", Glyph::Grow)
        };
        let tools = [
            (
                "mini-size",
                size.0,
                size.1,
                On::Never,
                Command::Large(!self.large),
            ),
            (
                "mini-open",
                "Open featherplay",
                Glyph::Open,
                On::Never,
                Command::Show,
            ),
            (
                "mini-pin",
                if pinned { "Unpin" } else { "Keep on top" },
                Glyph::Pin,
                if pinned { On::Tone } else { On::Off },
                Command::Pin,
            ),
            (
                "mini-close",
                "Close",
                Glyph::Close,
                On::Never,
                Command::Close,
            ),
        ];
        let count = tools.len() - usize::from(self.track.is_none());
        let [right, top] = self.layout.inset;
        let width = 30. * count as f32;
        let start = self.layout.width - right - width;
        let seen = moves.followers.live(at, |at| at.tools);
        let mut all = vec![
            el().absolute(start, top)
                .size(width, 30.)
                .radius(15.)
                .fill(look.ink.alpha(0.05))
                .inert()
                .live_opacity(&seen),
        ];
        for (key, name, glyph, on, command) in tools {
            let stays = pinned && key == "mini-pin";
            if self.track.is_none() && key == "mini-open" {
                continue;
            }
            let seen = moves.followers.live(at, move |at| {
                // Under the volume there is no room for it.
                let least = if stays { 1. - at.volume[1] } else { 0. };
                at.tools.max(least).clamp(0.002, 1.)
            });
            let tool = button::marked(
                look,
                Inks::plain(look),
                Spot::Head,
                Say::new(key, tr(name)),
                on,
                |size, ink| {
                    let mark = glyph.el(size, ink);
                    // The pin carries most of its ink above the centre.
                    match glyph {
                        Glyph::Pin => mark.offset(0., 1.),
                        _ => mark,
                    }
                },
            )
            .focus_ring(2., -2., look.ink)
            .on_press(move |m: &mut T, tx: &mut Tx| {
                // A click that brings the window to the front and unpins it
                // would leave it open with nothing to close it.
                let wakes = tx.press_activation() == Some(PressActivation::Activating);
                if stays && wakes {
                    m.issue(Command::Close);
                } else {
                    m.issue(command);
                }
            });
            // Open moves to the centre when the song goes away. Keep the
            // other targets attached to the same button through that change.
            let tool = el()
                .key(format!("{key}-slot"))
                .size(30., 30.)
                .live_opacity(&seen)
                .child(tool);
            let tool = if moves.volume.covers(key) {
                tool.inert()
            } else {
                tool
            };
            let x = start + (all.len() - 1) as f32 * 30.;
            all.push(tool.absolute(x, top));
        }
        all
    }

    /// Like and Not for me, beside the names.
    fn ratings<T: Target>(&self, moves: &Moves, middle: f32) -> [El; 2] {
        let look = &self.look;
        let inks = Inks::plain(look);
        let none = self.track.is_none().then(|| tr("Nothing playing"));
        let song = none.map_or(Can::Yes, Can::No);
        // What a press does was settled as it went down, by what this showed.
        let shown = self
            .track
            .as_ref()
            .map(|t| ((self.entry, t.id.clone()), t.like));
        let rates = |button: El, to: LikeStatus| {
            if song != Can::Yes {
                return button;
            }
            let (down, up) = (shown.clone(), shown.clone());
            button
                .on_pressing_change(move |m: &mut T, on, _| {
                    if on {
                        m.moves().pressed = down.clone();
                    }
                })
                .on_press(move |m: &mut T, tx: &mut Tx| {
                    if tx.press_point().is_none() || m.moves().pressed == up {
                        m.issue(Command::Rate(to));
                    }
                })
        };
        let like = self.track.as_ref().map(|t| t.like);
        let (liked, disliked) = (
            like == Some(LikeStatus::Like),
            like == Some(LikeStatus::Dislike),
        );
        let rated = |on: bool| if on { On::Icon } else { On::Off };
        let like = button::round(
            look,
            inks,
            Spot::Tool,
            Say::new("mini-like", tr(if liked { "Remove like" } else { "Like" })).can(song),
            if liked { Glyph::Liked } else { Glyph::Heart },
            rated(liked),
        );
        let no = button::round(
            look,
            inks,
            Spot::Tool,
            Say::new(
                "mini-dislike",
                tr(if disliked {
                    "Remove “Not for me”"
                } else {
                    "Not for me"
                }),
            )
            .can(song),
            if disliked {
                Glyph::Disliked
            } else {
                Glyph::ThumbDown
            },
            rated(disliked),
        );
        // The open volume lies over this one.
        let covered = moves.volume.covers("mini-dislike");
        let no = if covered { no.inert() } else { no };
        let (top, end) = (middle - TOOL * 0.5, self.layout.width - self.layout.edge);
        [
            rates(like, LikeStatus::Like).absolute(end - 2. * TOOL, top),
            rates(no, LikeStatus::Dislike).absolute(end - TOOL, top),
        ]
    }

    fn buttons<T: Target>(&self, moves: &Moves, at: &At) -> [El; 5] {
        let look = &self.look;
        let inks = Inks::plain(look);
        let none = self.track.is_none().then(|| tr("Nothing playing"));
        let song = none.map_or(Can::Yes, Can::No);
        let skip = match (&self.why, song) {
            (Some(why), Can::Yes) => Can::No(why),
            _ => song,
        };
        let presses = |button: El, can: Can, command: Command| {
            if can == Can::Yes && matches!(command, Command::SeekBy(_)) {
                let up = self.lands.as_ref().map(|(id, _)| id.clone());
                let down = up.clone();
                button
                    .on_pressing_change(move |m: &mut T, on, _| {
                        if on {
                            m.moves().jump.clone_from(&down);
                        }
                    })
                    .on_press(move |m: &mut T, tx: &mut Tx| {
                        if tx.press_point().is_none() || m.moves().jump == up {
                            m.issue(command);
                        }
                    })
            } else if can == Can::Yes {
                button.on_press(move |m: &mut T| m.issue(command))
            } else {
                button
            }
        };
        let playing = self.playing && self.track.is_some();
        let can_play = crate::radio::finished(self.live).map_or(song, |why| Can::No(tr(why)));
        let play = button::play(
            look,
            Say::new(
                "mini-play",
                tr(if playing {
                    "Pause"
                } else {
                    self.live.map_or("Play", crate::radio::play)
                }),
            )
            .hint(tr(/* tr */ "Space"))
            .can(can_play),
            PLAY,
            playing,
            |turns| {
                moves
                    .followers
                    .shape(at, move |at, shape| turns(at.play, shape))
            },
        );
        let play = match self.live {
            Some(state) => play
                .help_anchor(format!("station-{state:?}"))
                .help_side(rune::Side::Right),
            None => play,
        };
        let middle = self.layout.width * 0.5;
        let previous = if self.can_previous {
            skip
        } else {
            Can::No(tr("Nothing before this station"))
        };
        let next = if self.can_next || self.live.is_none() {
            skip
        } else {
            Can::No(tr("Nothing up next"))
        };
        let step = |key, name, glyph, can| {
            let say = Say::new(key, tr(name)).can(can);
            button::round(look, inks, Spot::Skip, say, glyph, On::Never)
        };
        // As in the bar, with this window's own colour of the song.
        let set = match &self.why_order {
            Some(why) => Can::No(why),
            None => song,
        };
        let (shuffled, mode) = self.order;
        let switch = |say: Say<'_>, on, glyph, command| {
            let (say, on, glyph, command) = if order::is_episode(self.track.as_deref()) {
                if glyph == Glyph::Shuffle {
                    (
                        Say::new("mini-back-15", tr("Back 15 seconds")).can(skip),
                        false,
                        Glyph::Back15,
                        Command::SeekBy(-15_000),
                    )
                } else {
                    (
                        Say::new("mini-forward-30", tr("Forward 30 seconds")).can(skip),
                        false,
                        Glyph::Forward30,
                        Command::SeekBy(30_000),
                    )
                }
            } else {
                (say, on, glyph, command)
            };
            let inks = (look, inks, self.theme.dark);
            let place: order::Place<'_, At> = (&moves.followers, at, |at| &at.order);
            presses(order::button(inks, place, say, on, glyph), say.can, command)
        };
        let shuffle = Say::new("mini-shuffle", tr(order::shuffles(shuffled))).can(set);
        let (repeats, glyph) = order::repeats(mode);
        let repeat = Say::new("mini-repeat", tr(repeats)).can(set);
        [
            switch(
                shuffle,
                shuffled,
                Glyph::Shuffle,
                Command::Shuffle(!shuffled),
            )
            .absolute(
                middle - self.layout.steps[1] - TOOL * 0.5,
                self.layout.buttons - 20.,
            ),
            presses(
                step("mini-prev", "Previous", Glyph::Previous, previous),
                previous,
                Command::Previous,
            )
            .absolute(
                middle - self.layout.steps[0] - TOOL * 0.5,
                self.layout.buttons - 20.,
            ),
            presses(wakes::<T>(play, playing), can_play, Command::Toggle)
                .absolute(middle - PLAY * 0.5, self.layout.buttons - PLAY * 0.5),
            presses(
                step("mini-next", "Next", Glyph::Next, next),
                next,
                Command::Next,
            )
            .absolute(
                middle + self.layout.steps[0] - TOOL * 0.5,
                self.layout.buttons - 20.,
            ),
            switch(
                repeat,
                mode != RepeatMode::Off,
                glyph,
                Command::Repeat(mode.next_for(self.live.is_some())),
            )
            .absolute(
                middle + self.layout.steps[1] - TOOL * 0.5,
                self.layout.buttons - 20.,
            ),
        ]
    }

    /// The words, opened and closed.
    fn microphone<T: Target>(&self) -> El {
        let look = &self.look;
        let on = self.stage.is_some();
        let say = Say::new(
            "mini-lyrics",
            tr(if on { "Hide lyrics" } else { "Show lyrics" }),
        );
        let on = if on { On::Tone } else { On::Off };
        let inks = Inks::plain(look);
        let button = if self.live.is_some() {
            let why = tr(crate::radio::NO_LYRICS);
            button::round(
                look,
                inks,
                Spot::Tool,
                say.can(Can::No(why)),
                Glyph::Lyrics,
                on,
            )
            .help(why)
        } else {
            button::round(look, inks, Spot::Tool, say, Glyph::Lyrics, on)
                .on_press(|m: &mut T| m.issue(Command::Expand))
        };
        button.absolute(self.layout.edge, self.layout.buttons - TOOL * 0.5)
    }

    /// The words, in their half of the window.
    fn words<T: Target>(&self, moves: &Moves, at: &At) -> El {
        let look = &self.look;
        let rise = if self.reduced { 0. } else { RISE };
        let (seen, way) = moves.risen(at, |at| at.words, rise);
        let room = moves.followers.live(at, |at| at.room);
        // The moving edge can cross a line before the page's own fade reaches it.
        let (top, bottom) = if self.below { (0., RISE) } else { (RISE, 0.) };
        let mut stage = el()
            .key("mini-stage")
            .size(self.layout.width, self.layout.words)
            .clip_fade(0., top, 0., bottom)
            .origin(0.5, f32::from(!self.below))
            .live_h_frac(&room);
        if self.stage.is_none() {
            stage = stage.inert();
        }
        let inside = el()
            .absolute(0., 0.)
            .size(self.layout.width, self.layout.words)
            .live_opacity(&seen)
            .live_offset(&way);
        let lines = self.stage.as_ref().or(moves.words());
        let Some(lines) = lines.filter(|_| self.track.is_some()) else {
            let said = parts::say(
                tr("Play a song to see its lyrics here"),
                Type::Text,
                look.ink2,
            );
            return stage.child(inside.center().child(said));
        };
        let host = Host {
            page: |m: &mut T| &mut m.moves().page,
            press: |m, goal, _, _| {
                let (Goal::Line(line) | Goal::After(line)) = goal;
                m.issue(Command::Line(line));
                m.moves().page.follow();
            },
            hold: |_, _, tx| tx.live_only(),
            key: |_, _, _| false,
            retry: |m, _| m.issue(Command::Retry),
            menu: |_, _| {},
            copy: |_, text| crate::lyrics::to_clipboard(text),
            scroll: plain_scroll,
        };
        let note = |above: bool| if above { plain_note::<T>(look) } else { el() };
        let mut inside = inside.child(moves.page.view(look, host, &note));
        if lines.state == Match::Missing {
            // Under what the page says about it.
            let place = moves::place(self.layout);
            let [top, foot] = place.said();
            let say = Say::new("mini-empty", tr("Collapse to compact"));
            inside = inside.child(
                button::pill(look, say, false, None)
                    .on_press(|m: &mut T| m.issue(Command::Expand))
                    .absolute(
                        place.pads[0],
                        place.y + (top + foot) * 0.5 + 13. + RISE * 1.5,
                    ),
            );
        }
        stage.child(inside)
    }
}

/// What stands above words without times.
fn plain_note<T: Target>(look: &Look) -> El {
    let inks = Inks::plain(look);
    let full = button::words(
        inks,
        look,
        Say::new("mini-full", tr("Open in featherplay")),
        true,
    )
    .on_press(|m: &mut T| m.issue(Command::ShowLyrics));
    let said = tr(/* tr */ "Not synced. Scroll to read.");
    row()
        .h(24.)
        .gap(12.)
        .center_y()
        .child(
            parts::say(said, Type::SecondLine, look.ink2)
                .grow(1.)
                .min_w(0.)
                .help_when_truncated(said),
        )
        .child(full)
}

/// As `prepare::play` in the main window.
fn wakes<T: Target>(play: El, playing: bool) -> El {
    if playing {
        return play;
    }
    play.on_hover_change(|m: &mut T, inside, tx| {
        tx.live_only();
        if inside {
            m.issue(Command::Wake);
        }
    })
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use rune::{WheelEvent, tooling::HeadlessScopeGuard};

    use crate::mini::{is_open, layout, runtime, toggle};

    fn frames(rt: &mut rune::Runtime<crate::State>, n: usize) {
        for _ in 0..n {
            rt.frame(1. / 60.);
        }
    }

    #[test]
    fn the_song_tints_the_whole_window_when_the_desktop_draws_its_corners() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime(crate::probe::start("still-mini-player", true).unwrap());
        for glass in [false, true] {
            rt.update(move |s, _| s.desk = glass);
            frames(&mut rt, 60);
            let image = rt.capture_subtree_pixels("mini-player").unwrap();
            let (w, h) = image.size();
            let rgba = image.rgba();
            let pixel = |x, y| &rgba.as_chunks::<4>().0[(y * w + x) as usize];
            for x in [0, w - 1] {
                for y in [0, h - 1] {
                    if glass {
                        assert_eq!(pixel(x, y), pixel(w / 2, 8), "corner at {x}, {y}");
                    } else {
                        assert_eq!(pixel(x, y)[3], 0);
                    }
                }
            }
        }
    }

    #[test]
    fn lyrics_fade_before_the_moving_window_edge() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.mini_lyrics = true;
        s.position_ms = 44_780;
        toggle(&mut s);
        let mut rt = runtime(s);
        frames(&mut rt, 60);
        rt.click("mini-lyrics");
        let mut saw_words = false;
        for _ in 0..40 {
            rt.frame(1. / 120.);
            let room = rt.state.mini.moves.at().room;
            if !(0.3..0.99).contains(&room) {
                continue;
            }
            let image = rt.capture_subtree_pixels("mini-player").unwrap();
            let rgba = image.rgba();
            let (pixels, _) = rgba.as_chunks::<4>();
            let w = image.size().0 as usize;
            let top = ((1. - room) * layout(&rt.state).words).round() as usize;
            let brightest = |y| {
                pixels[y * w..(y + 1) * w]
                    .iter()
                    .map(|p| p[0])
                    .max()
                    .unwrap()
            };
            saw_words |= (top + 8..layout(&rt.state).words as usize).any(|y| brightest(y) > 160);
            assert!(brightest(top + 1) < 120, "text against the edge at {top}");
        }
        assert!(saw_words);
    }

    #[test]
    fn words_go_with_the_song_until_they_are_scrolled_and_a_button_leads_back() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.hidden = true;
        s.settings.mini_lyrics = true;
        s.player.as_mut().unwrap().playing = false;
        s.position_ms = 44_780;
        toggle(&mut s);
        let mut rt = runtime(s);
        frames(&mut rt, 90);
        let first = crate::lyrics::regressions::line_key(&rt).unwrap();
        let line = |i: usize| format!("{}-line-{i}", first.split("-line-").next().unwrap());
        let at = |rt: &rune::Runtime<crate::State>, i| rt.find(&line(i)).unwrap().1;
        let sung = at(&rt, 4);
        assert!((40. ..120.).contains(&sung), "line 4 at {sung}");

        let to = |rt: &mut rune::Runtime<crate::State>, ms| {
            rt.update(move |s, tx| {
                s.position_ms = ms;
                tx.request_poll();
            });
            frames(rt, 60);
        };
        rt.wheel_event(WheelEvent::new(0., -60.).precise(true).at(190., 90.));
        frames(&mut rt, 30);
        let held = at(&rt, 4);
        assert!(held < sung - 20., "scrolled from {sung} to {held}");
        to(&mut rt, 49_870);
        assert!((at(&rt, 4) - held).abs() < 1., "it moved while it was read");
        assert_eq!(rt.wake_deadline(), None);
        rt.click("lyrics-page-back");
        frames(&mut rt, 60);
        let back = at(&rt, 5);
        assert!((40. ..120.).contains(&back), "line 5 at {back}");
        assert_eq!(rt.wake_deadline(), None);

        // Keep a weak handle to this layout while the panel folds away.
        use crate::lyrics::page::Body;
        let moves = &mut rt.state.mini.moves;
        let Body::Words(words) = moves.words().unwrap().body() else {
            panic!("expected timed lines");
        };
        let laid = std::rc::Rc::downgrade(&words);
        moves.page.show(Body::Words(words));
        to(&mut rt, 50_000);
        assert!(laid.upgrade().is_some());
        rt.click("mini-lyrics");
        frames(&mut rt, 60);
        assert!(rt.find("mini-stage").is_none());
        assert_eq!(laid.strong_count(), 0);
        rt.click("mini-lyrics");
        frames(&mut rt, 60);
        assert!(crate::lyrics::regressions::line_key(&rt).is_some());
    }

    #[test]
    fn what_is_said_instead_of_the_words_is_whole_and_clear_of_its_button() {
        let _scope = HeadlessScopeGuard::enter();
        // The bars, and the two notices with the button that is under each.
        for (kind, high, button) in [
            ("looking", 5. * 15. + 4. * 8., None),
            ("missing", 26., Some("mini-empty")),
            ("failed", 26. + 2. * 20. + 32., Some("lyrics-page-retry")),
        ] {
            let mut s = crate::probe::start("still-mini-player", true).unwrap();
            s.settings.mini_lyrics = true;
            let mut rt = runtime(s);
            rt.update(move |s, tx| {
                crate::lyrics::preview_words(s, kind);
                tx.request_poll();
            });
            frames(&mut rt, 90);
            let rect = |key| rt.presented(key).unwrap().0;
            let [_, stage, _, tall] = rect("mini-stage");
            let [_, top, _, room] = rect("lyrics-page-said");
            assert!(top >= stage && top + room <= stage + tall, "{kind}");
            assert!(room >= high, "{kind}: {high} in {room}");
            if let Some(button) = button {
                let [_, y, _, h] = rect(button);
                let over = if kind == "missing" {
                    top + (room + high) * 0.5
                } else {
                    top
                };
                assert!(y >= over, "{kind}: the button at {y}, over it to {over}");
                assert!(
                    y + h <= stage + tall,
                    "{kind}: the button ends at {}",
                    y + h
                );
            }
        }
    }

    #[test]
    fn what_is_sung_can_be_seen_with_the_colours_of_the_system_too() {
        let _scope = HeadlessScopeGuard::enter();
        for forced in [false, true] {
            let mut s = crate::probe::start("still-lyrics", true).unwrap();
            crate::lyrics::time_words(&mut s);
            s.settings.mini_lyrics = true;
            s.settings.reduce_motion = featherplay_store::ReduceMotion::On;
            s.player.as_mut().unwrap().playing = false;
            s.position_ms = 44_800;
            if forced {
                let [window, text] = [rune::Color::BLACK, rune::Color::WHITE];
                s.system_contrast = Some(rune::SystemContrast {
                    window,
                    text,
                    highlight: text,
                    highlight_text: window,
                    disabled: text,
                    button: window,
                    button_text: text,
                    link: text,
                });
                s.update_theme();
            }
            toggle(&mut s);
            let mut rt = runtime(s);
            frames(&mut rt, 60);
            let first = crate::lyrics::regressions::line_key(&rt).unwrap();
            let line = format!("{}-line-4", first.split("-line-").next().unwrap());
            let mut light = |ms| {
                rt.update(move |s, tx| {
                    s.position_ms = ms;
                    tx.request_poll();
                });
                frames(&mut rt, 60);
                let image = rt.capture_subtree_pixels(&line).unwrap();
                let rgba = image.rgba();
                let (pixels, _) = rgba.as_chunks::<4>();
                let light = |p: &[u8; 4]| u64::from(p[0]) * u64::from(p[3]) / 255;
                pixels.iter().map(light).sum::<u64>()
            };
            let [early, late] = [light(45_000), light(49_000)];
            assert!(
                late > early + early / 50,
                "forced {forced}: {early} to {late}"
            );
        }
    }

    #[test]
    fn escape_gives_back_the_level_and_the_mute_from_before_a_drag() {
        use crate::controls::{Turned, turn_volume, volume_shows};
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime(crate::probe::start("still-mini-player", true).unwrap());
        rt.update(|s, tx| {
            turn_volume(s, Turned::Set(0.5));
            turn_volume(s, Turned::Mute);
            s.mini.moves.volume.show(tx.clock());
            tx.request_poll();
        });
        frames(&mut rt, 40);
        let before = volume_shows(&rt.state);
        assert_eq!(before, (0.5, true));
        let [x, y, w, h] = rt.presented("mini-level").unwrap().0;
        for closes in [false, true] {
            rt.update(|s, tx| {
                s.mini.moves.volume.show(tx.clock());
                tx.request_poll();
            });
            frames(&mut rt, 40);
            rt.pointer_down(x + w * 0.5, y + h * 0.5);
            rt.pointer_move(x + w * 0.5, y + h * 0.2);
            frames(&mut rt, 1);
            assert!(!volume_shows(&rt.state).1, "the drag is heard");
            if closes {
                rt.update(|s, _| toggle(s));
            } else {
                rt.key(rune::Key::Escape.into());
                rt.key_up(rune::Key::Escape.into());
            }
            frames(&mut rt, 1);
            assert_eq!(volume_shows(&rt.state), before, "closes: {closes}");
            assert_eq!(is_open(&rt.state), !closes);
            rt.pointer_up(x + w * 0.5, y + h * 0.2);
            frames(&mut rt, 1);
            assert_eq!(volume_shows(&rt.state), before, "closes: {closes}");
        }
    }

    #[test]
    fn an_empty_panel_offers_the_library_first() {
        use crate::browse::tests::type_key;
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-mini-player", true).unwrap();
        s.player = None;
        let mut rt = runtime(s);
        let open = |rt: &rune::Runtime<crate::State>| {
            let el = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("mini-open"))
                .unwrap();
            el.opacity * el.layer_opacity
        };
        // Open is the main action even before the pointer or focus arrives.
        assert!(open(&rt) > 0.99);
        assert!(rt.find("mini-play").is_none() && rt.find("mini-seek").is_none());
        type_key(&mut rt, rune::Key::Tab, rune::Mods::NONE);
        frames(&mut rt, 20);
        assert!(open(&rt) > 0.99);
        assert_eq!(rt.presented_focus_key(), Some("mini-open"));
        type_key(&mut rt, rune::Key::Enter, rune::Mods::NONE);
        assert!(!is_open(&rt.state));
    }

    #[test]
    fn mini_unpin_closes_only_when_the_click_activates_the_panel() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime(crate::probe::start("still-mini-player", true).unwrap());
        frames(&mut rt, 30);
        rt.window_focus(true);
        for focused in [true, false] {
            rt.click("mini-pin");
            rt.frame(0.);
            assert!(rt.state.mini.pinned);
            rt.window_focus(focused);
            let (x, y) = rt.find("mini-pin").unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.);
            assert!(!rt.state.mini.pinned);
            assert_eq!(is_open(&rt.state), focused, "focused = {focused}");
        }
    }

    #[test]
    fn the_names_stay_centred_beside_the_cover_when_the_buttons_appear() {
        let _scope = HeadlessScopeGuard::enter();
        for large in [false, true] {
            for name in ["Origami", "Watching Seabirds Soar (Harmony)"] {
                for credit in [true, false] {
                    let mut s = crate::probe::start("still-mini-player", true).unwrap();
                    s.settings.mini_large = large;
                    let track = s.player.as_mut().unwrap().current.as_mut().unwrap();
                    track.title = name.into();
                    if !credit {
                        track.artists.clear();
                    }
                    let by = crate::controls::artists(track);
                    let mut rt = runtime(s);
                    let at = layout(&rt.state);
                    let centre = at.art[1] + at.cover * 0.5;
                    let bounds = |rt: &rune::Runtime<crate::State>| {
                        let elements = rt.elements();
                        let text = |value: &str| {
                            elements
                                .iter()
                                .find(|e| e.text.as_deref() == Some(value))
                                .unwrap()
                                .rect
                        };
                        let title = text(name);
                        let last = if credit { text(&by) } else { title };
                        (title[1], last[1] + last[3])
                    };
                    let (top, bottom) = bounds(&rt);
                    assert!(
                        ((top + bottom) * 0.5 - centre).abs() <= 4.,
                        "{name}, credit {credit}: {top} to {bottom}, cover centred at {centre}"
                    );
                    rt.pointer_move(30., 40.);
                    frames(&mut rt, 30);
                    assert!(rt.presented("mini-size-slot").unwrap().1 > 0.99);
                    assert_eq!(bounds(&rt), (top, bottom));
                    let [_, y, _, h] = rt.presented("mini-size").unwrap().0;
                    assert!(top >= y + h);
                }
            }
        }
    }

    #[test]
    fn a_long_first_word_wraps_between_the_window_tools_and_the_ratings() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-mini-player", true).unwrap();
        s.settings.mini_large = true;
        let name = format!("{} live", "W".repeat(48));
        s.player.as_mut().unwrap().current.as_mut().unwrap().title = name.clone();
        let mut rt = runtime(s);
        frames(&mut rt, 30);
        let elements = rt.elements();
        let title = elements
            .iter()
            .find(|e| e.text.as_ref() == Some(&name))
            .unwrap();
        assert!(title.text_cut && title.wrap);
        assert_eq!(title.help.as_ref(), Some(&name));
        assert!(title.text_size.unwrap()[0] <= title.rect[2] + 1.);
        let rect = |key| rt.presented(key).unwrap().0;
        let ([_, close, _, tall], [_, like, ..]) = (rect("mini-close"), rect("mini-like"));
        // The title clears the window buttons and the rating signs.
        let [_, top, _, high] = title.rect;
        assert!(top >= close + tall, "from {top}");
        assert!(top + high <= like + 8., "to {}", top + high);
        assert!(
            title.rect[0] + title.rect[2] <= layout(&rt.state).beside.iter().sum::<f32>() + 0.1
        );

        let name = "Everything Remembered Somewhere";
        rt.update(|s, _| s.player.as_mut().unwrap().current.as_mut().unwrap().title = name.into());
        frames(&mut rt, 30);
        let title = rt
            .elements()
            .into_iter()
            .find(|e| e.text.as_deref() == Some(name))
            .unwrap();
        assert!(title.text_cut);
        assert_eq!(title.rect[2], layout(&rt.state).beside[1]);
    }

    #[test]
    fn mini_turns_round_while_it_closes_and_rests_when_it_is_there() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime(crate::probe::start("still-mini-player", true).unwrap());
        let open = |rt: &rune::Runtime<crate::State>| rt.state.mini.moves.at().open;
        frames(&mut rt, 90);
        assert_eq!((open(&rt), rt.wake_deadline()), (1., None));
        let turn = |rt: &mut rune::Runtime<crate::State>| {
            rt.update(|s, tx| {
                toggle(s);
                tx.request_poll();
            });
        };
        turn(&mut rt);
        frames(&mut rt, 4);
        let half = open(&rt);
        assert!(0. < half && half < 1., "closing at {half}");
        turn(&mut rt);
        frames(&mut rt, 1);
        let next = open(&rt);
        assert!((next - half).abs() < 0.25, "jumped from {half} to {next}");
        frames(&mut rt, 90);
        assert_eq!((open(&rt), rt.wake_deadline()), (1., None));
    }
}
