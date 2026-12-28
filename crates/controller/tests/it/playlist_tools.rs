//! End-to-end controller tests for playlist tools:
//! - Undoable playlist song removal (hold, undo, flush on leaving page, flush on quit,
//!   timer expiry, a second removal sending the first, a refused write put back in place,
//!   rows hidden from a playlist read meanwhile).
//! - Save queue as playlist (default name from "Playing from", custom name and privacy,
//!   nothing for an empty queue).

use std::sync::Arc;
use std::time::Duration;

use featherplay_controller::catalog::{Catalog, Source};
use featherplay_controller::controller::{
    Action, Controller, FileProblem, PendingRemovalState, PlayingFrom, PlaylistAction,
    PlaylistEvent, QueueAction, ResolveFuture, TestResolver, UiEvent, UiLink,
};
use featherplay_controller::fixtures::Fixtures;
use featherplay_controller::playlist_edit::remove_rows;
use featherplay_core::model::{LikeStatus, PlaylistId, Track, TrackId, VideoType};
use featherplay_store::{Paths, Settings};
use featherplay_ytm::{ApiError, EntryId, PlaylistPrivacy, PlaylistRemove, YtMusic};
use tokio::sync::mpsc;

use crate::test_home;

struct NoopResolver;

impl TestResolver for NoopResolver {
    fn resolve(&self, _: &TrackId) -> ResolveFuture<'_> {
        Box::pin(std::future::pending())
    }
    fn refused(&self, _: &TrackId, _: &str, _: u64) {}
    fn usable(&self, _: &str) -> bool {
        true
    }
    fn health_epoch(&self) -> u64 {
        0
    }
}

fn track(id: &str, title: &str) -> Track {
    Track {
        id: TrackId(id.into()),
        title: title.into(),
        artists: Vec::new(),
        album: None,
        duration: Some(Duration::from_secs(180)),
        video_type: VideoType::Song,
        thumbnail: None,
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        explicit: false,
        library: None,
    }
}

fn item(entry: &str, video: &str) -> PlaylistRemove {
    PlaylistRemove {
        entry: EntryId(entry.into()),
        track: TrackId(video.into()),
    }
}

struct Harness {
    _home: crate::TestHome,
    catalog: Catalog,
    actions: mpsc::UnboundedSender<Action>,
    _commands: mpsc::UnboundedSender<featherplay_integrations::UiCommand>,
    events: mpsc::UnboundedReceiver<UiEvent>,
    thread: std::thread::JoinHandle<()>,
}

fn paths(home: &std::path::Path) -> Paths {
    Paths {
        config: home.join("config"),
        cache: home.join("cache"),
        state: home.join("state"),
    }
}

impl Harness {
    async fn start(name: &str, source: Source, hold: Option<Duration>) -> Self {
        let settings = Settings {
            autoplay: false,
            ..Settings::default()
        };
        Self::start_in(test_home(name), settings, source, hold).await
    }

    async fn start_in(
        home: crate::TestHome,
        settings: Settings,
        source: Source,
        hold: Option<Duration>,
    ) -> Self {
        let paths = paths(&home);
        let rt = tokio::runtime::Handle::current();
        let catalog = Catalog::new(rt.clone()).expect("catalog");
        catalog.set(source);
        let shared = catalog.clone();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (act_tx, act_rx) = mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let ui = UiLink {
            commands: cmd_rx,
            controls: cmd_tx.downgrade(),
            actions: act_rx,
            events: Box::new(move |ev| {
                let _ = ev_tx.send(ev);
            }),
            catalog,
        };
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let thread = std::thread::spawn(move || {
            rt.block_on(async move {
                let mut controller = Controller::start_with_test_resolver(
                    paths,
                    ui,
                    settings,
                    Arc::new(NoopResolver),
                )
                .await
                .expect("start controller");
                if let Some(hold) = hold {
                    controller.set_removal_hold(hold);
                }
                let _ = ready_tx.send(());
                controller.run().await;
            });
        });
        ready_rx.await.expect("controller started");
        Self {
            _home: home,
            catalog: shared,
            actions: act_tx,
            _commands: cmd_tx,
            events: ev_rx,
            thread,
        }
    }

    fn remove(&self, id: u64, items: Vec<PlaylistRemove>) {
        let playlist = PlaylistId("PLmine".into());
        let remove = PlaylistAction::Remove {
            id,
            playlist,
            items,
        };
        self.actions.send(Action::Playlist(remove)).unwrap();
    }

    fn send(&self, action: PlaylistAction) {
        self.actions.send(Action::Playlist(action)).unwrap();
    }

    /// The songs of `rows` (with entries `e<n>`) a read of the playlist shows now.
    fn read_shows(&self, rows: &[&str]) -> Vec<String> {
        let mut tracks: Vec<Track> = rows.iter().map(|id| track(id, id)).collect();
        let mut entries = (0..rows.len())
            .map(|i| Some(EntryId(format!("e{i}"))))
            .collect();
        let pl = PlaylistId("VLPLmine".into());
        (self.catalog).drop_removed(&pl, &mut tracks, &mut entries, &mut Vec::new());
        tracks.into_iter().map(|t| t.id.0).collect()
    }

    async fn next_playlist_event(&mut self) -> PlaylistEvent {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match self.events.recv().await.expect("events open") {
                    UiEvent::Playlist(ev) => return ev,
                    _ => continue,
                }
            }
        })
        .await
        .expect("playlist event within timeout")
    }

    async fn quit(self) -> Vec<PlaylistEvent> {
        let _ = self.actions.send(Action::Quit);
        let thread = self.thread;
        tokio::time::timeout(
            Duration::from_secs(3),
            tokio::task::spawn_blocking(move || thread.join().expect("controller thread ok")),
        )
        .await
        .expect("controller quit within timeout")
        .expect("join ok");
        let mut rest = Vec::new();
        let mut events = self.events;
        while let Ok(ev) = events.try_recv() {
            if let UiEvent::Playlist(p) = ev {
                rest.push(p);
            }
        }
        rest
    }
}

fn fixtures() -> Source {
    Source::Fixtures(Arc::new(Fixtures::load().expect("fixtures")))
}

#[tokio::test]
async fn a_failed_radio_tells_the_listener_and_keeps_the_queue() {
    let mut h = Harness::start("radio-failed", Source::Unreachable, None).await;
    h.catalog.replace_queue();
    let playing = h.catalog.play_id();
    h.actions
        .send(Action::Play {
            tracks: vec![track("old", "Now")],
            start: 0,
            radio: false,
        })
        .unwrap();
    h.actions
        .send(Action::radio(&h.catalog, TrackId("new".into())))
        .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(3), async {
        let mut current = None;
        loop {
            match h.events.recv().await.expect("events open") {
                UiEvent::Player(s) => current = s.current.map(|t| t.id.0),
                UiEvent::ToastError(message) => break (current, message),
                _ => {}
            }
        }
    })
    .await;
    let still_playing = h.catalog.play_id();
    h.quit().await;
    assert_eq!(
        still_playing, playing,
        "the playlist must keep receiving pages"
    );
    let (current, message) = result.expect("a failed radio must not fail silently");
    assert_eq!(current.as_deref(), Some("old"));
    assert!(message.contains("radio"), "{message}");
}

/// Files another program holds are told once, however many there are and whenever they're
/// loaded (the lyrics' choices come after the start).
#[cfg(windows)]
#[tokio::test]
async fn files_another_program_holds_are_told_once() {
    use std::os::windows::fs::OpenOptionsExt;

    let mut h = Harness::start("file-held", Source::Unreachable, None).await;
    for name in ["lyrics.json", "filters.json"] {
        let path = h._home.join(name);
        std::fs::create_dir_all(&*h._home).unwrap();
        let _held = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let read = move || featherplay_store::read_or_set_aside(&path, |_| Ok(()));
        assert_eq!(tokio::task::spawn_blocking(read).await.unwrap(), None);
    }
    let mut told = 0;
    let _ = tokio::time::timeout(Duration::from_millis(500), async {
        while let Some(event) = h.events.recv().await {
            if let UiEvent::FilesHeld(problem) = event {
                assert_eq!(problem, FileProblem::HeldFiles);
                told += 1;
            }
        }
    })
    .await;
    h.quit().await;
    assert_eq!(told, 1);
}

/// A damaged settings file is told with the place it's kept at, and the start writes nothing
/// over a good one that came back since the load.
#[tokio::test]
async fn damaged_settings_are_told_with_the_place_of_the_old_file() {
    let home = test_home("settings-damaged");
    let paths = paths(&home);
    std::fs::create_dir_all(&paths.config).unwrap();
    std::fs::write(paths.config.join("settings.toml"), "proxy = \"http").unwrap();
    let settings = Settings::load(&paths);
    let old = Settings::put_aside(&paths).unwrap();
    let good = "volume = 0.3\n";
    std::fs::write(paths.config.join("settings.toml"), good).unwrap();
    let mut h = Harness::start_in(home, settings, Source::Unreachable, None).await;
    let told = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(event) = h.events.recv().await {
            if let UiEvent::FilesHeld(problem) = event {
                return problem;
            }
        }
        panic!("the controller ended");
    })
    .await;
    let _ = h.actions.send(Action::Quit);
    let thread = h.thread;
    tokio::task::spawn_blocking(move || thread.join().unwrap())
        .await
        .unwrap();
    assert_eq!(told.expect("never told"), FileProblem::DamagedSettings(old));
    let kept = std::fs::read_to_string(paths.config.join("settings.toml")).unwrap();
    assert_eq!(kept, good);
}

#[tokio::test]
async fn starting_radio_retires_the_previous_playlists_stream() {
    let mut h = Harness::start("radio-start", fixtures(), None).await;
    h.catalog.replace_queue();
    let playing = h.catalog.play_id();
    let action = Action::radio(&h.catalog, TrackId("seed".into()));
    assert_eq!(h.catalog.play_id(), playing, "radio is still pending");
    h.actions.send(action).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(event) = h.events.recv().await {
            if matches!(event, UiEvent::Player(s) if s.radio && s.current.is_some()) {
                return h.catalog.play_id();
            }
        }
        panic!("events closed before radio started");
    })
    .await;
    h.quit().await;
    assert_ne!(result.expect("radio starts"), playing);
}

fn pending(id: u64, count: usize) -> PlaylistEvent {
    PlaylistEvent::PendingRemoval(Some(PendingRemovalState {
        id,
        playlist: PlaylistId("PLmine".into()),
        count,
        hold: Duration::from_secs(60),
    }))
}

fn finished(id: u64, items: Vec<PlaylistRemove>, error: Option<ApiError>) -> PlaylistEvent {
    let playlist = PlaylistId("PLmine".into());
    PlaylistEvent::RemovalFinished {
        id,
        playlist,
        items,
        error,
    }
}

#[tokio::test]
async fn undo_cancels_the_held_removal_and_its_rows_show_again() {
    let mut h = Harness::start("pt-undo", fixtures(), Some(Duration::from_secs(60))).await;
    let items = vec![item("e1", "b"), item("e2", "c")];
    h.remove(7, items.clone());
    assert_eq!(h.next_playlist_event().await, pending(7, 2));
    // Read again while it's held: the page shows the playlist without them.
    assert_eq!(h.read_shows(&["a", "b", "c", "d"]), ["a", "d"]);

    h.send(PlaylistAction::UndoRemoval(Some(8)));
    h.send(PlaylistAction::UndoRemoval(Some(7)));
    assert_eq!(
        h.next_playlist_event().await,
        PlaylistEvent::PendingRemoval(None)
    );
    let playlist = PlaylistId("PLmine".into());
    let undone = PlaylistEvent::RemovalUndone {
        id: 7,
        playlist,
        items,
    };
    assert_eq!(h.next_playlist_event().await, undone);
    assert_eq!(h.read_shows(&["a", "b", "c", "d"]), ["a", "b", "c", "d"]);

    // Quitting now sends nothing: Undo cancelled the held removal.
    let tail = h.quit().await;
    assert!(
        tail.is_empty(),
        "an undone removal went out on quit: {tail:?}"
    );
}

/// R1 is held, R2 sends it early, and R1's write is refused (signed out): the page puts R1's
/// rows back by entry while R2's stay out, and an Undo of R2 then restores the whole list.
#[tokio::test]
async fn a_refused_removal_sent_early_goes_back_in_place() {
    let guest = Source::SignedOut(YtMusic::guest().expect("guest"));
    let mut h = Harness::start("pt-refused", guest, Some(Duration::from_secs(60))).await;
    let mut rows = vec!["a", "b", "c", "d", "e"];
    let mut entries: Vec<Option<EntryId>> =
        (0..5).map(|i| Some(EntryId(format!("e{i}")))).collect();
    let id = |s: &&str| TrackId((*s).into());
    let mut added = Vec::new();

    let r1 = remove_rows(&mut rows, &mut entries, &mut added, &[1], id).expect("r1");
    h.remove(1, r1.items.clone());
    assert_eq!(h.next_playlist_event().await, pending(1, 1));
    let r2 = remove_rows(&mut rows, &mut entries, &mut added, &[1], id).expect("r2");
    assert_eq!(rows, ["a", "d", "e"]);
    h.remove(2, r2.items.clone());
    assert_eq!(h.next_playlist_event().await, pending(2, 1));
    let refused = finished(1, r1.items.clone(), Some(ApiError::SignInRequired));
    assert_eq!(h.next_playlist_event().await, refused);
    assert!(r1.put_back(&mut rows, &mut entries, &mut added));
    assert_eq!(rows, ["a", "b", "d", "e"]);
    assert_eq!(
        h.read_shows(&["a", "b", "c", "d", "e"]),
        ["a", "b", "d", "e"]
    );

    h.send(PlaylistAction::UndoRemoval(Some(2)));
    assert_eq!(
        h.next_playlist_event().await,
        PlaylistEvent::PendingRemoval(None)
    );
    assert!(matches!(
        h.next_playlist_event().await,
        PlaylistEvent::RemovalUndone { id: 2, .. }
    ));
    assert!(r2.put_back(&mut rows, &mut entries, &mut added));
    assert_eq!(rows, ["a", "b", "c", "d", "e"]);
    h.quit().await;
}

#[tokio::test]
async fn leaving_the_page_or_quitting_sends_the_held_removal() {
    let mut h = Harness::start("pt-flush", fixtures(), Some(Duration::from_secs(60))).await;
    h.remove(1, vec![item("e1", "b")]);
    assert_eq!(h.next_playlist_event().await, pending(1, 1));
    // Leaving another playlist leaves it held; leaving this one sends it.
    h.send(PlaylistAction::FlushRemoval(Some(PlaylistId(
        "PLother".into(),
    ))));
    h.send(PlaylistAction::FlushRemoval(Some(PlaylistId(
        "VLPLmine".into(),
    ))));
    assert_eq!(
        h.next_playlist_event().await,
        PlaylistEvent::PendingRemoval(None)
    );
    let done = finished(1, vec![item("e1", "b")], None);
    assert_eq!(h.next_playlist_event().await, done);
    // Done, a read that answered from before the write still leaves it out.
    assert_eq!(h.read_shows(&["a", "b", "c"]), ["a", "c"]);

    h.remove(2, vec![item("e2", "c")]);
    assert_eq!(h.next_playlist_event().await, pending(2, 1));
    let tail = h.quit().await;
    let quit = finished(2, vec![item("e2", "c")], None);
    assert_eq!(tail, [PlaylistEvent::PendingRemoval(None), quit]);
}

#[tokio::test]
async fn the_hold_ends_on_its_own_or_when_another_removal_starts() {
    let mut h = Harness::start("pt-timer", fixtures(), Some(Duration::from_millis(60))).await;
    h.remove(1, vec![item("e1", "v1")]);
    assert!(matches!(
        h.next_playlist_event().await,
        PlaylistEvent::PendingRemoval(Some(s)) if s.id == 1
    ));
    assert_eq!(
        h.next_playlist_event().await,
        PlaylistEvent::PendingRemoval(None)
    );
    assert_eq!(
        h.next_playlist_event().await,
        finished(1, vec![item("e1", "v1")], None)
    );

    // A second removal while one is held sends the first at once.
    h.remove(2, vec![item("e2", "v2")]);
    h.remove(3, vec![item("e3", "v3")]);
    let (mut pending_3, mut finished_2, mut finished_3) = (false, false, false);
    while !(pending_3 && finished_2 && finished_3) {
        match h.next_playlist_event().await {
            PlaylistEvent::PendingRemoval(Some(s)) => pending_3 |= s.id == 3,
            PlaylistEvent::RemovalFinished {
                id, error: None, ..
            } => {
                finished_2 |= id == 2;
                finished_3 |= id == 3;
            }
            PlaylistEvent::PendingRemoval(None) => {}
            other => panic!("unexpected event: {other:?}"),
        }
    }
    h.quit().await;
}

#[tokio::test]
async fn save_queue_names_it_from_playing_from_and_skips_an_empty_queue() {
    let mut h = Harness::start("pt-save-queue", fixtures(), None).await;
    // The first state the window gets: nothing queued, so Save is off.
    let first = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let UiEvent::Player(state) = h.events.recv().await.expect("events open") {
                return state;
            }
        }
    })
    .await
    .expect("a player state");
    assert!(!first.queue_savable());
    // And an empty queue sends nothing: the first QueueSaved below is the played one's.
    h.send(PlaylistAction::SaveQueueAsPlaylist {
        title: None,
        privacy: PlaylistPrivacy::Private,
    });

    // From "Now" in three songs: the queue to save is "Now" and "Next".
    h.actions
        .send(Action::Queue(QueueAction::PlayFrom {
            tracks: vec![track("t0", "Past"), track("t1", "Now"), track("t2", "Next")],
            start: 1,
            radio: false,
            from: PlayingFrom::named("Late night drive"),
        }))
        .unwrap();
    for (title, privacy, named) in [
        (Some("   "), PlaylistPrivacy::Private, "Late night drive"),
        (Some("Road trip"), PlaylistPrivacy::Unlisted, "Road trip"),
    ] {
        let title = title.map(str::to_string);
        h.send(PlaylistAction::SaveQueueAsPlaylist { title, privacy });
        match h.next_playlist_event().await {
            PlaylistEvent::QueueSaved {
                title,
                tracks,
                result: Ok(_),
            } => {
                assert_eq!(title, named);
                assert_eq!(tracks, ["t1", "t2"].map(|id| TrackId(id.into())));
            }
            other => panic!("expected the queue saved as {named:?}, got {other:?}"),
        }
    }
    h.quit().await;
}
