//! What friends see on Discord, from the same model that is sent there.

use std::time::{Duration, SystemTime};

use featherplay_controller::controller::now_playing;
use featherplay_core::tr;
use featherplay_integrations::{NowPlaying, discord};
use featherplay_store::{DiscordOptions, DiscordStatusText};
use rune::{El, col, el, row};

use crate::preferences::aside::Side;
use crate::preferences::form::Form;
use crate::ui::look::Look;
use crate::ui::motion;
use crate::ui::parts::{self, Glyph};
use crate::ui::times;
use crate::ui::tokens::{Type, radius};
use crate::{State, art};

pub(super) const STATUS: &str = "discord-status";
pub(super) const ACTIVITY: &str = "discord-activity";
pub(super) const LINKS: &str = "discord-links";
pub(super) const TIME: &str = "discord-time";
pub(super) const BUTTON: &str = "discord-button";
pub(super) const LYRICS: &str = "discord-lyrics";

fn sample() -> NowPlaying {
    NowPlaying {
        track_id: Some("sample".into()),
        title: tr!("Song title").into(),
        artist: tr!("Artist").into(),
        artist_id: Some("sample".into()),
        album: Some(tr!("Album").into()),
        album_id: None,
        art_url: None,
        playing: true,
        position: Duration::from_secs(72),
        duration: Some(Duration::from_secs(210)),
        speed: 1.,
    }
}

/// What the status says in a list of members.
fn status(o: &DiscordOptions, card: &discord::Card) -> String {
    let named = match card.status_text {
        DiscordStatusText::App => None,
        DiscordStatusText::Artist => card.state.as_deref(),
        DiscordStatusText::Title => Some(card.details.as_str()),
    };
    match named {
        Some(name) => tr!("Listening to {}", name),
        None if o.valid_custom_app_id().is_some() => tr!("Listening to Custom app").into(),
        None => tr!("Listening to featherplay").into(),
    }
}

/// The option under the pointer lights the part it changes. The two share
/// their hover, so no new view is needed for it.
fn lit(look: &Look, part: &'static str, reach: f32, node: El) -> El {
    let ground = el()
        .w_full()
        .h_full()
        .radius(radius::FIELD)
        .group_fill(look.tone);
    let at = Some(-reach);
    node.child(motion::row(
        el().pin(at, at, at, at)
            .hover_group_shared(part)
            .hover_passes_below()
            .child(ground)
            .a11y_hidden(),
    ))
}

/// The list of members, with the status in it.
fn members(look: &Look, status: El) -> El {
    let face = || el().size(30., 30.).radius(15.).fill(look.tone);
    let blank = |wide: f32| el().w_frac(wide).h(8.).radius(4.).fill(look.tone);
    let other = || {
        row()
            .w_full()
            .gap(10.)
            .center_y()
            .child(face())
            .child(col().grow(1.).gap(6.).child(blank(0.6)).child(blank(0.38)))
    };
    let you = face().center().child(Glyph::Artist.el(16., look.ink2));
    let you = row().w_full().gap(10.).center_y().child(you).child(
        col()
            .grow(1.)
            .flex_basis(0.)
            .min_w(0.)
            .child(parts::say(tr!("You"), Type::Button, look.ink))
            .child(lit(look, STATUS, 4., row().items_start()).child(status)),
    );
    let list = col()
        .w_full()
        .padding(20.)
        .gap(12.)
        .radius(radius::SURFACE)
        .fill(look.raised)
        .a11y_hidden()
        .child(parts::say(tr!("Member list"), Type::Label, look.ink2))
        .child(you)
        .child(other())
        .child(other());
    match look.edge {
        Some(edge) => list.border(1., edge),
        None => list,
    }
}

/// A local sample is also available on builds without an application ID.
pub(in crate::preferences) fn available(s: &State) -> bool {
    super::has_discord(s) || s.settings.discord_options.live_lyrics
}

/// Among the rows, or larger and with the list of members beside them.
pub(in crate::preferences) fn view(f: &Form<'_>) -> El {
    let (s, look): (&State, _) = (f.s, f.look);
    let beside = f.side == Side::Sample;
    let o = &s.settings.discord_options;
    let sharing = s.settings.discord && super::has_discord(s);
    let track = s.current().map_or_else(sample, |track| {
        let playing = !sharing || s.player.as_ref().is_some_and(|p| p.playing);
        now_playing(track, playing, Duration::from_millis(s.position_ms))
    });
    let mut card = discord::card(&track, SystemTime::now(), o);
    // Allow a local preview before enabling sharing, including on builds without an app ID.
    let sample_line = o.live_lyrics && (!sharing || s.current().is_none());
    let mut has_line = false;
    if o.live_lyrics {
        let lyric = if sample_line {
            Some(discord::Lyric {
                track_id: track.track_id.clone().unwrap_or_default(),
                text: tr!("A little light along the way").into(),
            })
        } else if crate::lyrics::discord::enabled(s)
            && s.player.as_ref().is_some_and(|p| p.audible && !p.loading)
        {
            crate::lyrics::discord::preview(s)
        } else {
            None
        };
        if let Some(lyric) = lyric {
            discord::add_lyric(&mut card, &track, o, &lyric);
            has_line = true;
        }
    }
    let line = |value: &str, style, colour, linked: bool| {
        let word = parts::say(value, style, colour).help_when_truncated(value);
        let line = linked.then(|| {
            el().pin(Some(0.), None, Some(0.), Some(1.))
                .h(1.)
                .fill(look.rail)
        });
        col().max_w_full().child(word).children(line)
    };
    let small = |value: &str| parts::say(value, Type::SecondLine, look.ink2);
    let mut song = lit(look, LINKS, 6., col().items_start()).child(line(
        &card.details,
        Type::RowTitle,
        look.ink,
        card.details_url.is_some(),
    ));
    if let Some(text) = &card.state {
        song = song.child(line(
            text,
            Type::SecondLine,
            look.ink2,
            card.state_url.is_some(),
        ));
    }
    // A switch changes the preview. Neither the clock nor typing in
    // the format field should start that change again.
    let still = s.wheel.reduced.get();
    let answer = |el: El| {
        let mode = match (has_line, o.lyric_status) {
            (true, true) => "preview-lyric-status",
            (true, false) => "preview-lyric",
            (false, _) => "preview-title",
        };
        motion::answers(el.key(mode), still)
    };
    let song = lit(look, LYRICS, 4., col().items_start()).child(answer(song));
    let at = times::moment(track.position.as_millis() as u64);
    let time = match (card.start, card.end, track.duration) {
        (_, Some(_), Some(total)) => {
            let done = (track.position.as_secs_f32() / total.as_secs_f32()).clamp(0., 1.);
            let rail = el()
                .grow(1.)
                .h(4.)
                .radius(2.)
                .fill(look.rail)
                .child(el().w_frac(done).h(4.).radius(2.).fill(look.ink));
            Some(
                row()
                    .w_full()
                    .gap(10.)
                    .center_y()
                    .child(parts::say(&at, Type::Clock, look.ink2))
                    .child(rail)
                    .child(parts::say(&times::length(total), Type::Clock, look.ink2)),
            )
        }
        (Some(_), None, _) => {
            let time = tr!("{} elapsed", at);
            Some(row().child(crate::ui::figures::label(&time, Type::Time, look.ink2)))
        }
        _ => None,
    };
    // Its clock runs with the song, which builds no view by itself.
    if let Some(p) = s
        .player
        .as_deref()
        .filter(|p| p.playing && !s.hidden && time.is_some())
    {
        let ms = (1_000 - s.position_ms % 1_000) as f32 / p.speed.clamp(0.1, 4.);
        f.cx.wake_at_unix(f.cx.unix_ms() + ms.ceil() as i64);
    }
    let words = col()
        .grow(1.)
        .flex_basis(0.)
        .min_w(0.)
        .gap(8.)
        .child(song)
        .children(time.map(|time| lit(look, TIME, 6., time)));
    let side = if beside { 108. } else { 72. };
    let cover = parts::cover::cover(look, side, art::playing_pixels(s));
    let status = status(o, &card);
    let heading = || answer(small(&status));
    let activity = row()
        .w_full()
        .gap(if beside { 18. } else { 14. })
        .center_y()
        .child(cover)
        .child(words);
    let ground = if beside { look.raised } else { look.tone };
    let mut face = lit(
        look,
        ACTIVITY,
        0.,
        col()
            .w_full()
            .padding(if beside { 20. } else { 16. })
            .radius(radius::SURFACE)
            .fill(ground),
    )
    .key("pref-discord-preview")
    .role("group")
    .label(tr!("Discord preview"))
    .gap(10.)
    .child(lit(look, STATUS, 6., row().items_start()).child(heading()))
    .child(activity);
    if let Some(edge) = look.edge {
        face = face.border(1., edge);
    }
    if let Some((label, _)) = &card.button {
        // A picture of the button. It cannot be pressed.
        let face_of = row()
            .w_full()
            .h(32.)
            .mt(4.)
            .center()
            .gap(8.)
            .radius(16.)
            .fill(look.tone);
        face = face.child(lit(look, BUTTON, 0., face_of).child(parts::say(
            label,
            Type::Button,
            look.ink,
        )));
    }
    let mut under = Vec::new();
    let hint = if !s.settings.lyrics {
        tr!("Turn on Show lyrics in Lyrics to share synced lines.")
    } else {
        tr!("The preview uses a sample lyric.")
    };
    let explain = o.live_lyrics && (!s.settings.lyrics || sample_line);
    if card.button.is_some() {
        under.push(f.note(tr!("Discord shows this button to others, not to you.")));
    }
    if !sharing {
        under.push(f.note(tr!(
            "This is what friends would see. Nothing shows while Discord status is off."
        )));
    } else if s.current().is_none() {
        under.push(f.note(tr!("Nothing is playing, so a sample song stands in.")));
    }
    let gap = if beside { 4. } else { 8. };
    let bottom = if under.is_empty() { 0. } else { gap };
    let hint = col()
        .key("discord-line-hint")
        .w_full()
        .pb(bottom)
        .child(f.note(hint));
    let hint = if explain { hint } else { hint.a11y_hidden() };
    let notes = col()
        .w_full()
        .child(motion::opens(hint, explain, still))
        .child(col().w_full().gap(gap).children(under));
    if beside {
        return col()
            .w_full()
            .gap(14.)
            .child(face)
            .child(members(look, heading()))
            .child(notes.px(2.));
    }
    col()
        .w_full()
        .pt(14.)
        .pb(6.)
        .gap(8.)
        .child(face)
        .child(notes)
}

#[cfg(test)]
#[test]
fn the_card_uses_the_music_and_only_a_valid_custom_id() {
    let mut options = DiscordOptions::default();
    let mut track = sample();
    track.title = "Evening".into();
    track.artist = "Sample Artist".into();
    for (choice, name) in [
        (DiscordStatusText::Artist, "Sample Artist"),
        (DiscordStatusText::Title, "Evening"),
    ] {
        options.status_text = choice;
        let card = discord::card(&track, SystemTime::now(), &options);
        assert_eq!(status(&options, &card), tr!("Listening to {}", name));
        assert!(card.details_url.is_some() && card.state_url.is_some());
    }
    options.status_text = DiscordStatusText::App;
    for (id, expected) in [
        ("invalid", tr!("Listening to featherplay")),
        ("123456789012345678", tr!("Listening to Custom app")),
        ("", tr!("Listening to featherplay")),
    ] {
        options.custom_app_id = id.into();
        let card = discord::card(&track, SystemTime::now(), &options);
        assert_eq!(status(&options, &card), expected);
    }
}
