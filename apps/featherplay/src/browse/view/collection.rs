//! A stationary head beside the list, or a short head above it on narrow pages.
use std::time::Duration;

use featherplay_core::{model::ArtistId, text::plain, trn};
use featherplay_ytm::convert::bare_playlist_id;
use rune::{Color, El, Family, TextStyle, Tx, col, el, icon, row};

use super::{Action, Detail, State, Toggle, play_all, playlist, toggle_saved};
use crate::album_actions;
use crate::ui::parts::{self, Glyph, Say, button, choice, list, slots};
use crate::ui::tokens::{Type, radius, space};
use crate::ui::{Icon, Theme, face, line, motion, muted, target, title};

impl crate::browse::Browse {
    pub(crate) fn album(&self) -> Option<album_actions::Album<'_>> {
        let Detail::Album(id) = self.detail.as_ref()? else {
            return None;
        };
        Some(album_actions::Album {
            source: self.source.as_ref()?,
            id,
            title: &self.content.title,
            by: &self.content.subtitle,
            cover: self.content.cover.as_deref(),
            tracks: self.content.groups.first()?.rows.tracks()?,
        })
    }
}

/// How high the line over the rows is.
pub(super) const TOOLS: f32 = crate::ui::tokens::height::LIST_HEAD;

#[derive(Clone, Copy)]
pub(crate) struct Layout {
    pub side: f32,
    pub gap: f32,
    pub list: f32,
    pub stacked: bool,
}

impl Layout {
    pub(in crate::browse) fn cover_corner(side: f32, detail: Option<&Detail>) -> f32 {
        if matches!(detail, Some(Detail::Artist(_))) {
            side / 2.
        } else if side > 300. {
            16.
        } else {
            8.
        }
    }

    pub fn new(width: f32, height: f32) -> Self {
        // Leave the title, credits and actions the same room above the player at any zoom.
        const MIN_SIDE: f32 = 216.;
        let room = height - 420.;
        let stacked = width < 656. || room < MIN_SIDE;
        let gap = if width >= 1000. {
            40.
        } else if width >= 760. {
            32.
        } else {
            28.
        };
        let side = if stacked {
            (width * 0.26).clamp(72., 112.)
        } else {
            let ideal = if width < 850. {
                (width * 0.29).clamp(MIN_SIDE, 220.)
            } else {
                (width * 0.35).min(440.)
            };
            ideal.min(room).floor()
        };
        Self {
            side,
            gap,
            list: if stacked { width } else { width - side - gap },
            stacked,
        }
    }

    /// `list`, `width` wide without its gutters, and what is known of it at its left.
    pub fn beside(self, s: &State, head: El, list: El, (width, gutter): (f32, f32)) -> El {
        // The small rows reach past the art. Leave room inside the scroll
        // clip for their ground and keyboard outline, holding the art still.
        let inset = space::ROW_REACH + 2.;
        let room = self.side + 2. * inset;
        let head = crate::ui::from_edge(head, s.class().lead())
            .px(inset)
            .mx(-inset)
            .w(room)
            .min_w(room)
            .max_w(room)
            .pb(s.class().foot() + 8.);
        row()
            .w_full()
            .grow(1.)
            .min_h(0.)
            .items_start()
            .gap(self.gap)
            .child(head.h_full())
            .child(list.max_w(width + 2. * gutter).h_full())
    }

    pub(super) fn text_width(self) -> f32 {
        if self.stacked {
            self.list - self.side - 16.
        } else {
            self.side
        }
    }

    pub(super) fn head(self, cover: El, info: El, actions: El) -> El {
        let text = info
            .key("header-info")
            .min_w(0.)
            .child(actions.mt(if self.stacked { 8. } else { 16. }));
        let cover = cover.key("header-cover");
        if self.stacked {
            row()
                .w_full()
                .gap(16.)
                .items_start()
                .child(cover)
                .child(text.grow(1.))
        } else {
            col()
                .w(self.side)
                .gap(16.)
                .child(cover)
                .child(text.w_full())
        }
    }

    pub(super) fn info(self, s: &State, kind: &str, name: &str, by: &str) -> El {
        let data = &s.browse.content;
        let year = data.album.as_ref().and_then(|album| album.year.as_deref());
        self.info_by(s, kind, name, (by, year), data.maker.as_ref(), El::w_full)
    }

    /// `maker` has a page, which `by` opens.
    pub(super) fn info_by(
        self,
        s: &State,
        kind: &str,
        name: &str,
        (by, year): (&str, Option<&str>),
        maker: Option<&ArtistId>,
        heading: impl FnOnce(El) -> El,
    ) -> El {
        let t = &s.theme;
        let (font, leading) = if self.stacked {
            (20., 26.)
        } else if self.side >= 320. {
            (30., 36.)
        } else {
            (24., 30.)
        };
        let title = title(t, name, font)
            .font(
                TextStyle::new(font, 800.)
                    .family(Family::Named("Manrope"))
                    .lh(leading)
                    .tracking(-0.02 * font),
            )
            .role("heading")
            .label(name)
            .max_lines(2)
            .wrap_anywhere()
            .help_when_truncated(name);
        let title = if crate::browse::showing_liked(s) {
            s.browse.shelf.coming.fresh(title)
        } else {
            title
        };
        let mut info = col()
            .gap(4.)
            .child(muted(t, kind).w_full().help_when_truncated(kind))
            .child(heading(title));
        let mut credit = row().w_full().center_y().gap(6.);
        if !by.is_empty() {
            let data = &s.browse.content;
            let name = plain(by);
            let text = parts::say(&name, Type::RowTitle, t.text)
                .min_w(0.)
                .shrink()
                .help_when_truncated(by);
            let portrait = data.avatar.as_deref().map(|url| s.artist(Some(url), 24.));
            let maker = if let Some(id) = maker {
                let id = id.clone();
                let generation = s.browse.generation;
                let link = target(t, "album-artist", &name)
                    .h(32.)
                    .self_start()
                    .max_w(self.text_width())
                    .gap(8.)
                    .children(portrait);
                button::name(s, link, text, t.text).on_press(move |s: &mut State| {
                    if s.browse.generation == generation {
                        super::open(s, Detail::Artist(id.clone()));
                    }
                })
            } else {
                row().center_y().gap(8.).children(portrait).child(text)
            };
            credit = credit.child(maker.min_w(0.).shrink());
        }
        let year = year.filter(|value| !value.is_empty());
        if let Some(year) = year {
            if !by.is_empty() {
                credit = credit.child(parts::say("·", Type::RowTitle, t.text).a11y_hidden());
            }
            credit = credit.child(parts::say(&plain(year), Type::RowTitle, t.text));
        }
        if !by.is_empty() || year.is_some() {
            info = info.child(credit);
        }
        if let Some((kind, id)) = &s.browse.content.stats
            && let Some(stats) = crate::stats::counts_line(s, *kind, id)
        {
            info = info.child(muted(t, &stats).w_full().help_when_truncated(&stats));
        }
        info
    }
}

/// A row under the header. Its contents line up with the cover.
pub(super) fn small_row(s: &State, key: &str, label: &str) -> El {
    let reach = space::ROW_REACH;
    let base = target(&s.theme, key, label)
        .mx(-reach)
        .px(reach)
        .radius(radius::ROW)
        .focus_ring(2., 0., s.look.ink);
    let base = if s.theme.hover_held {
        base.press_fill(s.theme.selected())
    } else {
        // Keyboard focus lights the same ground as the pointer.
        let ground = el()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .radius(radius::ROW)
            .group_fill(s.look.hover)
            .group_press()
            .press_fill(s.theme.selected());
        base.hover_group().press_group().child(ground)
    };
    motion::touch(base, s.wheel.reduced.get())
}

fn duration(total: Duration) -> String {
    if total.is_zero() {
        return String::new();
    }
    let hours = |h: u64| trn!("{n} hour" | "{n} hours" % h);
    let mins = |m: u64| trn!("{n} minute" | "{n} minutes" % m);
    match crate::ui::times::whole(total) {
        (0, m) => mins(m),
        (h, 0) => hours(h),
        (h, m) => format!("{} {}", hours(h), mins(m)),
    }
}

fn liked_colour(t: &Theme) -> Color {
    Color::srgb(if t.dark { 0xff3b55 } else { 0xcc1036 })
}

pub(in crate::browse) fn portrait(s: &State, url: Option<&str>, size: f32) -> (El, f32) {
    if let Some(url) = url.filter(|url| !url.is_empty()) {
        (s.artist(Some(url), size), size)
    } else {
        let side = size.min(220.);
        (
            row()
                .size(side, side)
                .radius(side / 2.)
                .center()
                .fill(s.theme.raised)
                .child(Icon::Person.element(side * 0.45, s.theme.dim)),
            side,
        )
    }
}

/// What the videos are, where the songs say who is in there most.
pub(super) fn about_videos(s: &State) -> El {
    let line = s.tr(
        /* tr */ "Videos you liked that aren't songs, here or elsewhere.",
    );
    crate::ui::parts::words(&line, Type::SecondLine, s.look.ink2)
}

/// The other actions keep their places when playback starts or stops.
pub(super) fn play_width(s: &State) -> f32 {
    let wide = |name| slots::wide(&s.tr(name), Type::RowTitle.style(), 0.);
    wide("Play").max(wide("Pause"))
}

pub(super) fn header(s: &State, layout: Layout) -> El {
    let t = &s.theme;
    let b = &s.browse;
    let data = &b.content;
    let size = layout.side;
    let known = crate::browse::playlist_id(s)
        .filter(|_| data.title.is_empty())
        .and_then(|id| s.home.known(bare_playlist_id(&id.0)));
    let liked = crate::browse::showing_liked(s);
    let brand = liked_colour(t);
    let corner = Layout::cover_corner(size, b.detail.as_ref());
    let cover = if liked {
        let tile = row().size(size, size).center();
        let (tile, ink) = if t.high_contrast {
            (tile.fill(t.solid), t.on_solid)
        } else {
            (
                tile.linear_gradient(
                    135f32.to_radians(),
                    [(0., brand), (1., Color::srgb(0x7a0e20))],
                ),
                Color::WHITE,
            )
        };
        tile.child(Icon::Unlike.element(88., ink)).radius(corner)
    } else {
        super::covers::header(s, size, || {
            if let Some((_, Some(url))) = known {
                (s.image_in(Some(url), size, corner), size)
            } else if let Some(Detail::Playlist(id) | Detail::SavedShow(id, _)) = &b.detail
                && let Some(four) = super::of_songs(s, id, size, 2.)
            {
                (four.clip_rounded(corner), size)
            } else {
                let side = size.min(220.);
                (s.image_in(None, side, corner), side)
            }
        })
    };
    let album = matches!(b.detail, Some(Detail::Album(_)));
    let kind = s.tr(if data.podcast {
        "Podcast"
    } else if album {
        "Album"
    } else {
        "Playlist"
    });
    let by = data.subtitle.as_str();
    let videos = crate::browse::showing_videos(s);
    let choice = super::liked::choice(s).is_some();
    let name = if videos {
        s.tr(/* tr */ "Liked videos")
    } else if liked {
        s.tr("Liked songs")
    } else {
        plain(known.map_or(&data.title, |(name, _)| name)).into_owned()
    };
    let same_show = data.podcast && plain(by).trim().eq_ignore_ascii_case(name.trim());
    let mut info = layout.info(s, &kind, &name, if liked || same_show { "" } else { by });
    let n = data.groups.first().map_or(0, |g| g.rows.len());
    if data.podcast && n != 0 {
        let count = if data.show_rest.is_some() {
            trn!("{n} episode loaded" | "{n} episodes loaded" % n)
        } else {
            trn!("{n} episode" | "{n} episodes" % n)
        };
        let duration = (!data.length.is_zero()).then(|| crate::ui::times::minutes(data.length));
        let summary = if let Some(time) = duration {
            let line = format!("{count} · {time}");
            if crate::ui::figures::wide(&line, Type::SecondLine) <= layout.text_width() {
                line
            } else {
                format!("{count}\n{time}")
            }
        } else {
            count
        };
        info = info.child(
            crate::ui::parts::words(&summary, Type::SecondLine, t.dim)
                .w_full()
                .key("show-length")
                .wrap_anywhere(),
        );
    }
    let room = layout.text_width();
    let compact = room < 320.;
    let side = if compact { 36. } else { 40. };
    // What comes with the songs goes before what is here, which keeps the keyboard.
    let mut actions = row()
        .key("header-actions")
        .gap(if compact { 4. } else { 8. })
        .center_y()
        .w_full()
        .flex_wrap();
    if n > 0 || choice {
        let index = b.order.index(0);
        let first = b.pick(0, index.unwrap_or_default());
        let can_start = n > 0 && index.is_some();
        // Find changes what can be started, but the queue can still pause and resume.
        let can_play = can_start || (n > 0 && crate::browse::plays(s) != list::Now::No);
        let rests = |el: El, enabled: bool| {
            motion::rests(
                el.disabled(!enabled),
                !enabled,
                motion::PATIENCE as f32,
                s.wheel.reduced.get(),
            )
        };
        let (play, plays, act) = play_all(s, first);
        let icon = if plays { Icon::Pause } else { Icon::Play };
        let primary = pill(t, "browse-play-0", &play, icon, true);
        let word = play_width(s);
        let primary = if !compact {
            primary.w(word + 16. + 18. + 8. + 20.)
        } else if word + 42. + 120. <= room {
            primary.w(word + 42.).h(side).px(10.).gap(4.)
        } else {
            face(
                t,
                target(t, "browse-play-0", &play).fill(t.solid),
                side / 2.,
                0.96,
                t.solid_states(),
            )
            .w(word + 18.)
            .px(9.)
            .h(side)
            .child(line(&play, 14., 600., t.on_solid))
        };
        actions = actions.child(rests(primary.on_press(act), can_play));
        if !data.podcast {
            actions = actions.child(rests(
                (if room >= 380. {
                    pill(t, "browse-shuffle", &s.tr("Shuffle"), Icon::Shuffle, false)
                } else {
                    tool(s, "browse-shuffle", &s.tr("Shuffle"), Glyph::Shuffle, side)
                })
                .on_press(move |s: &mut State| first.activate(s, Action::Shuffle)),
                can_start,
            ));
        }
    }
    let saved = match &data.toggle {
        Some(Toggle::Album(_, saved)) => Some(*saved),
        _ if data.podcast && s.signed_in => data.as_playlist().and_then(|p| p.saved),
        _ => playlist(s)
            .filter(|p| !p.summary.owned)
            .and_then(|p| p.saved.or_else(|| (!s.signed_in).then_some(false))),
    };
    if let Some(saved) = saved {
        actions = actions.child(
            save(s, saved)
                .size(side, side)
                .radius(side / 2.)
                .fill(t.selected()),
        );
    }
    if let Some(album) = b.album() {
        actions = actions.child(album_actions::toolbar(s, album.source.clone(), side));
    }
    if crate::browse::playlist_id(s).is_some() {
        actions = actions.child(crate::playlists::toolbar(s, side, t.selected()));
    }
    let mut head = layout.head(cover.a11y_hidden(), info, actions);
    if !layout.stacked && layout.side >= 220. && !data.frequent.is_empty() {
        let mut most = col()
            .w_full()
            .gap(4.)
            .mt(12.)
            .child(muted(t, &s.tr("Most in here")));
        for (artist, count) in &data.frequent {
            let name = plain(artist).into_owned();
            let label = format!("{name}, {count}");
            let key = format!("playlist-artist-{artist}");
            let generation = b.generation;
            let name_label = parts::say(&name, Type::Text, t.text)
                .min_w(0.)
                .grow(1.)
                .help_when_truncated(&name);
            let item = small_row(s, &key, &label)
                .h(40.)
                .gap(8.)
                .child(Icon::Search.element(16., t.dim))
                .child(name_label)
                .child(crate::ui::figures::label(
                    &count.to_string(),
                    Type::SecondLine,
                    t.dim,
                ))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if s.browse.generation != generation {
                        return;
                    }
                    s.browse.order.find = rune::TextEdit::new(name.clone());
                    super::super::open_find(s);
                    super::reorder(s);
                    tx.focus("browse-find", false);
                });
            most = most.child(item);
        }
        head = head.child(if liked {
            b.shelf.coming.fresh(most)
        } else {
            most
        });
    }
    if videos && !layout.stacked {
        let about = about_videos(s).w_full().mt(12.);
        head = head.child(b.shelf.coming.fresh(about));
    }
    head
}

/// The two lists of Liked songs, and how wide their names are.
fn lists(s: &State, of: &super::liked::Choice) -> (El, f32) {
    let still = s.wheel.reduced.get();
    let names = of.names.each_ref().map(String::as_str);
    let chosen = usize::from(of.videos);
    let chips = choice::Chips {
        key: "liked-lists",
        names: &names,
        chosen: Some(chosen),
        tab: true,
        room: f32::INFINITY,
        still,
    };
    let base = row().ml(-space::TAB_REACH);
    let row = choice::chips(&s.look, base, &chips, |i| {
        let say = Say::new(["liked-songs-list", "liked-videos-list"][i], names[i]);
        crate::ui::parts::target(&s.look, say, false)
            .on_press(move |s: &mut State| super::liked::choose(s, i == 1))
    });
    let wide = |name: &str| crate::ui::figures::wide(name, Type::RowTitle) + 2. * space::TAB_REACH;
    let wide = names.map(wide).iter().sum::<f32>() + 4.;
    (row, wide - space::TAB_REACH)
}

pub(super) fn tools(s: &State, width: f32, choice: Option<&super::liked::Choice>) -> El {
    let b = &s.browse;
    let data = &b.content;
    let n = data.groups.first().map_or(0, |g| g.rows.len());
    let mut bar = row().w_full().h(TOOLS).center_y().gap(8.);
    let playlist = data.list_id().is_some() && n > 0;
    if playlist && b.order.finding {
        return bar.child(super::find(s, width));
    }
    if let Some(choice) = choice {
        let (lists, wide) = lists(s, choice);
        bar = bar.child(lists);
        // The length is the first to go, and never cut.
        let time = duration(data.length);
        let words = crate::ui::figures::wide(&time, Type::SecondLine);
        let tools = 36. + super::sort::wide(s, width);
        if n > 0 && !time.is_empty() && wide + words + tools + 4. * 8. <= width {
            let time = crate::ui::figures::in_line(muted(&s.theme, &time), &time);
            bar = bar.child(b.shelf.coming.fresh(time));
        }
    } else if data.podcast {
        if playlist {
            bar = bar
                .child(super::sort::button(s, width))
                .child(super::sort::hide_played(s));
        }
    } else {
        let count = trn!("{n} song" | "{n} songs" % n);
        bar = bar.child(
            crate::ui::figures::in_line(line(&count, 14., 650., s.theme.text), &count)
                .shrink()
                .min_w(0.)
                .help_when_truncated(&count),
        );
    }
    if choice.is_none() && !data.podcast && !data.length.is_zero() && width > 340. {
        let time = duration(data.length);
        bar = bar.child(
            crate::ui::figures::in_line(muted(&s.theme, &time), &time)
                .min_w(0.)
                .shrink()
                .help_when_truncated(&time),
        );
    }
    bar = bar.child(el().grow(1.));
    if data.plays.any() && width > 360. {
        bar = bar.child(muted(&s.theme, &s.tr("Plays")).mr(130.));
    }
    if playlist {
        let name = s.tr(if data.show_rest.is_some() {
            "Find in loaded episodes"
        } else if data.podcast {
            "Find an episode"
        } else {
            "Find in playlist"
        });
        let find = list::tool(
            &s.look,
            Say::new("playlist-find", &name).hint("Ctrl F"),
            Glyph::Search,
            None,
            false,
        )
        .on_press(|s: &mut State, tx: &mut Tx| {
            super::super::open_find(s);
            tx.focus("browse-find", false);
        });
        bar = bar.child(find);
        if !data.podcast {
            bar = bar.child(super::sort::button(s, width));
        }
    }
    bar
}

pub(super) fn tool(s: &State, key: &str, name: &str, glyph: Glyph, side: f32) -> El {
    list::tool(&s.look, Say::new(key, name), glyph, None, false)
        .size(side, side)
        .radius(side / 2.)
        .fill(s.theme.selected())
}

pub(super) fn pill(t: &Theme, id: &str, label: &str, glyph: Icon, solid: bool) -> El {
    let (fill, ink, states) = if solid {
        (t.solid, t.on_solid, t.solid_states())
    } else {
        (
            t.selected(),
            t.text,
            (t.overlay(0.06, 0.05), t.overlay(0.16, 0.13)),
        )
    };
    face(t, target(t, id, label).fill(fill), 20., 0.96, states)
        .h(40.)
        .pl(16.)
        .pr(20.)
        .gap(8.)
        .shrink()
        .child(glyph.element(18., ink))
        .child(
            line(label, 14., 600., ink)
                .min_w(0.)
                .shrink()
                .help_when_truncated(label),
        )
}

fn save(s: &State, saved: bool) -> El {
    static BOOKMARK: rune::Icon = rune::Icon {
        name: "featherplay-bookmark",
        view: 24.,
        body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" d="M7 4.5 H17 A1 1 0 0 1 18 5.5 V19.5 L12 15.6 L6 19.5 V5.5 A1 1 0 0 1 7 4.5 Z"/>"#,
    };
    static SAVED: rune::Icon = rune::Icon {
        name: "featherplay-bookmark-filled",
        view: 24.,
        body: r#"<path fill="currentColor" d="M7 3.55 H17 A1.95 1.95 0 0 1 18.95 5.5 V19.5 A0.95 0.95 0 0 1 17.48 20.3 L12 16.74 L6.52 20.3 A0.95 0.95 0 0 1 5.05 19.5 V5.5 A1.95 1.95 0 0 1 7 3.55 Z"/>"#,
    };
    let t = &s.theme;
    let generation = s.browse.generation;
    let busy = s.browse.content.saving || crate::playlists::saving(s);
    let waits = super::removal::runs(s);
    let label = s.tr(if busy {
        "Loading"
    } else if saved {
        "Remove from library"
    } else {
        "Save to library"
    });
    let mut base = target(t, "browse-save", &label);
    if waits {
        base = base.description(super::removal::wait(s));
    }
    face(t, base, 20., 0.96, (t.hover, t.pressed()))
        .size(40., 40.)
        .disabled(busy || waits)
        .help(t.tooltip(&label))
        .child(
            icon(if saved { &SAVED } else { &BOOKMARK }, 24.).color(if busy || waits {
                t.dim
            } else {
                t.text
            }),
        )
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if s.browse.generation != generation {
                return;
            }
            if s.browse.content.podcast {
                crate::browse::podcasts::save(s, saved, tx);
            } else if saved
                && let Some(p) = playlist(s).filter(|p| s.home.web_playlist(&p.summary.id.0))
            {
                let mut card = p.summary.clone();
                card.web_only = true;
                crate::browse::remove(s, vec![featherplay_ytm::HomeItem::Playlist(card)], tx);
            } else if playlist(s).is_some()
                && let Some(source) = s.browse.source.clone()
            {
                crate::playlists::toggle_library(s, source);
            } else {
                toggle_saved(s, generation);
            }
        })
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn short_windows_keep_play_above_the_bar() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for page in ["album", "long-playlist", "podcast"] {
        let mut s = crate::probe::start(page, true).unwrap();
        s.browse.content.title = "Music to listen to on the long train ride home".into();
        s.browse.content.subtitle = "A long description of the music in this collection".into();
        let mut rt = crate::browse::tests::still(s, (1100., 760.));
        for (width, height, zoom) in [
            (1100., 760., 125),
            (1100., 760., 150),
            (480., 600., 100),
            (480., 600., 150),
        ] {
            rt.set_viewport((width, height), 1.);
            rt.update(|s, _| s.settings.zoom = zoom);
            rt.frame(0.);
            rt.settle_all();
            let [_, y, _, h] = rt.presented("browse-play-0").unwrap().0;
            let bar = rt.presented("player-bar").unwrap().0[1];
            assert!(
                y + h <= bar,
                "{page} at {width} {zoom}%: {} vs {bar}",
                y + h
            );
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn resizing_a_short_window_keeps_the_song_in_place() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-long-playlist", true).unwrap();
    let list = crate::scene::list(&s);
    let mut rt = crate::browse::tests::still(s, (1100., 640.));
    rt.update(|_, tx| tx.scroll_to_instant(list, 0., 530.));
    rt.frame(0.);
    let start = rt.presented("playlist-pick-12").unwrap().0[1];
    for height in (630..641).rev().chain(630..641) {
        rt.set_viewport((1100., height as f32), 1.);
        rt.frame(1. / 60.);
        assert_eq!(rt.presented("browse-head").is_some(), height >= 636);
        let y = rt.presented("playlist-pick-12").unwrap().0[1];
        assert!((y - start).abs() <= 1., "{height}: {start} to {y}");
    }
}
