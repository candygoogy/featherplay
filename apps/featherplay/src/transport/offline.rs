//! Probe builds only. The demo catalog supplies track metadata and a local
//! AAC file exercises the normal decoder with the controller's null output.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{AccountAction, Change, ResolveFuture, TestResolver};
use featherplay_controller::fixtures::{FixtureSet, Fixtures};
use featherplay_core::model::TrackId;
use featherplay_streams::{ResolvedStream, Via};
use tempfile::TempDir;

use super::{Action, Controller, Paths, Settings, UiEvent, UiLink, unbounded_channel};

struct Tone(ResolvedStream);

impl TestResolver for Tone {
    fn resolve(&self, _: &TrackId) -> ResolveFuture<'_> {
        Box::pin(std::future::ready(Ok(self.0.clone())))
    }

    fn refused(&self, _: &TrackId, _: &str, _: u64) {}

    fn usable(&self, url: &str) -> bool {
        url == self.0.url
    }

    fn health_epoch(&self) -> u64 {
        0
    }
}

fn scratch() -> Result<TempDir, String> {
    let home = std::env::var_os("FEATHERPLAY_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("Set FEATHERPLAY_HOME to an absolute, isolated probe directory")?;
    let url = reqwest::Url::from_file_path(&home).map_err(|_| "Invalid probe directory")?;
    if url.has_host() {
        return Err("The probe directory must be local".into());
    }
    std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    TempDir::new_in(home).map_err(|e| e.to_string())
}

fn tone(dir: &TempDir) -> Result<Tone, String> {
    const AAC: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/audio/tests/fixtures/tone-10s.m4a"
    ));
    let path = dir.path().join("tone-10s.m4a");
    std::fs::write(&path, AAC).map_err(|e| e.to_string())?;
    let url = reqwest::Url::from_file_path(path).map_err(|_| "Invalid fixture path")?;
    Ok(Tone(ResolvedStream {
        hls: None,
        url: url.to_string(),
        mime: "audio/mp4".into(),
        content_length: Some(AAC.len() as u64),
        duration: Some(Duration::from_secs(10)),
        itag: 140,
        bitrate_kbps: 128,
        expires_at: SystemTime::now() + Duration::from_secs(3600),
        available_at: None,
        video_title: None,
        first_tag: None,
        loudness_db: None,
        via: Via::Fixture,
    }))
}

// A temporary home still shares the OS credential store. Only forward local
// controls, even if a new window binding starts emitting account actions.
fn local(action: &mut Action) -> bool {
    match action {
        Action::Account(AccountAction::ApplySettings(edit)) => {
            // The probe can show every preference, but its controller
            // must never start a service or read the desktop keyring.
            edit.restrict_to_playback();
            true
        }
        Action::Account(AccountAction::Set(change)) => matches!(
            change,
            Change::Autoplay(_)
                | Change::SkipExplicit(_)
                | Change::SkipDisliked(_)
                | Change::SkipSilence(_)
                | Change::MatchVolumes(_)
                | Change::Equalizer(..)
                | Change::Loudness(_)
                | Change::Mono(_)
                | Change::Balance(_)
                | Change::Crossfade(_)
                | Change::FadeOnSkip(_)
                | Change::PlaybackSpeed(_)
                | Change::PitchFollowsSpeed(_)
                | Change::StreamingQuality(_)
                | Change::SleepTimer(_)
                | Change::SleepFade(_)
        ),
        Action::Account(_)
        | Action::DiscordLyric(_)
        | Action::Speakers(_)
        | Action::PastListens(_)
        | Action::Together(_)
        | Action::Listen(_)
        | Action::ListenedEnough
        | Action::Reconnect => false,
        Action::ClearStats
        | Action::Toggle
        | Action::Next
        | Action::Previous
        | Action::Play { .. }
        | Action::Radio { .. }
        | Action::SeekTo(_)
        | Action::SetVolume { .. }
        | Action::PreviewSpeed(..)
        | Action::Rate(..)
        | Action::RateFrom(..)
        | Action::EpisodeCards(..)
        | Action::ShowSpeed(..)
        | Action::MarkEpisode(..)
        | Action::UndoEpisode(..)
        | Action::RateAlbum(..)
        | Action::BackTo { .. }
        | Action::AlbumFound(..)
        | Action::PlaylistChanged(..)
        | Action::BlockArtist(..)
        | Action::PlayNext(_)
        | Action::AddToQueue(_)
        | Action::AddToPlaylist { .. }
        | Action::SetShuffle(_)
        | Action::SetRepeat(_)
        | Action::Queue(_)
        | Action::QueueFrom(..)
        | Action::ShowPage { .. }
        | Action::Prefetch { .. }
        | Action::WakeOutput
        | Action::Prepare(_)
        | Action::Sleep(_)
        | Action::SleepChapter(..)
        | Action::Playlist(_)
        | Action::PlaylistFrom(..)
        | Action::Headphones(_)
        | Action::HeadphoneCatalogue(_)
        | Action::TrimMemory
        | Action::Quit => true,
    }
}

pub(super) fn settings() -> Settings {
    Settings {
        autoplay: false,
        scrobbling: false,
        notifications: false,
        discord: false,
        sponsorblock: false,
        local_api: false,
        amuse: false,
        play_history: false,
        keep_listening_stats: false,
        prefer_song_versions: false,
        lyrics_lrclib: false,
        check_for_updates: false,
        install_updates: false,
        find_speakers: false,
        ..Settings::default()
    }
}

pub(super) fn prepare(
    mut link: UiLink,
    set: FixtureSet,
    settings: Settings,
) -> Result<(impl Future<Output = Result<Controller, String>>, TempDir), String> {
    let dir = scratch()?;
    let paths = Paths {
        config: dir.path().join("config"),
        cache: dir.path().join("cache"),
        state: dir.path().join("state"),
    };
    let resolver = Arc::new(tone(&dir)?);
    let fixtures = Fixtures::load_set(set)?;
    link.catalog.set(Source::Fixtures(Arc::new(fixtures)));
    (link.events)(UiEvent::Account { signed_in: true });

    let (forward, filtered) = unbounded_channel();
    let mut input = std::mem::replace(&mut link.actions, filtered);
    // The test controller starts muted. Exercise volume changes in both directions.
    let _ = forward.send(Action::SetVolume {
        value: settings.volume,
        save: true,
        asked: 0,
    });
    link.catalog.runtime().spawn(async move {
        while let Some(mut action) = input.recv().await {
            if local(&mut action) && forward.send(action).is_err() {
                break;
            }
        }
    });
    Ok((
        Controller::start_with_test_resolver(paths, link, settings, resolver),
        dir,
    ))
}

#[test]
fn offline_actions_cannot_touch_shared_credentials_or_enable_services() {
    for mut action in [
        Action::Account(AccountAction::SignOut { clear: false }),
        Action::Account(AccountAction::LastfmStatus),
        Action::Account(AccountAction::Set(Change::Proxy(String::new()))),
        Action::Account(AccountAction::Set(Change::LocalApi(true))),
        Action::Reconnect,
        Action::PastListens(true),
    ] {
        assert!(!local(&mut action));
    }
    assert!(local(&mut Action::Toggle));
    assert!(local(&mut Action::Quit));
    assert!(!local(&mut Action::DiscordLyric(None)));

    let mut here = Settings::default();
    let requested = Settings {
        discord: true,
        lastfm_enabled: true,
        listenbrainz_enabled: true,
        mono: true,
        ..here.clone()
    };
    let edit = featherplay_store::portable::Edit::between(&here, &requested).unwrap();
    let mut action = Action::Account(AccountAction::ApplySettings(Box::new(edit)));
    assert!(local(&mut action));
    let Action::Account(AccountAction::ApplySettings(edit)) = action else {
        unreachable!()
    };
    edit.apply(&mut here);
    assert_eq!(
        here,
        Settings {
            mono: true,
            ..Settings::default()
        }
    );
}

#[test]
fn demo_playback_and_desktop_commands_wake_the_window() {
    use std::{sync::mpsc, time::Instant};

    use super::{Transport, UiCommand};

    let (wake, wakes) = mpsc::channel();
    let transport = Transport::offline(
        Arc::new(move || {
            let _ = wake.send(());
        }),
        FixtureSet::Demo,
    )
    .unwrap()
    .transport;
    let Source::Fixtures(fixtures) = transport.catalog.source() else {
        panic!("probe must start on demo fixtures");
    };
    assert!(fixtures.is_demo());
    let tracks = fixtures.radio().unwrap();
    let expected = tracks[0].id.clone();
    transport.commands.send(UiCommand::Show).unwrap();
    transport
        .actions
        .send(Action::Play {
            tracks,
            start: 0,
            radio: false,
        })
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let (mut shown, mut playing) = (false, false);
    while !shown || !playing {
        wakes
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        match transport.events.try_recv().unwrap() {
            UiEvent::ShowWindow => shown = true,
            UiEvent::Player(state) if state.audible => {
                let track = state.current.unwrap();
                assert_eq!(track.id, expected);
                assert_eq!(track.duration, Some(Duration::from_secs(10)));
                playing = true;
            }
            UiEvent::ToastError(message) => panic!("{message}"),
            _ => {}
        }
    }
    transport.stop().unwrap();
    transport.stop().unwrap();
    transport.events.try_iter().for_each(drop);
    assert_eq!(
        transport.events.try_recv().unwrap_err(),
        mpsc::TryRecvError::Disconnected
    );
}

/// A desktop's Quit takes the way of Ctrl+C: the window's last change still arrives.
#[test]
fn a_quit_from_elsewhere_asks_the_window_first() {
    use super::{Transport, UiCommand};

    let transport = Transport::offline(Arc::new(|| {}), FixtureSet::Demo)
        .unwrap()
        .transport;
    let next = || {
        let wait = Duration::from_secs(10);
        transport.events.recv_timeout(wait).unwrap()
    };
    transport.commands.send(UiCommand::Quit).unwrap();
    while !matches!(next(), UiEvent::Quit) {}
    let (value, save, asked) = (0.37, true, 7);
    let volume = Action::SetVolume { value, save, asked };
    transport.actions.send(volume).unwrap();
    while !matches!(next(), UiEvent::Player(p) if p.volume_asked == asked) {}
    transport.stop().unwrap();
}
