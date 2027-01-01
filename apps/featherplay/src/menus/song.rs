//! Song actions share one ordered list for layout, pointer hits and keyboard focus.
use featherplay_controller::place::Place;
use featherplay_controller::stats::{CountOf, import::NAMED};
use featherplay_core::filters::Filtered;
use featherplay_core::model::{LikeStatus, Track};
use rune::{El, Tx};

use super::{Edit, Pick, SongRow, apply, aside, popup};
use crate::queue::Act;
use crate::ui::Icon;
use crate::ui::parts::pop::{self, Entry as _};
use crate::{State, browse, stats};

fn action(s: &State, key: &str, label: &str, icon: Icon, pick: Pick) -> El {
    let row = s.menus.open.row.clone();
    let button = popup::action(s, key, label, icon);
    let act = move |s: &mut State, tx: &mut Tx| {
        if s.menus.open.row == row {
            apply(s, tx, pick);
        }
    };
    if matches!(pick, Pick::Add) {
        return aside::opener(s, button, act);
    }
    if !matches!(pick, Pick::Rate(_)) {
        return button.on_entry(act);
    }
    let shown = |s: &State| {
        let (track, _) = s.menus.open.song.as_ref()?;
        Some((track.id.clone(), super::rating(s, track)))
    };
    crate::controls::of_rating(button, shown, move |s, tx| {
        if pop::meant(s, tx) {
            act(s, tx);
        }
    })
}

fn queue_actions(s: &State, track: &Track) -> Vec<Option<El>> {
    let item =
        |key: &str, label: &'static str, icon, pick| Some(action(s, key, &s.tr(label), icon, pick));
    let mut items = Vec::new();
    if !s.following() {
        let asked = s.menus.shown().row.upcoming();
        // A move or skip can finish before the closing menu has disappeared.
        let upcoming = asked.and_then(|row| {
            let position = if s.menus.open.song.is_some() {
                row.position(s)
            } else {
                s.menus.last_position
            };
            position.map(|pos| (pos, row.id))
        });
        let one = |id, act| Pick::Upcoming(Edit::One(id, act));
        if let Some((_, id)) = upcoming {
            items.push(item(
                "song-next",
                "Play next",
                Icon::PlayNext,
                one(id, Act::Next),
            ));
        } else if asked.is_none() {
            items.push(item("song-next", "Play next", Icon::PlayNext, Pick::Next));
        }
        items.push(item(
            "song-enqueue",
            "Add to queue",
            Icon::Enqueue,
            Pick::Queue,
        ));
        if let Some(((i, len), id)) = upcoming {
            items.push(item(
                "song-play",
                "Play",
                Icon::Play,
                Pick::Upcoming(Edit::Play(id)),
            ));
            if i > 0 {
                items.push(item(
                    "song-up",
                    /* tr */ "Move up",
                    Icon::Up,
                    one(id, Act::Up),
                ));
            }
            if i + 1 < len {
                items.push(item(
                    "song-down",
                    /* tr */ "Move down",
                    Icon::Down,
                    one(id, Act::Down),
                ));
            }
            items.push(item(
                "song-remove-queue",
                "Remove from queue",
                Icon::Delete,
                one(id, Act::Remove),
            ));
        } else if asked.is_none() && s.current().is_none_or(|current| current.id != track.id) {
            items.push(item("song-play", "Play", Icon::Play, Pick::Play));
        }
        items.push(None);
    }

    items
}

// Each gap is one divider, including when a release has no page links.
fn actions(s: &State, track: &Track) -> Vec<Option<El>> {
    let item =
        |key: &str, label: &'static str, icon, pick| Some(action(s, key, &s.tr(label), icon, pick));
    let copy_name = super::song_name(track).map(|_| {
        item(
            "menu-copy-name",
            /* tr */ "Copy name and artist",
            Icon::Copy,
            Pick::CopyName,
        )
    });
    if track.id.0.starts_with(NAMED) {
        let mut items = vec![item(
            "song-search",
            "Search for this song",
            Icon::Search,
            Pick::Search,
        )];
        items.extend(copy_name);
        return items;
    }

    let mut items = queue_actions(s, track);
    let rating = super::rating(s, track);
    let liked = rating == LikeStatus::Like;
    let disliked = rating == LikeStatus::Dislike;
    items.push(item(
        "song-like",
        if liked { "Remove like" } else { "Like" },
        if liked { Icon::Unlike } else { Icon::Like },
        Pick::Rate(if liked {
            LikeStatus::Indifferent
        } else {
            LikeStatus::Like
        }),
    ));
    items.push(item(
        "song-dislike",
        if disliked {
            "Remove “Not for me”"
        } else {
            "Not for me"
        },
        Icon::Dislike,
        Pick::Rate(if disliked {
            LikeStatus::Indifferent
        } else {
            LikeStatus::Dislike
        }),
    ));
    items.push(None);
    let links = items.len();
    if track.video_type == featherplay_core::model::VideoType::Episode {
        items.push(item(
            "song-episode",
            /* tr */ "Episode details",
            Icon::Link,
            Pick::Episode,
        ));
        if s.browse.episodes.available && s.rooms.view.is_none() {
            let played = s.browse.episodes.played(&track.id);
            let name = if played {
                /* tr */
                "Mark as unplayed"
            } else {
                /* tr */
                "Mark as played"
            };
            items.push(item(
                "song-mark-episode",
                name,
                Icon::Check,
                Pick::MarkEpisode(!played),
            ));
        }
        if let Some(show) = track.episode.as_ref().and_then(|e| e.show.as_ref())
            && !browse::at_place(s, &Place::Playlist(show.id.clone()))
        {
            items.push(item(
                "song-show",
                /* tr */ "Go to show",
                Icon::Album,
                Pick::Show,
            ));
        }
    }
    for (i, artist) in track.artists.iter().enumerate() {
        let Some(id) = &artist.id else { continue };
        if id.0.is_empty() || browse::at_place(s, &Place::Artist(id.clone())) {
            continue;
        }
        let mut label = s.tr("Go to artist");
        if track.artists.len() > 1 {
            label.push_str(&format!(" · {}", artist.name));
        }
        items.push(Some(action(
            s,
            &format!("song-artist-{i}"),
            &label,
            Icon::Person,
            Pick::Artist(i),
        )));
    }
    if let Some(artist) = track.artists.first().filter(|a| !a.name.trim().is_empty()) {
        let blocked = s.filters.blocks(artist);
        let mut label = s.tr(if blocked {
            "Unblock artist"
        } else {
            "Block artist"
        });
        if track.artists.len() > 1 {
            label.push_str(&format!(" · {}", artist.name));
        }
        items.push(Some(action(
            s,
            "song-block",
            &label,
            Icon::Block,
            Pick::Block(!blocked),
        )));
    }
    if let Some(album) = &track.album
        && !album.id.0.is_empty()
        && !browse::at_place(s, &Place::Album(album.id.clone()))
    {
        items.push(item("song-album", "Go to album", Icon::Album, Pick::Album));
    }
    if items.len() != links {
        items.push(None);
    }
    // A playlist stores only the ID. Music can return the same video
    // without the live badge required to choose the broadcast player.
    if !track.is_live() {
        items.push(item(
            aside::ROW,
            "Add to playlist",
            Icon::PlaylistAdd,
            Pick::Add,
        ));
    }
    let remove = matches!(&s.menus.shown().row, SongRow::Playlist(row)
        if s.menus.open.song.is_none() || row.position(s, &track.id).is_some());
    if remove {
        items.push(item(
            "song-remove-playlist",
            "Remove from playlist",
            Icon::Remove,
            Pick::Remove,
        ));
    }
    if !track.is_live() && !s.following() && crate::state::radio_seed(track) {
        items.push(item("song-radio", "Start radio", Icon::Radio, Pick::Radio));
    }
    if !track.is_live() || remove {
        items.push(None);
    }
    items.push(item(
        "song-speakers",
        "Play on…",
        Icon::Outputs,
        Pick::Speakers,
    ));
    if !track.is_live() {
        items.push(item(
            "song-room",
            "Listen together…",
            Icon::Room,
            Pick::Room,
        ));
    }
    items.push(None);
    if let Some(toggle) = &track.library {
        items.push(item(
            "song-library",
            if toggle.saved {
                "Remove from library"
            } else {
                "Save to library"
            },
            Icon::Library,
            Pick::Save,
        ));
    }
    items.extend(copy_name);
    if track.is_live() {
        items.push(item(
            "song-browser",
            "Open in browser",
            Icon::Open,
            Pick::Browser,
        ));
    }
    items.push(item("menu-copy", "Copy link", Icon::Link, Pick::Copy));
    items
}

pub(super) fn song(s: &State, width: f32, track: &Track) -> popup::Panel {
    let name = track.display_title();
    let mut notes = Vec::new();
    if !s.following()
        && let Some(reason) = s.filters.why(track)
    {
        notes.push(s.tr(match reason {
            Filtered::Artist => "Skipped: you blocked this artist",
            Filtered::Explicit => "Skipped: explicit",
        }));
    }
    if !track.id.0.starts_with(NAMED)
        && let Some(line) = stats::counts_line(s, CountOf::Song, &track.id.0)
    {
        notes.push(line);
    }

    let artists = crate::controls::artists(track);
    let heading = popup::heading(s, s.cover(track, 40.).radius(8.), &name, &artists);
    popup::panel(s, width, 256., &name, heading, actions(s, track), notes)
}
