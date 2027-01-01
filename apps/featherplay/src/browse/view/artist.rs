use crate::messages::Message;
use featherplay_core::{model::ArtistId, text::plain, tr};
use featherplay_ytm::{ArtistSummary, HomeItem};
use rune::{El, col, row};

use super::{
    Action, Detail, State, Toggle,
    collection::{Layout, pill, play_width, tool},
    menus, play_all,
};
use crate::ui::{Icon, muted, parts::Glyph, title};

pub(super) fn header(s: &State, layout: Layout) -> El {
    let b = &s.browse;
    let data = &b.content;
    let generation = b.generation;
    let t = &s.theme;
    let size = layout.side;
    let wide = size >= 400.;
    let room = layout.text_width();
    let cover = super::covers::header(s, size, || super::collection::portrait(s, None, size));
    let kind = if data.podcast { "Podcast" } else { "Artist" };
    let info = layout.info(s, &s.tr(kind), &plain(&data.title), &data.subtitle);
    let mut actions = row()
        .gap(if wide { 8. } else { 4. })
        .center_y()
        .w_full()
        .flex_wrap();
    let mut play_space = 0.;
    if data
        .groups
        .first()
        .and_then(|g| g.rows.tracks())
        .is_some_and(|tracks| !tracks.is_empty())
    {
        let first = b.pick(0, 0);
        let (word, plays, act) = play_all(s, first);
        let icon = if plays { Icon::Pause } else { Icon::Play };
        let play = pill(t, "browse-play-0", &word, icon, true);
        play_space = play_width(s) + 20. + 18. + if wide { 6. } else { 4. };
        let play = if wide {
            play.px(10.).gap(6.)
        } else {
            play.h(36.).px(10.).gap(4.)
        };
        actions = actions.child(play.w(play_space).on_press(act));
        if wide && !data.podcast && !s.following() {
            actions = actions.child(
                pill(t, "artist-radio", &s.tr("Radio"), Icon::Radio, false)
                    .px(10.)
                    .gap(6.)
                    .label(s.tr("Start radio"))
                    .on_press(move |s: &mut State| first.activate(s, Action::Radio)),
            );
        }
    }
    if let Some(Toggle::Artist(_, on)) = &data.toggle {
        let label = s.tr(if *on { "Unsubscribe" } else { "Subscribe" });
        let icon = if *on { Icon::Check } else { Icon::Plus };
        let toggle = if wide {
            let text = if *on {
                s.tr("Subscribed")
            } else {
                label.clone()
            };
            pill(t, "browse-save", &text, icon, false)
                .label(&label)
                .px(10.)
                .gap(6.)
        } else {
            const PAD: f32 = 7.;
            let other = s.tr(if *on { "Subscribe" } else { "Unsubscribe" });
            let width = |word: &str| {
                crate::ui::parts::slots::wide(word, crate::ui::tokens::Type::RowTitle.style(), PAD)
            };
            let space = width(&label).max(width(&other));
            if play_space + space + 44. <= room {
                crate::ui::button(t, "browse-save", &label, false)
                    .px(PAD)
                    .w(space)
                    .h(36.)
                    .radius(18.)
            } else {
                crate::ui::icon_button(t, "browse-save", &label, icon, *on)
                    .size(36., 36.)
                    .radius(18.)
                    .fill(t.selected())
                    .help(t.tooltip(&label))
            }
        };
        let toggle = if super::removal::runs(s) {
            toggle.disabled(true).description(super::removal::wait(s))
        } else {
            toggle.disabled(data.saving)
        };
        actions = actions.child(toggle.on_press(move |s: &mut State| {
            if s.browse.generation == generation
                && s.browse
                    .source
                    .as_deref()
                    .is_some_and(|source| menus::current(s, source))
                && let Some(Toggle::Artist(id, on)) = s.browse.content.toggle.clone()
            {
                let Some(Detail::Artist(page)) = s.browse.detail.clone() else {
                    return;
                };
                let artist = ArtistSummary {
                    id: page,
                    name: s.browse.content.title.clone(),
                    thumbnail: s.browse.content.cover.clone(),
                };
                subscribe(s, id, !on, artist);
            }
        }));
    }
    let side = if wide { 40. } else { 36. };
    actions = actions.child(
        tool(s, "artist-more", &s.tr("More"), Glyph::More, side).on_press(menus::opener::button(
            "artist-more",
            move |s: &mut State| {
                let b = &s.browse;
                if b.generation != generation {
                    return;
                }
                let (Some(Detail::Artist(id)), Some(src)) = (&b.detail, &b.source) else {
                    return;
                };
                let item = HomeItem::Artist(ArtistSummary {
                    id: id.clone(),
                    name: b.content.title.clone(),
                    thumbnail: b.content.cover.clone(),
                });
                menus::open_card(s, item, src.clone());
            },
        )),
    );
    let mut head = layout.head(cover.a11y_hidden(), info, actions);
    if !layout.stacked
        && let Some(album) = &data.newest
    {
        let name = plain(&album.title);
        let id = album.id.clone();
        let line = col()
            .min_w(0.)
            .grow(1.)
            .gap(3.)
            .child(
                title(t, &name, 14.)
                    .w_full()
                    .help_when_truncated(name.as_ref()),
            )
            .child(muted(t, album.year.as_deref().unwrap_or_default()));
        let tile = super::collection::small_row(s, "artist-newest", &name)
            .py(8.)
            .gap(12.)
            .child(s.image_in(album.thumbnail.as_deref(), 56., 6.))
            .child(line)
            .on_press(move |s: &mut State| {
                if s.browse.generation == generation {
                    super::open(s, Detail::Album(id.clone()));
                }
            });
        head = head.child(
            col()
                .w_full()
                .mt(12.)
                .gap(5.)
                .child(muted(t, &s.tr("Newest")))
                .child(tile),
        );
    }
    head
}

fn show(s: &mut State, channel: &ArtistId, on: bool, busy: bool) {
    let data = &mut s.browse.content;
    if let Some(Toggle::Artist(id, shown)) = &mut data.toggle
        && id == channel
    {
        *shown = on;
        data.saving = busy;
    }
}

fn subscribe(s: &mut State, channel: ArtistId, on: bool, artist: ArtistSummary) {
    let source = s.source();
    if s.browse
        .subscriptions
        .get(&channel)
        .is_some_and(|&(shown, busy)| busy || shown == on)
        || super::removal::runs(s)
        || !menus::account(s, &source, "Sign in to subscribe to artists")
    {
        return;
    }
    s.browse.subscriptions.insert(channel.clone(), (on, true));
    show(s, &channel, on, true);
    let id = channel.clone();
    menus::request(
        s,
        source.clone(),
        move |src| async move { src.subscribe(&id, on).await },
        move |s, result| {
            let shown = if result.is_ok() { on } else { !on };
            s.browse
                .subscriptions
                .insert(channel.clone(), (shown, false));
            show(s, &channel, shown, false);
            let name = plain(&artist.name).into_owned();
            if result.is_ok() {
                let item = HomeItem::Artist(artist.clone());
                crate::browse::changed(s, &item, Some(channel.0.clone()), on);
            }
            if let Err(error) = result {
                let message = if on {
                    tr!("Couldn't subscribe to {}.", name)
                } else {
                    tr!("Couldn't unsubscribe from {}.", name)
                };
                super::save_failure(s, message, error);
            } else if !on {
                let picture = artist.thumbnail.clone();
                let message = Message::of(name, tr!("Unsubscribed"))
                    .artist(s, picture.as_deref())
                    .gone();
                let card = (HomeItem::Artist(artist.clone()), Some(channel.0.clone()));
                let undo = move |s: &mut State, _, _| {
                    subscribe(s, channel.clone(), true, artist.clone());
                };
                super::removal::offer(s, message, s.tr("Undo"), source, vec![card], undo);
            }
        },
    );
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn header_tools_match_the_play_button() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, width, play, more) in [
        ("search", 1100., "search-play", "search-more"),
        ("artist", 2560., "browse-play-0", "artist-more"),
        ("artist", 480., "browse-play-0", "artist-more"),
    ] {
        let s = crate::probe::start(page, true).unwrap();
        let rt = crate::browse::tests::still(s, (width, 1440.));
        let height = |key| rt.presented(key).unwrap().0[3];
        assert_eq!(height(play), height(more), "{page} at {width}");
    }
}
