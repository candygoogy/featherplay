//! The current song and a featured pick share the same artwork, title and
//! action positions. Narrow pages fold the shortcuts underneath.
use std::f32::consts::FRAC_PI_2;

use featherplay_controller::{controller::Action, place::Place};
use featherplay_core::{
    model::{ArtistId, LikeStatus, Track},
    text::plain,
};
use featherplay_ytm::{ApiError, HomeItem};
use rune::{Color, El, col, el, row};

use super::{origin, shelves, shortcuts};
use crate::ui::light::Band;
use crate::ui::look::laid;
use crate::ui::parts::pop::Aimed as _;
use crate::ui::tokens::{radius, space};
use crate::ui::{
    Icon, Theme, contrast, face, heading, heading_style, hit, line, motion, target, times,
    track_duration,
};
use crate::{Page, State, art, browse, menus, playlists, queue, quick};

mod edge;
pub(super) use edge::Edge;

const GAP: f32 = 24.;
const CREDIT: f32 = 22.;
const CAPTION: f32 = 20.;

/// Keep shortcuts and episodes in their place while there is no pick yet, and when
/// none came.
pub(super) fn holds_place(s: &State) -> bool {
    s.home.tab == super::Tab::Feed
        && s.current().is_none()
        && s.home.feed.shelves.is_empty()
        && (shortcuts::visible(s) || s.home.listening.is_some())
}

/// Why no pick came, when that is said in its place.
pub(super) fn failed(s: &State) -> Option<&ApiError> {
    let error = s.home.error.as_ref().or(s.home.tried.as_ref());
    error.filter(|_| holds_place(s) && !super::first::shown(s))
}

/// Whether the first answer is awaited that brings the pick of an account. Who has
/// no account gets another beginning, and what plays already stands here.
pub(super) fn awaits(s: &State) -> bool {
    s.home.tab == super::Tab::Feed
        && s.signed_in
        && s.current().is_none()
        && s.home.feed.shelves.is_empty()
        && s.home.waiting()
}

pub(super) fn top(s: &State, width: f32, under: f32) -> Option<El> {
    let beside = width >= 1056. && shortcuts::visible(s);
    let queue = s.current().is_some() && !s.queue_visible();
    let card = if beside {
        (width * 0.62)
            .round()
            .clamp(708., (width - GAP - 324.).min(1100.))
    } else {
        width.min(1388.)
    };
    // Choose once for both positions of Up next. Smaller windows show it over Home.
    let narrowest = if s.class() >= crate::ui::size::Class::Wide {
        width + under - crate::scene::PANEL
    } else {
        width
    };
    let Some(band) = hero(s, card, narrowest.min(card), queue) else {
        return shortcuts::row_view(s, width, false);
    };
    let available = if beside { width - card - GAP } else { width };
    let group = if beside { row() } else { col() };
    let band = band.key("home-feature");
    let mut group = group.w(width).gap(GAP).mount_whole().child(band);
    if let Some(tiles) = shortcuts::row_view(s, available, beside) {
        group = group.child(tiles);
    }
    Some(group)
}

fn surface(t: &Theme, colour: Option<Color>, grey: Option<Band>) -> (Color, Color) {
    if t.high_contrast {
        return (t.panel, t.dim);
    }
    let [l, a, b, _] = colour.unwrap_or(Color::BLACK).to_oklab();
    let chroma = a.hypot(b);
    let tint = |light: f32, strength: f32| {
        let scale = if chroma < 0.03 { 0. } else { strength / chroma };
        Color::from_oklab_mapped([light, a * scale, b * scale, 1.])
    };
    let ground = if t.dark {
        tint(l.clamp(0.31, 0.35), chroma.min(0.06))
    } else if chroma < 0.03 {
        tint(l.clamp(0.93, 0.95), 0.)
    } else {
        tint(l.clamp(0.89, 0.92), chroma.min(0.035))
    };
    let ground = grey.map_or(ground, |band| band.tint_grey(ground));
    if contrast(ground, t.text) < 4.5 {
        return (t.panel, t.dim);
    }
    let muted = t.overlay(0.749, 0.702);
    // Measure the named palettes on the song's colour. Keep the original
    // choice of ink for files with their own colours.
    let sample = if t.named { laid(ground, muted) } else { muted };
    let ink = if contrast(ground, sample) >= 4.5 {
        muted
    } else {
        t.text
    };
    (ground, ink)
}

#[test]
fn a_monochrome_cover_keeps_the_home_band_in_theme() {
    use featherplay_store::{ColourTheme, Settings};

    let cover = Some(Color::srgb(0x808080));
    for colour_theme in ColourTheme::ALL {
        let settings = Settings {
            colour_theme,
            ..Settings::default()
        };
        for dark in [true, false] {
            let t = Theme::new(&settings, dark);
            let band = crate::ui::look::Look::new(&t).light.band;
            let (ground, ink) = surface(&t, cover, band);
            assert!(
                contrast(ground, laid(ground, ink)) >= 4.5,
                "{colour_theme:?}"
            );
            if colour_theme == ColourTheme::Default {
                assert_eq!((ground, ink), surface(&t, cover, None));
            } else if matches!(
                colour_theme,
                ColourTheme::CatppuccinMocha | ColourTheme::CatppuccinLatte
            ) {
                let [_, a, b, _] = t.bg.to_oklab();
                let [_, x, y, _] = ground.to_oklab();
                assert!(a * x + b * y > 0.5 * (a * a + b * b), "{colour_theme:?}");
            }
        }
    }
}

#[test]
fn the_small_type_on_the_playing_card_can_be_read() {
    use featherplay_store::{ColourTheme, Settings};

    for colour_theme in ColourTheme::ALL {
        let settings = Settings {
            colour_theme,
            ..Settings::default()
        };
        for dark in [true, false] {
            let theme = Theme::new(&settings, dark);
            for colour in [None, Some(0xff1744), Some(0x0080ff), Some(0xffffff)] {
                let (ground, ink) = surface(&theme, colour.map(Color::srgb), None);
                let ratio = contrast(ground, laid(ground, ink));
                assert!(ratio >= 4.5, "{colour_theme:?} {colour:?}: {ratio}");
            }
        }
    }
}

fn measured(name: &str, size: f32) -> f32 {
    let style = if size >= 24. {
        heading_style(size, size * 1.25)
    } else {
        crate::ui::font(size, 600.)
    };
    rune::text::measure(name, &[], style, None).0.ceil()
}

/// Reserve the full height of every line we allow Rune to wrap onto.
fn playing_title(
    t: &Theme,
    name: &str,
    mut font: f32,
    room: f32,
    available: f32,
    count_line: f32,
) -> (El, f32) {
    let style = |font| heading_style(font, font * 1.25);
    // A single unbreakable word is as wide as the whole title. Japanese
    // can still wrap at natural breaks even when there are no spaces.
    let (word, full) = rune::text::content_widths(name, &[], style(font));
    if word == full && full > room {
        let smaller = (font - 4.).max(18.);
        if rune::text::measure(name, &[], style(smaller), None).0 <= room {
            font = smaller;
        }
    }
    let leading = font * 1.25;
    let title = heading(t, name, font, leading).help_when_truncated(name);
    let line = leading.ceil();
    if word == full || full <= room || available < 2. * line {
        return (title, line);
    }
    // Keep a third line on tall cards only where it already fits with the count.
    let lines = if available >= 3. * line + count_line {
        3
    } else {
        2
    };
    (title.max_lines(lines).wrap_anywhere(), lines as f32 * line)
}

fn featured(s: &State) -> Option<(usize, &HomeItem)> {
    s.home
        .feed
        .shelves
        .iter()
        .enumerate()
        .find_map(|(i, shelf)| Some((i, shelf.items.first()?)))
}

pub(crate) fn pick_cover(s: &State) -> Option<&HomeItem> {
    if s.page != Page::Home || super::first::shown(s) {
        return None;
    }
    Some(featured(s)?.1)
}

fn hero(s: &State, width: f32, narrowest: f32, queue: bool) -> Option<El> {
    let t = &s.theme;
    let current = s.current();
    let slim = narrowest < 388. || (s.class() == crate::ui::size::Class::Narrow && width < 500.);
    let size: f32 = if slim {
        176.
    } else if s.class() == crate::ui::size::Class::ExtraWide {
        264.
    } else {
        208.
    };
    let awaited = awaits(s);
    // No pick came. It says why here, so that the shortcuts stay.
    let error = failed(s);
    if error.is_some() || (holds_place(s) && !awaited) {
        let line = match error {
            Some(error) => {
                let page = super::view::trouble(s, error, width);
                motion::answers(
                    col().key("home-failed").w(width).child(page),
                    s.wheel.reduced.get(),
                )
            }
            None => super::view::nothing(s, width),
        };
        let place = col().w(width).min_h(size).justify_center();
        return Some(place.child(line));
    }

    // Keep room for the three round controls even beside the open panel.
    const BUTTONS: f32 = 3. * 40. + 2. * 8.;
    let margin = ((width - size - BUTTONS) * 0.5).clamp(8., 16.);
    // Zooming an already narrow window can leave less than a square cover.
    let cover = size.min((width - 2. * margin - BUTTONS).max(0.));
    let x = cover + if slim { margin } else { 28. };
    let y = if slim {
        12.
    } else if size < 250. {
        14.
    } else {
        18.
    };
    let end = if width < 588. { margin } else { 24. };
    let show_next = queue && width >= 700.;
    let rail = if show_next {
        (width * 0.33)
            .floor()
            .clamp(222., 404.)
            .min(width - x - end - 24. - BUTTONS)
    } else {
        0.
    };
    let room = (width - x - end - if show_next { rail + 24. } else { 0. }).max(1.);
    if awaited {
        return Some(places(s, (width, size), (cover, slim), (x, y), room));
    }
    let mut song = current;
    let mut pick = None;
    let (image, name, by, field) = if let Some(track) = current {
        (
            s.playing_cover(Some(track), size, 0.),
            plain(&track.display_title()).into_owned(),
            shelves::artists(&track.artists),
            art::current_field(s),
        )
    } else {
        let (i, item) = featured(s)?;
        pick = Some((i, item));
        let (name, by) = shelves::captions(item);
        if let HomeItem::Track(track) = item {
            song = Some(track);
        }
        let field = shelves::cover_url(item).and_then(|url| s.cover_field(&url));
        (shelves::artwork(s, item, size, Some(0.)), name, by, field)
    };
    let image = crate::controls::home_cover(s, image, size);
    let image = if cover < size {
        el().size(cover, size)
            .clip_soft(0.)
            .child(image.absolute((cover - size) * 0.5, 0.))
    } else {
        image
    };
    let band = s.look.light.band;
    let (bg, secondary) = surface(t, field.map(|f| f.mean), field.filter(|f| f.grey).and(band));
    let edge = t.overlay(0.078, 0.102);
    let mut card = el()
        .size(width, size)
        .radius(16.)
        .clip_rounded(16.)
        .fill(bg);
    let mut layers = crate::controls::home_fields(s)
        .filter_map(|(id, url, ink)| Some((s.cover_field(url)?, Some((id, ink)))))
        .peekable();
    let rest = field
        .filter(|_| layers.peek().is_none())
        .map(|field| (field, None));
    for (field, moving) in rest.into_iter().chain(layers) {
        if moving.is_none()
            && cover == size
            && art::next_turn(s).is_none()
            && let Some(strip) = s.home.band_edge.view(&field.pixels, bg, width, size)
        {
            card = card.child(strip.key("home-field").inert().a11y_hidden());
            continue;
        }
        let (bg, _) = surface(t, Some(field.mean), band.filter(|_| field.grey));
        let mut layer = el()
            .absolute(0., 0.)
            .size(width, size)
            .a11y_hidden()
            .inert()
            .child(field.background(width, size));
        layer = if let Some((id, ink)) = moving {
            layer.key(format!("home-field-{id}")).live_opacity(ink)
        } else {
            layer.key("home-field")
        };
        let at = |d: f32| (d / (width - cover).max(1.)).min(1.);
        card = card.child(
            layer.child(
                el().key("home-field-edge")
                    .absolute(cover, 0.)
                    .size(width - cover, size)
                    .linear_gradient(
                        FRAC_PI_2,
                        edge::FADE.map(|(d, alpha)| (at(d), bg.alpha(alpha))),
                    ),
            ),
        );
    }
    if let Some(track) = current {
        let label = s.tr("Now playing: {}").replace("{}", &name);
        let source = s.source();
        let id = track.id.clone();
        let area = target(t, "home-now", &label)
            .absolute(0., 0.)
            .size(width, size)
            .on_press({
                let song = id.clone();
                move |s: &mut State| {
                    if s.current().is_some_and(|t| t.id == song) {
                        s.navigate(Page::NowPlaying);
                    }
                }
            });
        let mut area = area.on_secondary_press(menus::opener::secondary(move |s| {
            if let Some(track) = s.current().filter(|t| t.id == id) {
                s.open_track_menu(track.clone(), source.clone());
            }
        }));
        if !t.hover_held {
            area = motion::row(area.hover(t.overlay(0.051, 0.039)).hover_group_pointer());
        }
        card = card.child(
            area.press_group()
                .child(image.radius(0.))
                .child(crate::ui::parts::cover::pressed(&s.look, (cover, size), 0.))
                .child(
                    row()
                        .absolute(0., 0.)
                        .size(cover, size)
                        .center()
                        .group_opacity(0., 1.)
                        .child(
                            row()
                                .size(40., 40.)
                                .radius(20.)
                                .center()
                                .fill(Color::BLACK.alpha(0.65))
                                .child(Icon::Up.element(20., Color::WHITE)),
                        ),
                ),
        );
    } else if let Some((i, item)) = pick {
        let generation = s.home.generation;
        let round = matches!(item, HomeItem::Artist(_));
        let corner = if round { size * 0.5 } else { 0. };
        let area = target(t, "home-art", &name)
            .absolute(0., 0.)
            .size(cover, size)
            .fill(t.raised)
            .press_group()
            .child(if round { image } else { image.radius(0.) })
            .child(shelves::veil(s, (cover, size), corner));
        let area = if t.hover_held {
            area
        } else {
            area.hover_group_pointer()
        };
        card = card.child(
            motion::row(area).on_press(move |s: &mut State| shelves::open(s, generation, i, 0)),
        );
    }
    card = card.child(el().absolute(cover - 1., 0.).size(1., size).fill(edge));
    let action_y = size - y - 40.;
    let mut words = el().absolute(0., 0.).size(width, size);
    if let Some(track) = current {
        let player = s.player.as_ref()?;
        let from = &player.queue.playing_from;
        let label = if from.label.is_empty() {
            s.tr("Now playing")
        } else {
            s.tr("Playing from {}").replace("{}", &plain(&from.label))
        };
        let font: f32 = if slim {
            20.
        } else if size >= 250. && room >= 240. {
            32.
        } else if room >= 202. {
            26.
        } else {
            22.
        };
        let gap = if slim {
            1.
        } else if size < 250. {
            2.
        } else {
            4.
        };
        // Reserve the source, both gaps and four points above the controls.
        // Allow for a count even on the last song so adding one to the queue
        // can't change how the title and credits wrap.
        let available = action_y - y - CAPTION - 2. * gap - 4.;
        let count_line = CAPTION + gap;
        let can_split = available >= (font * 1.25).ceil() + 2. * CREDIT + count_line;
        let (credits, high) = details(s, track, room, secondary, can_split);
        let available = available - high;
        let (title, title_h) = playing_title(t, &name, font, room, available, count_line);
        let source = s.source();
        let revision = s.queue.revision;
        let head = line(&label, 13., 500., secondary).help_when_truncated(&label);
        let head = if from.label.is_empty() {
            head.w_full()
        } else {
            let link = target(t, "home-source", &label).self_start().max_w(room);
            crate::ui::parts::button::name(s, link, head, t.text).on_press(move |s: &mut State| {
                if revision == s.queue.revision && menus::current(s, &source) {
                    queue::open_source(s);
                }
            })
        };
        let mut info = col()
            .key("home-song")
            .absolute(x, y)
            .w(room)
            .gap(gap)
            .child(col().h(CAPTION).justify_center().child(head))
            .child(title.key("home-title").w_full())
            .child(credits);
        let count = queue::own(player).count();
        if count > 0 && title_h + count_line <= available {
            let left = match s.home.remaining.get() {
                Some(left) if left.revision == revision => left,
                _ => {
                    let mut seconds = Some(0u64);
                    let mut episodes = 0;
                    let mut live = false;
                    for track in queue::own(player) {
                        live |= track.is_live();
                        episodes += usize::from(crate::controls::order::is_episode(Some(track)));
                        seconds =
                            seconds.and_then(|sum| sum.checked_add(track.duration?.as_secs()));
                    }
                    let left = Remaining {
                        revision,
                        seconds,
                        episodes,
                        live,
                    };
                    s.home.remaining.set(Some(left));
                    left
                }
            };
            let mut rest = if left.episodes == 0 && !left.live {
                featherplay_core::trn!("{n} song to go" | "{n} songs to go" % count)
            } else if left.episodes == count {
                featherplay_core::trn!("{n} episode to go" | "{n} episodes to go" % count)
            } else {
                featherplay_core::trn!("{n} item to go" | "{n} items to go" % count)
            };
            if let Some(seconds) = left.seconds.filter(|&seconds| seconds > 0) {
                rest.push_str(", ");
                rest.push_str(&times::minutes(std::time::Duration::from_secs(seconds)));
            }
            info = info.child(
                line(&rest, 13., 400., secondary)
                    .key("home-remaining")
                    .help_when_truncated(&rest)
                    .w_full(),
            );
        }
        words = words
            .key(format!("home-playing-{}", track.id.0))
            .child(info);
    } else {
        words = words.key("home-featured-words");
        let large = !slim && measured(&name, 40.) <= room;
        let font = if large {
            40.
        } else if slim {
            24.
        } else {
            32.
        };
        let two = !large && measured(&name, font) > room;
        // The band uses Manrope's full ascent and descent (2732 / 2000).
        // Both lines must clear the artist before the source link can fit.
        let leading = if large { 48. } else { (font * 1.366).ceil() };
        let height = if two { leading * 2. } else { leading };
        let artist_h = if slim { 22. } else { 24. };
        let album = song
            .and_then(|t| t.album.as_ref())
            .filter(|a| a.title != name && !a.title.is_empty());
        let lead_y = action_y - 36.;
        let free = lead_y - y - height - 4. - artist_h;
        let own_line = album.is_some() && width >= 760. && free >= 22.;
        let y = y
            + ((free - if own_line { 22. } else { 0. }) * 0.5)
                .max(0.)
                .floor();
        let mut heading = heading(t, &name, font, leading)
            .w(room)
            .help_when_truncated(&name);
        if two {
            heading = heading.max_lines(2).wrap_anywhere();
        }
        words = words.child(
            row()
                .absolute(x, y)
                .size(room, height)
                .center_y()
                .child(heading),
        );
        let artist_y = y + height + 4.;
        let font = if slim { 14. } else { 16. };
        let mut artist = row()
            .key("home-credits")
            .absolute(x, artist_y)
            .size(room, artist_h)
            .center_y();
        let mut left = room;
        if !by.is_empty() {
            let width = song.map_or_else(
                || measured(&by, font),
                |track| crate::controls::artist_width(track, &by, crate::ui::font(font, 600.)),
            );
            artist = artist.child(if let Some(track) = song {
                byline(s, track, width.min(left), font)
            } else {
                line(&by, font, 600., t.text)
                    .max_w(left)
                    .help_when_truncated(&by)
            });
            left -= width;
        }
        if let Some(album) = album {
            let label = plain(&album.title);
            let meta = credit(
                s,
                "home-album",
                &label,
                (!album.id.0.is_empty()).then(|| Place::Album(album.id.clone())),
                if own_line { 14. } else { font },
                secondary,
            );
            if own_line {
                words = words.child(
                    meta.absolute(x, artist_y + artist_h + 2.)
                        .h(20.)
                        .max_w(room),
                );
            } else if left >= 48. {
                artist = artist
                    .child(
                        row()
                            .w(14.)
                            .center()
                            .child(line("·", font, 400., secondary)),
                    )
                    .child(meta.shrink());
            }
        }
        words = words.child(artist);
        if artist_y + artist_h <= lead_y
            && let Some((i, _)) = pick
        {
            let label = s
                .tr("A pick from {}")
                .replace("{}", &s.home.feed.shelves[i].title);
            words = words.child(
                row().absolute(x, lead_y).size(room, 28.).center_y().child(
                    line(&label, 14., 600., secondary)
                        .shrink()
                        .help_when_truncated(&label),
                ),
            );
        }
    }
    card = card.child(motion::answers(words, s.wheel.reduced.get()));
    card = card.child(
        actions(s, song, pick, room)
            .key("home-actions")
            .absolute(x, action_y)
            .size(room, 40.),
    );
    if show_next {
        let at = width - end - rail;
        card = card.child(
            upcoming(s, rail, secondary, size)
                .key("home-upcoming")
                .absolute(at - space::ROW_REACH, y),
        );
    }
    let card = card.child(outline((width, size), edge));
    let still = s.wheel.reduced.get() || !s.home.late;
    Some(motion::answers(card, still))
}

fn outline((width, size): (f32, f32), edge: Color) -> El {
    el().absolute(0., 0.)
        .size(width, size)
        .radius(16.)
        .border(1., edge)
}

/// The card of the pick before it is known: the cover, a name of one line, who it
/// is by, where it is from, and its two buttons.
fn places(
    s: &State,
    (width, size): (f32, f32),
    (cover, slim): (f32, bool),
    (x, y): (f32, f32),
    room: f32,
) -> El {
    let t = &s.theme;
    let bar = |w: f32, h| crate::ui::parts::list::bar(&s.look, w.min(room), h);
    let line = |y, high, bar: El| {
        let line = row().absolute(x, y).size(room, high).center_y();
        line.child(bar)
    };
    let (ground, _) = surface(t, None, s.look.light.band);
    let action_y = size - y - 40.;
    let lead_y = action_y - 36.;
    let (name, name_h, by) = if slim {
        (18., 33., 22.)
    } else {
        (28., 48., 24.)
    };
    let free = lead_y - y - name_h - 4. - by;
    let y = y + (free * 0.5).max(0.).floor();
    let by_y = y + name_h + 4.;
    let mut card = el()
        .size(width, size)
        .radius(16.)
        .clip_rounded(16.)
        .fill(ground)
        .child(bar(cover, size).w(cover).radius(0.).absolute(0., 0.))
        .child(line(y, name_h, bar(name * 8., name)))
        .child(line(by_y, by, bar(72., 11.)));
    if by_y + by <= lead_y {
        card = card.child(line(lead_y, 28., bar(152., 11.)));
    }
    let play = 60. + measured(&s.tr("Play"), 14.);
    let play = if room >= play + 120. { play } else { 40. };
    let open = measured(&s.tr("Open playlist"), 14.) + 40.;
    let open = open.min(room - play - 8.).max(1.);
    let button = |w| bar(w, 40.).radius(20.).fill(t.overlay(0.18, 0.09));
    let buttons = row().gap(8.).child(button(play)).child(button(open));
    let card = card
        .child(buttons.absolute(x, action_y))
        .child(outline((width, size), t.overlay(0.078, 0.102)))
        .inert();
    // What waits under it says that the page loads.
    s.browse.shelf.coming.place(0, card).a11y_hidden()
}

fn byline(s: &State, track: &Track, room: f32, size: f32) -> El {
    let ink = s.theme.text;
    crate::controls::artist_line(
        track,
        crate::ui::font(size, 600.),
        room,
        |name| line(name, size, 600., ink),
        |i, artist, name| {
            let key = if i == 0 {
                "home-artist".to_owned()
            } else {
                format!("home-artist-{i}")
            };
            let to = artist
                .id
                .as_ref()
                .filter(|id| crate::controls::page_id(&id.0))
                .cloned()
                .map(Place::Artist);
            credit(s, &key, name, to, size, ink)
                .label(&artist.name)
                .help(artist.name.as_str())
        },
    )
    .center_y()
}

/// Keep a place for the year while the release and the portrait arrive.
fn details(s: &State, track: &Track, room: f32, ink: Color, can_split: bool) -> (El, f32) {
    let strip = || row().size(room, CREDIT).center_y().gap(6.);
    let dot = || line("·", 13., 400., ink).a11y_hidden().shrink_by(0.);
    let width = |label: &str| {
        rune::text::measure(label, &[], crate::ui::font(13., 400.), None)
            .0
            .ceil()
    };
    let between = width("·") + 12.;
    let mut first = strip();
    let mut left = room;
    let album = track.album.as_ref().filter(|a| !a.title.trim().is_empty());
    let release = album.and_then(|a| crate::controls::release(s, &a.id));
    let mut year = release
        .and_then(|r| r.0)
        .filter(|year| !year.trim().is_empty());
    let title = album.map(|a| {
        if a.title == track.title && release.is_some_and(|r| r.1) {
            s.tr("Single").into()
        } else {
            plain(&a.title)
        }
    });
    let year_room = if album.is_some_and(|a| crate::controls::page_id(&a.id.0)) {
        between + width("0000")
    } else {
        0.
    };
    let artist = track.artists.iter().find(|a| !a.name.trim().is_empty());
    let mut split = false;
    let mut show_album = album.is_some();
    if let Some(artist) = artist {
        let name = plain(&artist.name);
        let letter = name
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default();
        let id = artist
            .id
            .as_ref()
            .filter(|id| crate::controls::page_id(&id.0))
            .cloned();
        let picture = s
            .home
            .portrait
            .view("home-portrait-room", move |s: &State, _| {
                let t = &s.theme;
                let initial = el()
                    .size(20., 20.)
                    .radius(10.)
                    .fill(t.raised)
                    .center()
                    .child(line(&letter, 12., 600., t.text));
                let url = id
                    .as_ref()
                    .and_then(|id| crate::controls::artist_photo(s, id))
                    .unwrap_or_default();
                s.portrait(url, 20., initial)
                    .key("home-portrait")
                    .a11y_hidden()
            })
            .size(20., 20.)
            .a11y_hidden();
        left -= 26.;
        let artist_width = crate::controls::artist_width(
            track,
            &shelves::artists(&track.artists),
            crate::ui::font(13., 600.),
        );
        if let (Some(album), Some(title)) = (album, &title) {
            let space = left - artist_width - between - year_room;
            // Keep the row count stable when the release confirms a single.
            let actual = width(title);
            let needed = if album.title == track.title {
                width(&plain(&album.title)).max(width(&s.tr("Single")))
            } else {
                actual
            };
            split = can_split && needed > space;
            show_album = split || actual <= space || space >= 48.;
            if !split && artist_width + year_room > left {
                year = None;
            }
        }
        let artist_width = artist_width.min(left.max(0.));
        let artist = byline(s, track, artist_width, 13.);
        first = first
            .child(picture.shrink_by(0.))
            .child(artist.shrink_by(0.));
        left -= artist_width + between;
    }
    let (top, mut last) = if split {
        (Some(first), strip())
    } else {
        (None, first)
    };
    if artist.is_some() && !split && (show_album || year.is_some()) {
        last = last.child(dot());
    }
    if show_album && let (Some(album), Some(title)) = (album, title) {
        let to = crate::controls::page_id(&album.id.0).then(|| Place::Album(album.id.clone()));
        let space = if split { room } else { left };
        last = last.child(
            credit(s, "home-album", &title, to, 13., ink).max_w((space - year_room).max(0.)),
        );
    }
    if let Some(year) = year {
        if show_album {
            last = last.child(dot());
        }
        last = last.child(
            line(&plain(year), 13., 400., ink)
                .key("home-year")
                .shrink_by(0.),
        );
    }
    let (credits, height) = if let Some(top) = top {
        (col().w(room).child(top).child(last), 2. * CREDIT)
    } else {
        (last, CREDIT)
    };
    (credits.key("home-details"), height)
}

fn credit(s: &State, key: &str, name: &str, place: Option<Place>, size: f32, ink: Color) -> El {
    let t = &s.theme;
    let text = line(
        name,
        size,
        if key == "home-album" { 400. } else { 600. },
        ink,
    )
    .help_when_truncated(name);
    let Some(place) = place else {
        return text;
    };
    let source = s.source();
    crate::ui::parts::button::name(s, target(t, key, name), text, t.text).on_aimed_press(
        |s| s.current().map(|track| track.id.clone()),
        move |s, _| {
            if menus::current(s, &source) {
                browse::open_place(s, place.clone());
            }
        },
    )
}

fn person(size: f32, ink: Color) -> El {
    static PERSON: rune::Icon = rune::Icon {
        name: "home-person",
        view: 24.,
        body: r#"<path fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" d="M12 4.5a3.5 3.5 0 1 0 .01 0Z M5.5 19.5C6.3 16.2 8.9 14.2 12 14.2C15.1 14.2 17.7 16.2 18.5 19.5"/>"#,
    };
    rune::icon(&PERSON, size).color(ink)
}

fn pill(t: &Theme, key: &str, label: &str, solid: bool) -> El {
    let base = target(t, key, label).h(40.);
    if solid {
        face(t, base.fill(t.solid), 20., 0.96, t.solid_states())
    } else {
        let base = base.fill(t.overlay(0.18, 0.09));
        let states = if t.dark { (0.251, 0.302) } else { (0.149, 0.2) };
        let base_alpha = if t.dark { 0.18 } else { 0.09 };
        let over = |a: f32| t.hover.alpha((a - base_alpha) / (1. - base_alpha));
        face(t, base, 20., 0.96, (over(states.0), over(states.1)))
    }
}

// Keep keyboard focus, but never turn a held click into a different action.
fn play_button(t: &Theme, label: &str, act: impl Fn(&mut State) + 'static) -> El {
    pill(t, "home-toggle", label, true)
        .on_aimed_press(|s| s.current().is_some(), move |s, _| act(s))
}

fn primary(s: &State, button: El, ink: El, width: f32) -> El {
    let still = s.wheel.reduced.get();
    let button = button
        .w_full()
        .no_focus_ring()
        .clip_rounded(20.)
        .child(motion::answers(ink, still));
    // The ring sits outside the clip that keeps the words inside the pill.
    let place = row()
        .key("home-primary")
        .h(40.)
        .radius(20.)
        .focus_ring_for("home-toggle", 2., 2., s.look.ink)
        .mount_whole()
        .child(button);
    motion::spans(place, &s.home.primary_width, width, None, still)
}

#[derive(Clone, Copy)]
pub(super) struct Remaining {
    revision: u64,
    seconds: Option<u64>,
    episodes: usize,
    live: bool,
}

fn toggle(s: &State, room: f32) -> El {
    let t = &s.theme;
    let playing = s.player.as_ref().is_some_and(|p| p.playing);
    let ended = s.live().is_some_and(|state| state.ended());
    let skip = ended
        && !crate::rooms::controls_hidden(s)
        && s.player.as_ref().is_some_and(|p| !p.upcoming.is_empty());
    let resume = s.tr(if skip {
        "Next"
    } else {
        s.live().map_or("Resume", crate::radio::play)
    });
    let pause = s.tr("Pause");
    let label = if playing { &pause } else { &resume };
    let width = 60. + measured(&resume, 14.).max(measured(&pause, 14.));
    let full = room >= width + 2. * 48.;
    let w = if full { width } else { 40. };
    let button = play_button(t, label, move |s| {
        s.send(if skip { Action::Next } else { Action::Toggle });
    })
    .disabled(ended && !skip)
    .opacity(if ended && !skip { 0.42 } else { 1. });
    let mut ink = row()
        .key("home-toggle-ink")
        .absolute(0., 0.)
        .w_full()
        .h(40.);
    let moving = !s.wheel.reduced.get();
    let fade = motion::fade(if moving {
        motion::FAST
    } else {
        motion::REDUCED_FAST
    });
    for (icon, text, shown, turn) in [
        (
            if skip { Icon::Next } else { Icon::Play },
            &resume,
            !playing,
            FRAC_PI_2,
        ),
        (Icon::Pause, &pause, playing, -FRAC_PI_2),
    ] {
        let x = if full {
            14. + (width - 60. - measured(text, 14.)) / 2.
        } else {
            11.
        };
        let opacity = if shown { 1. } else { 0. };
        let hidden = moving && !shown;
        ink = ink.child(motion::moves(
            "play",
            icon.element(18., t.on_solid)
                .absolute(x, 11.)
                .motion(motion::MORPH)
                .opacity(opacity)
                .opacity_motion(fade)
                .scale(if hidden { 0.6 } else { 1. })
                .icon_rotation(if hidden { turn } else { 0. }),
        ));
        if full {
            ink = ink.child(motion::moves(
                "play",
                row()
                    .absolute(x + 26., 0.)
                    .h(40.)
                    .center_y()
                    .opacity(opacity)
                    .opacity_motion(fade)
                    .child(line(text, 14., 600., t.on_solid)),
            ));
        }
    }
    primary(s, button, ink, w)
}

fn round(t: &Theme, key: &str, label: &str, icon: El, enabled: bool) -> El {
    let base = target(t, key, label)
        .size(40., 40.)
        .radius(20.)
        .center()
        .child(icon);
    if !enabled {
        return base
            .disabled(true)
            .fill(t.overlay(0.078, 0.039))
            .opacity(0.4);
    }
    let base = base
        .help(t.tooltip(label))
        .fill(t.overlay(0.149, 0.071))
        .press_fill(t.overlay(0.302, 0.18));
    motion::row(if t.hover_held {
        base
    } else {
        base.hover_fill(t.overlay(0.251, 0.129))
    })
}

fn actions(s: &State, song: Option<&Track>, pick: Option<(usize, &HomeItem)>, room: f32) -> El {
    let t = &s.theme;
    let mut buttons = row().gap(8.).center_y();
    let rounds;
    if let Some((i, item)) = pick {
        let generation = s.home.generation;
        let label = s.tr("Play");
        let width = 60. + measured(&label, 14.);
        let w = if room >= width + if song.is_none() { 120. } else { 0. } {
            width
        } else {
            40.
        };
        let play = play_button(t, &label, move |s| {
            if !s.following()
                && origin(s, generation).is_some()
                && let Some(item) = s
                    .home
                    .feed
                    .shelves
                    .get(i)
                    .and_then(|row| row.items.first())
                    .cloned()
            {
                quick::play_item(s, &item);
            }
        })
        .disabled(s.following());
        let x = if w > 40. { 14. } else { 11. };
        let mut ink = row()
            .key("home-pick")
            .absolute(0., 0.)
            .w(w)
            .h(40.)
            .center_y()
            .pl(x)
            .gap(8.)
            .child(Icon::Play.element(18., t.on_solid));
        if w > 40. {
            ink = ink.child(line(&label, 14., 600., t.on_solid));
        }
        buttons = buttons.child(primary(s, play, ink, w));
        if song.is_none() {
            let label = s.tr(match item {
                HomeItem::Album(_) => "Go to album",
                HomeItem::Artist(_) => "Go to artist",
                _ => "Open playlist",
            });
            let text = measured(&label, 14.);
            let width = (room - w - 8.).min(text + 40.).max(1.);
            let mut open = pill(t, "home-open-pick", &label, false);
            let caption = if text + 24. > width {
                open = open.help(t.tooltip(&label));
                s.tr("Open")
            } else {
                label
            };
            return buttons.child(
                open.w(width)
                    .px(12.)
                    .child(
                        line(&caption, 14., 600., t.text)
                            .shrink()
                            .help_when_truncated(&caption),
                    )
                    .on_press(move |s: &mut State| shelves::open(s, generation, i, 0)),
            );
        }
        rounds = ((room - w) / 48.) as usize;
    } else {
        buttons = buttons.child(toggle(s, room));
        rounds = 0;
    }
    let Some(track) = song else {
        return buttons;
    };
    let source = s.source();
    let id = track.id.clone();
    let index = pick.map(|(i, _)| i);
    let generation = s.home.generation;
    let resolve = move |s: &State| {
        if !menus::current(s, &source) {
            return None;
        }
        let track = if let Some(i) = index {
            origin(s, generation)?;
            let HomeItem::Track(t) = s.home.feed.shelves.get(i)?.items.first()? else {
                return None;
            };
            t
        } else {
            s.current()?
        };
        (track.id == id).then(|| (track.clone(), source.clone()))
    };
    if pick.is_none() {
        let resolve_radio = resolve.clone();
        let radio = round(
            t,
            "home-radio",
            &s.tr("Start radio"),
            Icon::Radio.element(20., t.text),
            !s.following() && crate::state::radio_seed(track),
        )
        .on_press(move |s: &mut State| {
            if let Some((track, source)) = resolve_radio(s) {
                s.play_radio(&track, source);
            }
        });
        let more = round(
            t,
            "home-now-more",
            &s.tr(menus::track_menu_label(track)),
            Icon::More.element(20., t.text),
            true,
        )
        .on_press(menus::opener::button(move |s: &mut State| {
            if let Some((track, source)) = resolve(s) {
                s.open_track_menu(track, source);
            }
        }));
        return buttons.child(radio).child(more);
    }
    let liked = menus::rating(s, track) == LikeStatus::Like;
    let artist = crate::controls::first_artist_page(&track.artists);
    let controls = [
        (
            "home-like",
            if liked { "Remove like" } else { "Like" },
            if liked { Icon::Unlike } else { Icon::Like }.element(20., t.text),
            true,
        ),
        (
            "home-add",
            "Add to playlist",
            Icon::Plus.element(20., t.text),
            true,
        ),
        (
            "home-radio",
            "Start radio",
            Icon::Radio.element(20., t.text),
            !s.following() && crate::state::radio_seed(track),
        ),
        (
            "home-go-artist",
            "Go to artist",
            person(20., t.text),
            artist.is_some(),
        ),
    ];
    let offered = controls
        .into_iter()
        .filter(|(key, ..)| !track.is_live() || !matches!(*key, "home-add" | "home-radio"));
    for (key, label, glyph, enabled) in offered.take(rounds) {
        let resolve = resolve.clone();
        let button = round(t, key, &s.tr(label), glyph, enabled).size(40., 40.);
        let shown = {
            let resolve = resolve.clone();
            move |s: &State| {
                let (track, _) = resolve(s)?;
                let like = menus::rating(s, &track);
                Some((track.id, like))
            }
        };
        let act = move |s: &mut State, _: &mut rune::Tx| {
            let Some((track, source)) = resolve(s) else {
                return;
            };
            match key {
                "home-like" => {
                    let rating = if menus::rating(s, &track) == LikeStatus::Like {
                        LikeStatus::Indifferent
                    } else {
                        LikeStatus::Like
                    };
                    s.rate(&track, rating, source);
                }
                "home-add" => playlists::add(s, source, vec![track]),
                "home-radio" => {
                    if !s.following() {
                        s.play_radio(&track, source);
                    }
                }
                _ => {
                    if let Some(id) = crate::controls::first_artist_page(&track.artists) {
                        browse::open_place(s, Place::Artist(ArtistId(id.into())));
                    }
                }
            }
        };
        buttons = buttons.child(if key == "home-like" {
            crate::controls::of_rating(button, shown, act)
        } else {
            crate::controls::of_song(button, act)
        });
    }
    buttons
}

fn upcoming(s: &State, width: f32, secondary: Color, size: f32) -> El {
    let t = &s.theme;
    let count: usize = 3;
    let queued = s.player.as_ref().map_or(0, |p| p.upcoming.len());
    let mut header = row().h(CAPTION).px(space::ROW_REACH).center_y().child(
        // The line is 20 high, and what can be pressed in it 24.
        hit(t, "home-next", &s.tr("Up next"))
            .grow(1.)
            .h(24.)
            .justify_start()
            .child(line(&s.tr("Up next"), 13., 600., secondary))
            .on_press(|s: &mut State| {
                if !s.queue_visible() {
                    s.toggle_queue();
                }
            }),
    );
    if queued > count {
        let show = s.tr("Show all {}").replace("{}", &queued.to_string());
        header = header.child(
            hit(t, "home-show-all", &show)
                .h(24.)
                .child(line(&show, 12., 600., t.text))
                .child(el().absolute(0., 20.).w_full().h(1.).fill(t.text))
                .on_press(|s: &mut State| {
                    if !s.queue_visible() {
                        s.toggle_queue();
                    }
                }),
        );
    }
    let mut next = col().w(width + space::ROW_REACH);
    let Some(player) = &s.player else {
        return next;
    };
    let mut extra = queue::home_rows(s)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .filter(|(_, track)| !player.upcoming.iter().any(|q| q.id == track.id))
        .take(count.saturating_sub(queued))
        .peekable();
    let mixed = queued > 0 && extra.peek().is_some();
    let height = if size >= 250. {
        60.
    } else if mixed {
        44.
    } else {
        52.
    };
    let revision = s.queue.revision;
    if queued > 0 {
        next = next.child(header);
        for (i, track) in player.upcoming.iter().take(count).enumerate() {
            next = next.child(band_row(
                s,
                &format!("home-next-{i}"),
                queue::Song::Upcoming(i, player.upcoming.ids()[i]),
                track,
                height,
                secondary,
            ));
        }
    }
    if extra.peek().is_some() {
        next = next.child(
            row()
                .h(20.)
                .mt(if mixed { 4. } else { 0. })
                .px(space::ROW_REACH)
                .center_y()
                .child(line(&s.tr("More like this"), 12., 600., secondary)),
        );
        for (slot, (i, track)) in extra.enumerate() {
            next = next.child(band_row(
                s,
                &format!("home-related-{slot}"),
                queue::Song::Related(i, revision),
                track,
                height,
                secondary,
            ));
        }
    } else if queued < count && !s.hidden && queue::home_rows(s).is_none() {
        next = next.child(
            el().absolute(0., 0.)
                .key(format!("home-radio-{revision}-{}", queue::related_turn(s)))
                .on_mount(queue::request_for_home),
        );
    }
    next
}

fn band_row(
    s: &State,
    key: &str,
    entry: queue::Song,
    track: &Track,
    height: f32,
    secondary: Color,
) -> El {
    let t = &s.theme;
    let name = plain(&track.display_title()).into_owned();
    let source = s.source();
    let menu = {
        let source = source.clone();
        move |s: &mut State| entry.menu(s, &source)
    };
    let label = if s.following() {
        format!("{} · {name}", s.tr(menus::track_menu_label(track)))
    } else {
        s.tr("Play {}").replace("{}", &name)
    };
    // The rows keep their places while the songs move up.
    let song = match entry {
        queue::Song::Upcoming(_, id) => (Some(id), None),
        _ => (None, Some(track.id.clone())),
    };
    let by = shelves::artists(&track.artists);
    let mut item = hit(t, key, &label)
        .h(height)
        .radius(radius::ROW)
        .gap(12.)
        .px(space::ROW_REACH)
        .child(shelves::signed(s, key, track))
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .child(line(&name, 14., 600., t.text).help_when_truncated(&name))
                .child(line(&by, 12., 400., secondary).help_when_truncated(&by)),
        )
        .on_aimed_press(
            move |_| song.clone(),
            move |s: &mut State, tx: &mut rune::Tx| entry.press(s, &source, tx),
        );
    if let Some(duration) = track.duration {
        item = item.child(track_duration(t, duration).color(secondary));
    }
    item.on_secondary_press(menus::opener::secondary(menu))
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn shared_song_credit_opens_the_first_catalogue_artist_on_home_and_now_playing() {
    use featherplay_controller::controller::UiEvent;
    use featherplay_core::model::ArtistRef;

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, key) in [
        ("still-home", "home-go-artist"),
        ("still-now-playing", "now-artist"),
    ] {
        let mut s = crate::probe::start(page, true).unwrap();
        let mut player = s.player.clone().unwrap();
        let mut song = player.current.take().unwrap();
        song.artists = [
            ("Guest", None),
            ("Local", Some("lb:local")),
            ("Lead", Some("lead")),
        ]
        .map(|(name, id)| ArtistRef {
            name: name.into(),
            id: id.map(|id| ArtistId(id.into())),
        })
        .into();
        if s.page == Page::Home {
            s.home.feed.shelves[0].items[0] = HomeItem::Track(song);
        } else {
            player.current = Some(song);
        }
        s.event(UiEvent::Player(player));
        let mut rt = crate::probe::reduced(s, (1440., 800.));
        rt.click(key);
        let to = Place::Artist(ArtistId("lead".into()));
        assert!(browse::at_place(&rt.state, &to), "{page}");
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn starting_and_stopping_keep_the_home_cover_and_shortcuts_in_place() {
    use featherplay_controller::controller::UiEvent;
    use rune::{Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-home", true).unwrap();
    let playing = s.player.clone().unwrap();
    let mut paused = playing.clone();
    paused.playing = false;
    let mut idle = playing.clone();
    idle.current = None;
    let mut rt = crate::shell::app(s).headless_runtime((480., 760.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    for w in [
        240., 320., 447., 480., 755., 800., 1040., 1100., 1280., 1440., 1568., 2560.,
    ] {
        rt.set_viewport((w, 760.), 1.);
        rt.frame(0.);
        let before = ["home-actions", "home-shortcuts"].map(|k| rt.presented(k).unwrap().0);
        let controls = ["home-toggle", "home-radio", "home-now-more"];
        let places = controls.map(|key| rt.presented(key).unwrap().0);
        let [x, _, width, _] = rt.presented("home-now").unwrap().0;
        let [more, _, more_width, _] = places[2];
        assert!(
            more + more_width <= x + width,
            "{w}: More is outside the card"
        );
        for player in [&idle, &paused, &playing] {
            rt.update(|s, _| s.event(UiEvent::Player(player.clone())));
            rt.frame(1. / 120.);
            let cover = if player.current.is_some() {
                "home-now"
            } else {
                "home-art"
            };
            for (key, old) in ["home-actions", "home-shortcuts"].into_iter().zip(before) {
                assert_eq!(rt.presented(key).unwrap().0[..2], old[..2], "{w}: {key}");
            }
            assert_eq!(rt.presented(cover).unwrap().1, 1., "{w}: {cover}");
            if player.current.is_some() {
                assert_eq!(
                    controls.map(|key| rt.presented(key).unwrap().0),
                    places,
                    "{w}"
                );
            }
        }
        if w >= 1040. {
            let all = rt.elements();
            let caption = |path: &str| {
                let text = all
                    .iter()
                    .find(|e| e.path.contains(path) && e.text.is_some());
                text.unwrap().rect[1]
            };
            assert_eq!(caption("/home-song/"), caption("/home-next/"), "{w}");
            let height = rt.presented("home-now").unwrap().0[3];
            for _ in 0..2 {
                rt.update(|s, _| s.toggle_queue());
                rt.frame(1. / 60.);
                let area = rt.presented("home-actions").unwrap().0;
                let more = rt.presented("home-now-more").unwrap().0;
                assert!(more[0] + more[2] <= area[0] + area[2], "{w}: controls");
                assert_eq!(
                    rt.presented("home-now").unwrap().0[3],
                    height,
                    "{w}: Up next"
                );
            }
        }
    }
    rt.set_system_reduced_motion(false);
    rt.frame(0.);
    let mut sent = rt.state.transport.capture_actions();
    rt.update(|_, tx| tx.focus("home-toggle", true));
    rt.frame(0.);
    for player in [idle.clone(), playing, paused, idle] {
        rt.state
            .post()
            .send(move |s| s.event(UiEvent::Player(player)));
        rt.frame(1. / 120.);
        assert_eq!(rt.presented("home-toggle").unwrap().1, 1., "button blinked");
        assert_eq!(rt.presented_focus_key(), Some("home-toggle"));
        crate::probe::press(&mut rt, rune::Key::Enter);
        if rt.state.current().is_some() {
            assert!(
                std::iter::from_fn(|| sent.try_recv().ok()).any(|a| matches!(a, Action::Toggle))
            );
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_playing_song_stays_clear_of_the_buttons() {
    use featherplay_controller::controller::UiEvent;

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-home", true).unwrap();
    let mut rt = crate::probe::reduced(s, (851., 800.));
    rt.set_system_text_scale(2.25);
    let mut playing = rt.state.player.clone().unwrap();
    playing.queue.playing_from.label = "History".into();
    let track = playing.current.as_mut().unwrap();
    track.album.as_mut().unwrap().title = "A long album title for this song".into();
    track.artists = vec![track.artists[0].clone(); 8];
    let word = "S0N6F0RMYD34TH";
    let long = "One song with a much longer name";
    let japanese = "星が降る夜に君と二人で歩いた道";
    for (width, zoom, name, next, remaining) in [
        (851., 100, word, true, true),
        (480., 100, long, true, false),
        (480., 150, word, false, false),
        (480., 200, "Music", true, true),
        (851., 100, japanese, true, false),
        (1100., 100, long, false, false),
        (1568., 100, long, true, true),
        (2560., 80, "Music", true, true),
    ] {
        let mut player = playing.clone();
        let track = player.current.as_mut().unwrap();
        track.title = name.into();
        if name == "Music" {
            track.album = None;
        }
        if !next {
            player.upcoming = Default::default();
        }
        rt.set_viewport((width, 800.), 1.);
        rt.update(|s, _| {
            s.settings.zoom = zoom;
            s.event(UiEvent::Player(player));
        });
        rt.frame(0.);
        let rect = |k| rt.presented(k).unwrap().0;
        let [x, y, w, h] = rect("home-song");
        let [_, top, _, high] = rect("home-title");
        let [_, details, _, credits] = rect("home-details");
        let [_, button, ..] = rect("home-toggle");
        assert!(
            y + h + 4. <= button,
            "{width} at {zoom}%: text under controls"
        );
        assert!(high > 0. && top + high <= details && details + credits + 4. <= button);
        assert!(rt.find("home-artist").is_some());
        assert_eq!(
            rt.presented("home-remaining").is_some(),
            remaining,
            "{width} at {zoom}%"
        );
        assert_eq!(
            high > 40.,
            name == long || name == japanese,
            "{width}: {name}"
        );
        if name == word {
            let all = rt.elements();
            let title = all.iter().find(|e| e.path.contains("home-title")).unwrap();
            assert_eq!(title.text_cut, zoom == 150);
        }
        if let Some(([rail, ..], _)) = rt.presented("home-upcoming") {
            assert!(x + w <= rail);
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_hidden_count_does_not_move_the_song_when_the_queue_fills() {
    use featherplay_controller::controller::UiEvent;

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-home", true).unwrap();
    let mut rt = crate::probe::reduced(s, (480., 820.));
    let mut queued = rt.state.player.clone().unwrap();
    let song = queued.current.as_mut().unwrap();
    song.title = "One song with a much longer name".into();
    song.album.as_mut().unwrap().title = "A long album title for this song".into();
    let mut last = queued.clone();
    last.upcoming = Default::default();
    for zoom in [100, 150] {
        let [before, after] = [&last, &queued].map(|player| {
            rt.update(|s, _| {
                s.settings.zoom = zoom;
                s.event(UiEvent::Player(player.clone()));
            });
            rt.frame(0.);
            assert!(rt.presented("home-remaining").is_none());
            ["home-title", "home-details", "home-toggle"].map(|key| rt.presented(key).unwrap().0)
        });
        assert_eq!(before, after, "{zoom}%");
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_source_ends_before_autoplay_but_show_all_counts_the_whole_queue() {
    use rune::{Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    let p = s.player.as_mut().unwrap();
    p.radio = false;
    let mut song = p.upcoming[0].clone();
    song.duration = Some(std::time::Duration::from_secs(90));
    p.upcoming = vec![song; 5].into();
    let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
    for (end, expected) in [
        (None, Some("5 songs to go, 8 min")),
        (Some(2), Some("2 songs to go, 3 min")),
        (Some(0), None),
    ] {
        rt.update(|s, _| {
            let mut p = s.player.clone().unwrap();
            p.queue.autoplay = end.into_iter().map(|at| at..5).collect();
            s.event(featherplay_controller::controller::UiEvent::Player(p));
        });
        rt.frame(0.);
        let all = rt.elements();
        let text = all.iter().filter_map(|e| e.text.as_deref());
        assert_eq!(text.clone().find(|line| line.contains("to go")), expected);
        assert!(text.clone().any(|line| line == "Show all 5"));
        for key in ["home-next", "home-show-all"] {
            let [_, _, w, h] = rt.presented(key).unwrap().0;
            assert!(w >= 24. && h >= 24., "{key} is {w} by {h}");
        }
    }
    rt.update(|s, _| {
        let mut p = s.player.clone().unwrap();
        let mut rows = p.upcoming.to_vec();
        p.queue.autoplay.clear();
        for row in &mut rows {
            row.video_type = featherplay_core::model::VideoType::Episode;
        }
        p.upcoming = rows.into();
        s.event(featherplay_controller::controller::UiEvent::Player(p));
    });
    rt.frame(0.);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("5 episodes to go, 8 min"))
    );
}

/// The next song can begin while the pointer is down, and the rows move up.
#[cfg(all(test, feature = "probe"))]
#[test]
fn a_press_on_a_coming_song_never_plays_the_one_that_took_its_place() {
    use featherplay_controller::controller::{Action, UiEvent};
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-home", true).unwrap();
    let mut rt = crate::browse::tests::window(s, (1280., 800.));
    let mut actions = rt.state.transport.capture_actions();
    let (x, y) = rt.find("home-next-0").unwrap();
    for begins in [true, false] {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.);
        if begins {
            rt.update(|s, _| {
                let mut p = s.player.clone().unwrap();
                p.current = Some(p.upcoming[0].clone());
                p.upcoming = p.upcoming[1..].into();
                s.event(UiEvent::Player(p));
            });
            rt.frame(0.);
        }
        rt.pointer_up(x, y);
        rt.frame(0.);
        let sent = std::iter::from_fn(|| actions.try_recv().ok());
        let plays = sent.filter(|a| matches!(a, Action::QueueFrom(..))).count();
        assert_eq!(plays, usize::from(!begins), "it changed: {begins}");
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_pick_comes_where_its_places_stood() {
    use crate::browse::tests::{half_a_second, sized, still, wait_for};
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for shortcuts in [true, false] {
        for width in [480., 1100., 1700., 2560.] {
            let mut s = crate::probe::start("still-home", true).unwrap();
            s.settings.shortcuts = shortcuts;
            s.player.as_mut().unwrap().current = None;
            let mut rt = still(s, (width, 1000.));
            wait_for(&mut rt, "Home", |rt| crate::home::settled(&rt.state));
            half_a_second(&mut rt);
            let keys = ["home-feature", "home-shelves"];
            let shown = keys.map(|key| rt.presented(key).unwrap().0);
            let art = rt.presented("home-art").unwrap().0;
            let buttons = ["home-toggle", "home-open-pick"].map(|k| rt.presented(k).unwrap().0);
            let title = rt.presented("home-shortcuts").map(|v| v.0);
            let mut kept = None;
            rt.update(|s, _| super::preview_wait(s, &mut kept));
            half_a_second(&mut rt);
            let at = format!("{width} {shortcuts}");
            assert_eq!(rt.presented(keys[0]).unwrap().0, shown[0], "{at}");
            assert_eq!(rt.presented("home-shortcuts").map(|v| v.0), title, "{at}");
            let covers = rt.presented("loading-note").unwrap().0;
            assert_eq!(covers[..2], shown[1][..2], "{at}");
            assert!(sized(&rt, art[2], art[3]).contains(&art), "{at}");
            for button in buttons {
                assert!(
                    sized(&rt, button[2], 40.).contains(&button),
                    "{at} {button:?}"
                );
            }
            assert!(!rt.frame(1. / 60.), "nothing runs while it waits");
            rt.update(|s, _| super::preview_wait(s, &mut kept));
            half_a_second(&mut rt);
            assert_eq!(keys.map(|key| rt.presented(key).unwrap().0), shown);
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_home_without_a_pick_keeps_the_shortcuts_in_place() {
    use crate::browse::tests::{half_a_second, still};
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.player.as_mut().unwrap().current = None;
    let mut rt = still(s, (1100., 1000.));
    let mut kept = None;
    rt.update(|s, _| super::preview_wait(s, &mut kept));
    half_a_second(&mut rt);
    let at = rt.presented("home-shortcuts").unwrap().0;
    rt.update(|s, _| {
        s.home.invalidate();
        s.home.accept(super::Reply::Feed(Default::default()));
    });
    half_a_second(&mut rt);
    assert!(rt.presented("home-nothing").is_some());
    assert!(rt.presented("loading-note").is_none());
    assert_eq!(rt.presented("home-shortcuts").unwrap().0, at);

    // Who has no account isn't promised a pick.
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.player.as_mut().unwrap().current = None;
    s.signed_in = false;
    let mut rt = still(s, (1100., 1000.));
    rt.update(|s, _| super::preview_wait(s, &mut None));
    half_a_second(&mut rt);
    assert!(rt.presented("home-feature").is_none());
    assert!(rt.presented("loading-note").is_some());
}
