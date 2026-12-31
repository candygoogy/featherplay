//! Only the playing episode, shared by Now playing and the side panel.
//! Never request details for the rest of the queue.
use std::sync::Arc;
use std::time::Duration;

use featherplay_controller::catalog::Source;
use featherplay_core::model::TrackId;
use featherplay_core::text::plain;
use featherplay_ytm::{ApiError, convert::Notes};
use rune::{Color, El, col, row};
use tokio::task::JoinHandle;

use crate::State;
use crate::ui::parts::{self, Glyph};
use crate::ui::tokens::Type;
use crate::ui::{figures, hit, motion, times};

pub(crate) struct Listening {
    id: Arc<TrackId>,
    source: Arc<Source>,
    task: JoinHandle<()>,
    visible: [bool; 2],
    answer: Answer,
}

enum Answer {
    Pending,
    Failed,
    Empty,
    Ready(Notes),
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) fn episode(s: &State) -> bool {
    crate::controls::order::is_episode(s.current())
}

pub(crate) fn sync(s: &mut State) {
    ensure(s, |source, id| async move {
        source.episode(&id).await.map(|(_, notes)| notes)
    });
}

fn ensure<F: Future<Output = Result<Notes, ApiError>> + Send + 'static>(
    s: &mut State,
    load: impl FnOnce(Arc<Source>, Arc<TrackId>) -> F,
) {
    if !episode(s) {
        s.browse.listening = None;
        return;
    }
    let source = s.source();
    let visible = [
        !s.hidden && s.page.is_stage(),
        !s.hidden && s.queue_visible(),
    ];
    let same = current(s).is_some_and(|read| Arc::ptr_eq(&read.source, &source));
    if let Some(read) = s.browse.listening.as_mut().filter(|_| same) {
        // Player snapshots also come while a pane is open. Retry only on
        // the edge of a new visit, never on a clock tick or a failed reply.
        let opened = visible
            .into_iter()
            .zip(read.visible)
            .any(|(now, was)| now && !was);
        read.visible = visible;
        if !opened || !matches!(read.answer, Answer::Failed) {
            return;
        }
    }
    let id = Arc::new(s.current().unwrap().id.clone());
    s.browse.listening = None;
    if !visible.contains(&true) {
        return;
    }
    let post = s.post();
    let request = id.clone();
    let src = source.clone();
    let work = load(src.clone(), request.clone());
    let task = featherplay_controller::task::boxed_on(&s.transport.runtime, async move {
        let reply = work.await;
        post.send(move |s: &mut State| {
            if !crate::menus::current(s, &src) || !episode(s) {
                return;
            }
            let Some(read) = s
                .browse
                .listening
                .as_mut()
                .filter(|r| Arc::ptr_eq(&r.id, &request))
            else {
                return;
            };
            read.answer = match reply {
                Ok(notes) => {
                    s.browse.chapters.remember(&request, &notes);
                    if has_content(&notes) {
                        Answer::Ready(notes)
                    } else {
                        Answer::Empty
                    }
                }
                Err(_) => Answer::Failed,
            };
        });
    });
    s.browse.listening = Some(Box::new(Listening {
        id,
        source,
        task,
        visible,
        answer: Answer::Pending,
    }));
}

fn has_content(n: &Notes) -> bool {
    !n.times.is_empty() || !n.text.trim().is_empty()
}

fn current(s: &State) -> Option<&Listening> {
    let read = s.browse.listening.as_deref()?;
    (episode(s) && *read.id == s.current()?.id).then_some(read)
}

fn notes(s: &State) -> Option<&Notes> {
    match &current(s)?.answer {
        Answer::Ready(notes) => Some(notes),
        _ => None,
    }
}

pub(crate) fn tab(s: &State) -> Option<&'static str> {
    if matches!(current(s)?.answer, Answer::Failed) {
        return Some("Notes");
    }
    notes(s).map(|n| {
        if n.chapters && !n.times.is_empty() {
            "Chapters"
        } else {
            "Notes"
        }
    })
}

pub(crate) fn pending(s: &State) -> bool {
    current(s).is_some_and(|read| matches!(read.answer, Answer::Pending))
}

pub(crate) fn showing(s: &State) -> bool {
    // When one chapter list succeeds another, hold its place throughout
    // the read. Otherwise the cover would cross the window twice.
    s.page.is_stage()
        && (tab(s).is_some() || pending(s) && s.scene.words().open())
        && !crate::queue::side_notes(s)
}

pub(crate) fn next_change(s: &State, ms: u64) -> Option<u64> {
    let n = notes(s).filter(|n| n.chapters)?;
    let next = n
        .times
        .partition_point(|(at, _)| *at <= Duration::from_millis(ms));
    n.times.get(next).map(|(at, _)| at.as_millis() as u64)
}

fn still_playing(s: &State, id: &Arc<TrackId>) -> bool {
    current(s).is_some_and(|read| Arc::ptr_eq(id, &read.id))
}

pub(crate) fn view(s: &State, panel: bool, ink: Color, bottom: f32) -> El {
    let Some(read) = current(s) else { return col() };
    const ROW: f32 = 42.;
    const TOP: f32 = 16.;
    let Answer::Ready(n) = &read.answer else {
        // Keep the first line where the first chapter will be.
        let status = col().w_full().grow(1.).px(10.).pt(TOP).items_start();
        let status = if panel { status } else { status.center_y() };
        let line = row().w_full().min_h(ROW).center_y();
        if matches!(read.answer, Answer::Failed) {
            let id = read.id.clone();
            let label = s.tr("Try again");
            let again = parts::button::pill(
                &s.look,
                parts::Say::new("playing-notes-retry", &label),
                false,
                None,
            )
            .on_press(move |s: &mut State| {
                if still_playing(s, &id) {
                    s.browse.listening = None;
                    sync(s);
                }
            });
            let error = status
                .key("playing-notes-error")
                .child(line.key("playing-notes-message").child(parts::words(
                    &s.tr(/* tr */ "Couldn't load episode notes"),
                    Type::Text,
                    ink,
                )))
                .child(again);
            return motion::answers(error, s.wheel.reduced.get());
        }
        if matches!(read.answer, Answer::Pending) {
            let waiting = status
                .key("playing-notes-wait")
                .child(line.child(parts::say(&s.tr("Loading…"), Type::Text, ink.alpha(0.82))));
            return motion::waiting(waiting);
        }
        return status;
    };
    let heading = |name| {
        parts::words(&s.tr(name), Type::Section, ink)
            .w_full()
            .role("heading")
    };
    let mut body = col().w_full().px(10.);
    if let Some(last) = n.times.iter().map(|(at, _)| *at).max() {
        let wide = figures::wide(&times::length(last), Type::Text) + 2.;
        if !panel || !n.chapters {
            body = body.child(heading(if n.chapters { "Chapters" } else { "Timestamps" }).mb(8.));
        }
        let at = Duration::from_millis(s.position_ms);
        let active = n
            .chapters
            .then(|| n.times.partition_point(|cue| cue.0 <= at))
            .and_then(|i| i.checked_sub(1));
        for (i, (time, title)) in n.times.iter().enumerate() {
            let time = *time;
            let name = plain(title);
            let clock = times::length(time);
            let key = format!("playing-time-{i}");
            let marked = active == Some(i);
            let id = read.id.clone();
            let item = hit(&s.theme, &key, &format!("{clock} {name}"))
                .mx(-10.)
                .pl(10.)
                // Reserve the 16 px speaker and its gap on every chapter.
                // A long title must not rewrap as playback crosses a cue.
                .pr(if n.chapters && !marked { 38. } else { 10. })
                .min_h(ROW)
                .gap(12.)
                .a11y_selected(marked)
                .fill(ink.alpha(if marked { 0.12 } else { 0. }))
                .child(figures::label(&clock, Type::Text, ink.alpha(0.86)).w(wide))
                .child(
                    parts::words(&name, Type::RowTitle, ink)
                        .grow(1.)
                        .min_w(0.)
                        .wrap_anywhere(),
                )
                .children(marked.then(|| {
                    motion::answers(
                        Glyph::Volume.el(16., ink).key("chapter-playing"),
                        s.wheel.reduced.get(),
                    )
                }))
                .disabled(s.following())
                .on_press(move |s: &mut State| {
                    if still_playing(s, &id) && !s.following() {
                        s.seek(time.as_millis() as u64);
                    }
                });
            body = body.child(item);
        }
    }
    if !n.text.trim().is_empty() {
        if !panel || !n.times.is_empty() {
            body = body.child(
                heading("Episode notes")
                    .mt(if n.times.is_empty() { 0. } else { 24. })
                    .mb(8.),
            );
        }
        let id = read.id.clone();
        body = body.child(super::notes::text(
            n,
            "playing-notes-text",
            ink,
            ink.alpha(0.9),
            ink,
            move |s, i| {
                if still_playing(s, &id)
                    && let Some(url) = notes(s).and_then(|n| n.links.get(i)).map(|l| l.url.clone())
                {
                    crate::preferences::open_link(s, &url);
                }
            },
        ));
    }
    let list = crate::ui::scroll(&format!("playing-notes-{}", read.id.0))
        .w_full()
        .clip_fade(0., 8., 0., 8.)
        .pt(TOP)
        .pb(bottom + 16.);
    // Equal flexible ends center a short description and yield completely
    // when the list is taller than the viewport.
    let list = if panel {
        list.child(body)
    } else {
        list.child(col().grow(1.)).child(body).child(col().grow(1.))
    };
    motion::answers(list, s.wheel.reduced.get())
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use crate::browse::tests::{still, wait_for};
    use featherplay_controller::controller::{Action, UiEvent};
    use rune::tooling::HeadlessScopeGuard;

    #[test]
    fn failed_episode_notes_stay_open_and_retry_when_the_panel_reopens() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-listening-now-playing-lyrics", true).unwrap();
        s.browse.listening = None;
        ensure(&mut s, |_, _| {
            std::future::ready(Err(ApiError::Network("offline".into())))
        });
        let mut rt = still(s, (1100., 760.));
        wait_for(&mut rt, "notes retry", |rt| {
            rt.find("playing-notes-retry").is_some()
        });
        assert!(rt.find("notes-pane").is_some());
        let top = rt.presented("playing-notes-message").unwrap().0[1]
            - rt.presented("notes-pane").unwrap().0[1];
        let left = rt.presented("playing-notes-error").unwrap().0[0];
        let button = rt.presented("playing-notes-retry").unwrap().0[0];
        assert!(
            (button - left - 10.).abs() <= 1.,
            "retry should align with the message"
        );
        let failed = current(&rt.state).unwrap().id.clone();
        rt.update(|s, _| {
            sync(s);
            sync(s);
            s.toggle_queue();
        });
        rt.frame(0.);
        assert!(!rt.state.queue_visible());
        assert!(
            still_playing(&rt.state, &failed),
            "retried without a new visit"
        );
        rt.update(|s, _| s.toggle_queue());
        wait_for(&mut rt, "chapters after retry", |rt| {
            rt.find("playing-time-1").is_some()
        });
        assert!(!still_playing(&rt.state, &failed));
        assert!(rt.find("notes-pane").is_some());
        assert_eq!(tab(&rt.state), Some("Chapters"));
        let chapter =
            rt.presented("playing-time-0").unwrap().0[1] - rt.presented("notes-pane").unwrap().0[1];
        assert!(
            (chapter - top).abs() <= 1.,
            "message {top}, chapter {chapter}"
        );
    }

    #[test]
    fn episode_chapter_moves_at_the_boundary_and_jumps_without_replacing_the_queue() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-listening-now-playing", true).unwrap();
        s.settings.lyrics = false;
        // At this width Up next takes the place of the chapter list.
        s.settings.nowplaying_side_open = false;
        let mut p = s.player.clone().unwrap();
        p.playing = false;
        p.position = Duration::from_millis(786_999);
        s.event(UiEvent::Player(p.clone()));
        // Let the notes arrive after the first frame. Even with reduced
        // motion the chapters mount before they fade into view.
        s.browse.listening = None;
        let notes = s.hold_reply(sync);
        let mut rt = still(s, (1100., 760.));
        rt.update(move |s, _| notes(s));
        // In small steps a busy computer takes too long to draw the fade.
        for _ in 0..4 {
            rt.frame(0.25);
        }
        wait_for(&mut rt, "visible chapter list", |rt| {
            rt.presented("playing-time-1")
                .is_some_and(|(_, ink)| ink == 1.)
        });
        assert_eq!(next_change(&rt.state, 786_999), Some(787_000));
        for (i, ms) in [(1, 786_999), (2, 787_000), (0, 0)] {
            p.position = Duration::from_millis(ms);
            let player = p.clone();
            rt.update(move |s, _| s.event(UiEvent::Player(player)));
            rt.frame(0.);
            let active = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("chapter-playing"))
                .unwrap();
            assert!(
                active.path.contains(&format!("playing-time-{i}")),
                "{}",
                active.path
            );
        }
        let mut actions = rt.state.transport.capture_actions();
        rt.click("playing-time-1");
        assert!(matches!(actions.try_recv(), Ok(Action::SeekTo(at)) if at.as_secs() == 268));
        assert!(actions.try_recv().is_err());
    }

    #[test]
    fn episode_song_episode_keeps_the_panel_and_the_transport_in_place() {
        let _scope = HeadlessScopeGuard::enter();
        let song = crate::probe::start("still-now-playing", true)
            .unwrap()
            .current()
            .unwrap()
            .clone();
        for width in [480., 1100.] {
            let s = crate::probe::start("still-listening-now-playing-lyrics", true).unwrap();
            let original = s.player.clone().unwrap();
            let episode = original.current.clone().unwrap();
            let text = original.upcoming[0].clone();
            let mut none = text.clone();
            none.id.0 = "soundings05".into();
            let mut rt = still(s, (width, 800.));
            // Narrow windows always start with their drawer closed.
            if !rt.state.queue_visible() {
                rt.update(|s, _| s.toggle_queue());
                rt.frame(0.);
            }
            wait_for(&mut rt, "episode panel", |rt| {
                !pending(&rt.state) && rt.find("notes-pane").is_some()
            });
            let slots = |rt: &rune::Runtime<State>| {
                ["play", "next", "previous"].map(|key| rt.presented(key).map(|p| p.0))
            };
            let original_slots = slots(&rt);
            assert!(original_slots[0].is_some());
            for (track, pane, label) in [
                (episode.clone(), "notes-pane", Some("Chapters")),
                (song.clone(), "lyrics-pane", None),
                (episode.clone(), "notes-pane", Some("Chapters")),
                (text, "notes-pane", Some("Notes")),
                (none, "up-next-pane", None),
                (episode, "notes-pane", Some("Chapters")),
            ] {
                let mut player = original.clone();
                player.current = Some(track);
                rt.update(move |s, _| s.event(UiEvent::Player(player)));
                rt.frame(0.);
                if pending(&rt.state) {
                    assert!(rt.find("notes-pane").is_some());
                }
                wait_for(&mut rt, pane, |rt| {
                    !pending(&rt.state) && rt.find(pane).is_some()
                });
                assert_eq!(tab(&rt.state), label);
                assert!(rt.state.queue_visible());
                assert_eq!(rt.state.page, crate::Page::NowPlaying);
                assert_eq!(slots(&rt), original_slots);
                let song = pane == "lyrics-pane";
                for key in [
                    "song-lyrics",
                    "bar-lyrics",
                    "lyrics-translation-toggle",
                    "queue-tab-lyrics",
                ] {
                    if !song || key == "queue-tab-lyrics" {
                        assert_eq!(rt.find(key).is_some(), song, "{width}: {key}");
                    }
                }
                assert_eq!(rt.find("queue-tab-notes").is_some(), label.is_some());
            }
        }
        assert!(!has_content(&Notes::default()));
    }

    #[test]
    fn playing_notes_links_stay_inline_and_open_the_full_target() {
        use rune::{Key, Mods};
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-listening-now-playing", true).unwrap();
        s.settings.lyrics = false;
        s.settings.nowplaying_side_open = false;
        // A late answer gives the link a line box while the text is still
        // transparent and moving into the window.
        s.browse.listening = None;
        let notes = s.hold_reply(sync);
        let mut rt = still(s, (1100., 900.));
        rt.update(move |s, _| notes(s));
        wait_for(&mut rt, "visible playing notes links", |rt| {
            rt.presented("playing-notes-text")
                .is_some_and(|(_, ink)| ink == 1.)
                && rt.find("playing-notes-text-link-0").is_some()
        });
        assert!(rt.find("playing-link-0").is_none());
        let tree = rt.accessibility_tree();
        let link_node = tree
            .nodes
            .iter()
            .find_map(|(_, n)| (n.author_id() == Some("playing-notes-text-link-0")).then_some(n))
            .expect("inline link missing from Now playing accessibility tree");
        assert_eq!(format!("{:?}", link_node.role()), "Link");
        assert_eq!(
            link_node.label(),
            Some("https://example.org/soundings/V4Ijq...")
        );
        assert_eq!(
            link_node.url(),
            Some("https://example.org/soundings/V4Ijq987654")
        );

        let _ = crate::preferences::take_opened_link();
        rt.click("playing-notes-text-link-0");
        rt.frame(0.);
        assert_eq!(
            crate::preferences::take_opened_link().as_deref(),
            Some("https://example.org/soundings/V4Ijq987654")
        );

        rt.update(|_, tx| tx.focus("playing-time-4", true));
        rt.frame(0.);
        crate::probe::press(
            &mut rt,
            rune::KeyEvent {
                key: Key::Tab,
                mods: Mods::NONE,
            },
        );
        assert_eq!(rt.presented_focus_key(), Some("playing-notes-text-link-0"));
        crate::probe::press(
            &mut rt,
            rune::KeyEvent {
                key: Key::Enter,
                mods: Mods::NONE,
            },
        );
        assert_eq!(
            crate::preferences::take_opened_link().as_deref(),
            Some("https://example.org/soundings/V4Ijq987654")
        );
    }
}
