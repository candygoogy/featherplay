//! Use the same adjusted line as the player. Only changes go to the controller.
//! The presence thread handles Discord's rate limit independently of this clock.
use featherplay_controller::controller::Action;
use featherplay_core::model::VideoType;
use featherplay_integrations::discord::Lyric;
use featherplay_store::DiscordOptions;

use crate::State;

pub(crate) fn enabled(s: &State) -> bool {
    s.settings.discord && s.settings.lyrics && s.settings.discord_options.live_lyrics
        && crate::preferences::has_discord(s)
        // A guest's lookup can be based on text chosen by the host.
        && s.current().is_some_and(|t| t.video_type != VideoType::Room)
}

fn offset(s: &State) -> i64 {
    let max = DiscordOptions::MAX_LYRIC_OFFSET_MS;
    i64::from(s.settings.discord_options.lyric_offset_ms.clamp(-max, max))
}

/// A negative offset can put the first line before the start of the adjusted clock.
pub(crate) fn next_change(s: &State, ms: u64) -> Option<u64> {
    let shift = offset(s);
    let at = ms.checked_add_signed(shift);
    let next = match at {
        Some(at) => s.lyrics.next_change(at, false)?,
        None => s
            .lyrics
            .timing
            .to_song(s.lyrics.lines().first()?.start)
            .as_millis() as u64,
    };
    next.checked_add_signed(-shift).filter(|&t| t > ms)
}

fn current(s: &State) -> Option<(&str, &str)> {
    let l = &s.lyrics;
    let key = &l.request.as_ref()?.id;
    if s.current()?.id != *key || !l.karaoke_ready() {
        return None;
    }
    let i = l.active(s.position_ms.checked_add_signed(offset(s))?)?;
    let original = &l.lines().get(i)?.text;
    let reading = s
        .settings
        .discord_options
        .romanize_lyrics
        .then(|| super::lookup::reading(s, i, original))
        .flatten()
        .filter(|line| !line.trim().is_empty());
    Some((&key.0, reading.unwrap_or(original)))
}

fn owned((id, text): (&str, &str)) -> Lyric {
    Lyric {
        track_id: id.into(),
        text: text.into(),
    }
}

pub(crate) fn preview(s: &State) -> Option<Lyric> {
    current(s).map(owned)
}

pub(crate) fn publish(s: &mut State) {
    let playing = s
        .player
        .as_ref()
        .is_some_and(|p| p.playing && p.audible && !p.loading);
    let line = (playing && enabled(s)).then(|| current(s)).flatten();
    if line
        == s.lyrics
            .published
            .as_ref()
            .map(|l| (l.track_id.as_str(), l.text.as_str()))
    {
        return;
    }
    let line = line.map(owned);
    if s.send(Action::DiscordLyric(line.clone())) {
        s.lyrics.published = line;
    }
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use crate::lyrics::{Line, Sheet, lookup};
    use std::time::Duration;

    #[test]
    fn discord_lyrics_follow_the_hidden_player_offset_gaps_seeks_and_romanization() {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.lyrics = true;
        s.settings.lyrics_romanization = false;
        s.settings.lyrics_translation = true;
        s.settings.desktop_lyrics.on = false;
        s.settings.discord = true;
        s.settings.discord_options.live_lyrics = true;
        s.settings.discord_options.romanize_lyrics = true;
        s.hidden = true;
        s.navigate(crate::Page::Settings);
        let track = s.current().unwrap().id.clone();
        let song = s.lyrics.request.as_ref().unwrap().id.clone();
        assert_eq!(track, song);
        let lines = [(0, "朝"), (2500, ""), (3500, "Again")]
            .into_iter()
            .map(|(ms, line)| Line {
                start: Duration::from_millis(ms),
                text: line.into(),
            })
            .collect();
        s.lyrics.timing = Default::default();
        let mut sheet = Sheet::default();
        sheet.lines = lines;
        s.lyrics.show(sheet.into(), true);
        assert_eq!(
            lookup::wanted(&s),
            Some((None, true)),
            "no background translation"
        );
        s.lyrics
            .extra
            .learn(&song, None, &["朝".into()], vec![Some("Asa".into())]);
        s.position_ms = 0;
        s.settings.discord_options.lyric_offset_ms = -250;
        assert_eq!(next_change(&s, 0), Some(250));
        assert!(preview(&s).is_none());
        s.position_ms = 250;
        assert_eq!(preview(&s).unwrap().text, "Asa");
        s.settings.discord_options.romanize_lyrics = false;
        assert_eq!(preview(&s).unwrap().text, "朝");
        s.settings.discord_options.lyric_offset_ms = 500;
        assert_eq!(next_change(&s, 250), Some(2000));
        let mut actions = s.transport.capture_actions();
        let p = s.player.as_mut().unwrap();
        (p.playing, p.audible, p.loading) = (true, true, false);
        publish(&mut s);
        publish(&mut s);
        assert!(matches!(actions.try_recv(), Ok(Action::DiscordLyric(Some(l))) if l.text == "朝"));
        assert!(actions.try_recv().is_err());
        s.position_ms = 2000;
        publish(&mut s);
        assert!(matches!(actions.try_recv(), Ok(Action::DiscordLyric(None))));
        s.position_ms = 3000;
        publish(&mut s);
        assert!(
            matches!(actions.try_recv(), Ok(Action::DiscordLyric(Some(l))) if l.text == "Again")
        );
        s.position_ms = 1000;
        publish(&mut s);
        assert!(matches!(actions.try_recv(), Ok(Action::DiscordLyric(Some(l))) if l.text == "朝"));
        s.player.as_mut().unwrap().playing = false;
        publish(&mut s);
        assert!(matches!(actions.try_recv(), Ok(Action::DiscordLyric(None))));
        s.settings.discord_options.live_lyrics = false;
        crate::lyrics::sync(&mut s);
        assert!(s.lyrics.request.is_none());
    }
}
