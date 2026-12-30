//! Give the presence worker one copy of the adjusted cues. No window clock,
//! progress messages, or lyric view is needed to follow the song.
use featherplay_controller::controller::Action;
use featherplay_controller::presence::TimedLyrics;
use featherplay_core::model::VideoType;
use featherplay_integrations::discord::{Lyric, truncate_utf8};
use std::sync::Arc;

use super::Timing;
use crate::State;

pub(crate) fn enabled(s: &State) -> bool {
    s.settings.discord && s.settings.lyrics && s.settings.discord_options.live_lyrics
        && crate::preferences::has_discord(s)
        // A guest's lookup can be based on text chosen by the host.
        && s.current().is_some_and(|t| t.allows_lyrics() && t.video_type != VideoType::Room)
}

#[derive(PartialEq)]
struct Version {
    revision: u64,
    timing: Timing,
    readings: Option<u64>,
}

pub(crate) struct Published {
    version: Version,
    lyrics: Arc<TimedLyrics>,
}

pub(crate) fn preview(s: &State) -> Option<Lyric> {
    let published = s.lyrics.published.as_ref()?;
    published.lyrics.preview()
}

fn cues(s: &State) -> Vec<(u64, String)> {
    let l = &s.lyrics;
    let mut cues = Vec::new();
    let mut release = None;
    let mut previous = None;
    for line in l.lines() {
        let at = l.timing.to_song(line.start).as_millis() as u64;
        if previous == Some(at) {
            continue;
        }
        previous = Some(at);
        if let Some(end) = release.filter(|&end| end < at) {
            cues.push((end, String::new()));
        }
        let active = l.active(at);
        let text = active.map_or("", |i| {
            let original = &l.lines()[i].text;
            if s.settings.discord_options.romanize_lyrics {
                super::lookup::reading(s, i, original)
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or(original)
            } else {
                original
            }
        });
        // Nothing beyond the field limit can appear in the rendered activity.
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = truncate_utf8(&text, 128);
        if cues.last().map_or("", |(_, t): &(u64, String)| t.as_str()) != text {
            cues.push((at, text.to_owned()));
        }
        release = active.and_then(|i| l.ending(i));
    }
    if let Some(end) = release {
        cues.push((end, String::new()));
    }
    cues
}

fn sheet(s: &State) -> TimedLyrics {
    TimedLyrics::new(s.lyrics.request.as_ref().unwrap().id.0.clone(), cues(s))
}

/// Only the presence thread needs this answer. Do not invalidate the view.
pub(super) fn received(s: &mut State) {
    s.lyrics.quiet_reply = enabled(s) && !super::lines_visible(s) && !super::desktop_visible(s);
}

pub(crate) fn publish(s: &mut State) {
    let l = &s.lyrics;
    // A provisional match can be visible before the recording check. Tapping
    // can also hold the final answer back after the lookup has finished.
    let version = (enabled(s)
        && l.loading.is_none()
        && l.held.is_none()
        && l.karaoke_ready()
        && l.request
            .as_ref()
            .is_some_and(|r| s.current().is_some_and(|t| r.id == t.id)))
    .then(|| Version {
        revision: l.extra.revision,
        timing: l.timing,
        readings: s
            .settings
            .discord_options
            .romanize_lyrics
            .then_some(l.extra.readings),
    });
    if version.as_ref() == l.published.as_ref().map(|p| &p.version) {
        return;
    }
    let next = version.map(|version| Published {
        version,
        lyrics: Arc::new(sheet(s)),
    });
    if s.send(Action::DiscordLyric(
        next.as_ref().map(|p| p.lyrics.clone()),
    )) {
        s.lyrics.published = next;
    }
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use crate::lyrics::{Line, Sheet, lookup};
    use std::time::Duration;

    #[test]
    fn instrumentals_restore_the_song_and_keep_the_reading_place() {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.discord_options.romanize_lyrics = false;
        // A brief breath, a long note, a real break after a word, then two
        // line-timed breaks. The second already has an explicit blank stamp.
        let mut sheet = Sheet::default();
        for (start, end, text) in [
            (0, 3_000, "First"),
            (12_999, 28_000, "Held"),
            (38_000, 0, "Again"),
            (54_000, 0, "Again"),
            (56_000, 0, "   "),
            (72_000, 0, "Last"),
        ] {
            let start = Duration::from_millis(start);
            sheet.lines.push(Line {
                start,
                text: text.into(),
            });
            sheet.words.push(if end > 0 {
                vec![featherplay_lyrics::Part {
                    text: text.into(),
                    start,
                    end: Duration::from_millis(end),
                    spaced: false,
                }]
            } else {
                Vec::new()
            });
        }
        s.lyrics.show(sheet.into(), true);
        for offset in [0_i64, 500, -250] {
            s.lyrics.timing = Timing::shifted(offset);
            let at = |ms: u64| ms.saturating_add_signed(offset);
            let expected = [
                (0, "First"),
                (12_999, "Held"),
                (28_800, ""),
                (38_000, "Again"),
                (44_800, ""),
                (54_000, "Again"),
                (56_000, ""),
                (72_000, "Last"),
                (78_800, ""),
            ];
            assert_eq!(
                cues(&s),
                expected.map(|(ms, text)| (at(ms), text.to_owned())),
                "offset {offset}"
            );
            let l = &s.lyrics;
            assert_eq!(l.active(at(12_998)), Some(0), "short breath");
            assert_eq!(l.active(at(27_999)), Some(1), "still singing");
            // Seek between gaps, including backwards, without playing the lines first.
            for (i, end, next) in [
                (2, 44_800, 54_000),
                (1, 28_800, 38_000),
                (3, 56_000, 72_000),
            ] {
                assert_eq!(l.next_change(at(end - 1), false), Some(at(end)));
                assert_eq!(l.following(at(end)), (None, Some(i)));
                assert_eq!(l.next_change(at(end + 1_000), true), Some(at(next)));
                assert_eq!(l.active(at(next)), Some(if i == 3 { 5 } else { i + 1 }));
            }
        }
    }

    #[test]
    fn a_reading_on_the_same_beat_stays_below_the_sung_line_on_a_break() {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.discord_options.romanize_lyrics = false;
        let mut sheet = Sheet::default();
        for (start, text) in [(0, "Sung"), (0, "Reading"), (16_000, "Next")] {
            sheet.lines.push(Line {
                start: Duration::from_millis(start),
                text: text.into(),
            });
        }
        sheet.words.push(vec![featherplay_lyrics::Part {
            text: "Sung".into(),
            start: Duration::ZERO,
            end: Duration::from_secs(6),
            spaced: false,
        }]);
        s.lyrics.show(sheet.into(), true);
        s.lyrics.timing = Timing::shifted(16);
        assert_eq!(
            cues(&s),
            [(16, "Sung"), (6_816, ""), (16_016, "Next"), (22_816, "")]
                .map(|(at, text)| (at, text.to_owned()))
        );
        assert_eq!(s.lyrics.following(6_815), (Some(0), Some(0)));
        assert_eq!(s.lyrics.following(7_000), (None, Some(0)));
    }

    #[test]
    fn discord_waits_for_the_recording_check_before_sharing_lines() {
        use crate::lyrics::{Job, install};

        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.lyrics = true;
        s.settings.discord = true;
        s.settings.discord_options.live_lyrics = true;
        let mut actions = s.transport.capture_actions();
        let sheet = |text: &str| {
            let mut answer = Sheet::default();
            answer.lines.push(Line {
                start: Duration::ZERO,
                text: text.into(),
            });
            Arc::new(answer)
        };
        s.lyrics.loading = Some(Job(s.transport.runtime.spawn(std::future::pending())));
        let candidate = sheet("Candidate");
        install(&mut s, candidate.clone(), false);
        assert!(
            s.lyrics.karaoke_ready(),
            "the local view may show the candidate"
        );
        publish(&mut s);
        assert!(
            actions.try_recv().is_err(),
            "shared before the recording check"
        );

        // The reference can confirm the very same sheet, without a new revision.
        install(&mut s, candidate, true);
        publish(&mut s);
        assert!(matches!(
            actions.try_recv(),
            Ok(Action::DiscordLyric(Some(_)))
        ));

        // A fresh lookup must also take the old line off the song card.
        s.lyrics.loading = Some(Job(s.transport.runtime.spawn(std::future::pending())));
        install(&mut s, sheet("Other recording"), false);
        publish(&mut s);
        assert!(matches!(actions.try_recv(), Ok(Action::DiscordLyric(None))));
        // A final answer may have to wait until the listener stops tapping.
        s.lyrics.taps = Some(Vec::new());
        install(&mut s, Arc::new(Sheet::default()), true);
        assert!(s.lyrics.held.is_some());
        publish(&mut s);
        assert!(actions.try_recv().is_err());
        crate::lyrics::finish_taps(&mut s);
        publish(&mut s);
        assert!(actions.try_recv().is_err());
    }

    #[test]
    fn discord_shares_one_sheet_while_hidden_and_does_no_work_when_off() {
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
            .learn(&song, None, &["朝".into()], vec![Some("Asa".into())], &[]);
        let mut actions = s.transport.capture_actions();
        for _ in 0..100 {
            publish(&mut s);
        }
        let Action::DiscordLyric(Some(lines)) = actions.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(lines.track_id, track.0);
        assert!(lines.preview().is_none(), "wait for Discord to acknowledge");
        assert!(actions.try_recv().is_err());
        s.settings.discord_options.romanize_lyrics = false;
        publish(&mut s);
        assert!(matches!(
            actions.try_recv(),
            Ok(Action::DiscordLyric(Some(_)))
        ));
        s.settings.discord_options.live_lyrics = false;
        crate::lyrics::sync(&mut s);
        publish(&mut s);
        assert!(matches!(actions.try_recv(), Ok(Action::DiscordLyric(None))));
        assert!(s.lyrics.request.is_none());
        let generation = s.lyrics.generation;
        for _ in 0..100 {
            crate::lyrics::sync(&mut s);
            publish(&mut s);
        }
        assert_eq!(s.lyrics.generation, generation);
        assert!(actions.try_recv().is_err());
    }
}
