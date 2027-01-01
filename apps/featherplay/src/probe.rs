//! An explicitly separate binary configuration. No native startup, instance
//! forwarding, user account, online provider, device output or inspection socket.
use std::time::{Duration, Instant};

use crate::{Page, State, browse, home, lyrics, mini, quick, shell, state, transport::Transport};
use featherplay_controller::{catalog::Source, controller::Action, fixtures::FixtureSet};
use featherplay_store::ThemeMode;
use featherplay_ytm::HomeItem;
use rune::{Color, Cx, El, col, el, row, tooling};

mod film;
pub(crate) mod gallery;

#[derive(Clone, Copy)]
pub(crate) enum Preview {
    Mini,
    Strip,
    QuickSearch,
}

/// What is left free around a window on the desk.
const DESK: f32 = 24.;

/// The small windows on a desk of their own. With `State::desk` there is a
/// picture under them, as the desktop's material would show it.
fn desk(s: &State, [left, top]: [f32; 2], window: El) -> El {
    let window = el().absolute(left, top).child(window);
    if !s.desk {
        let grey = Color::srgb(0x5b6470);
        return el().w_full().h_full().fill(grey).child(window);
    }
    let colours = [0x2d6cdf, 0xe9d8a6, 0xb5305c, 0x0b1f2a].map(Color::srgb);
    let bands = colours.map(|colour| el().h_full().grow(1.).fill(colour));
    el().w_full()
        .h_full()
        .child(row().absolute(0., 0.).w_full().h_full().children(bands))
        .child(window)
}

/// Videos that aren't music, in the order they were liked. All of them are made up.
pub(crate) fn videos(
    of: &featherplay_controller::fixtures::Fixtures,
    n: usize,
) -> Vec<featherplay_core::model::Track> {
    use featherplay_core::model::{ArtistRef, TrackId, VideoType};
    const SOME: [(&str, &str, u64); 10] = [
        (
            "Bread for beginners, one loaf from start to finish",
            "The Slow Oven",
            1122,
        ),
        (
            "Winter ferry to the outer islands",
            "North Line Journeys",
            3742,
        ),
        (
            "A small harbour in the rain, two hours",
            "Quiet Places",
            7204,
        ),
        ("How a church organ is tuned", "Pipes and Bellows", 866),
        ("Folding a paper crane", "Paper by Hand", 341),
        ("Night bus, front window", "North Line Journeys", 2915),
        (
            "Repairing a cassette deck that eats tapes",
            "Bench and Solder",
            1508,
        ),
        ("Lemon tart without a mixer", "The Slow Oven", 734),
        (
            "Walking the old road at dawn, with a very long name that goes on and on",
            "The Society for Early Walks and Other Quiet Undertakings",
            4210,
        ),
        ("Planting garlic before the frost", "A Garden Up North", 655),
    ];
    let songs = of.liked_songs().unwrap_or_default();
    let named = SOME.into_iter().cycle().take(n).enumerate();
    let videos = named.zip(songs.iter().cycle());
    let video = |((i, (title, by, secs)), song): ((usize, _), &featherplay_core::model::Track)| {
        let mut video = song.clone();
        video.id = TrackId(format!("liked-video-{i}"));
        video.title = str::to_owned(title);
        video.artists = vec![ArtistRef {
            id: None,
            name: str::to_owned(by),
        }];
        video.album = None;
        video.library = None;
        video.counterpart = None;
        video.video_type = VideoType::UserVideo;
        video.duration = Some(Duration::from_secs(secs));
        video.like = featherplay_core::model::LikeStatus::Like;
        video
    };
    videos.map(video).collect()
}

/// The desktop lyrics grow from the foot of the screen.
fn foot(window: El) -> El {
    let grey = Color::srgb(0x5b6470);
    let desk = col().w_full().h_full().fill(grey).pb(32.);
    desk.items_center().justify_end().child(window)
}

pub(crate) fn surface(s: &State, cx: &mut Cx<State>, width: f32) -> Option<El> {
    if let Some(g) = &s.gallery {
        return Some(gallery::view(s, g, cx));
    }
    let zoom = crate::appearance::zoom(s);
    let old = s.drawn.replace(Some(zoom)).unwrap_or(1.);
    let inside = match s.preview? {
        Preview::Mini => {
            let (wide, high) = mini::size(s);
            // Still in the points of the last view.
            let (w, h) = cx.window_size();
            let room = (w * old, h * old);
            let zoom = mini::fits(room, zoom, (wide, high));
            cx.zoom(zoom);
            s.drawn.set(Some(zoom));
            // Its foot stays where it is while the words open over it.
            let left = (room.0 / zoom - wide) * 0.5;
            let top = room.1 / zoom - high;
            let place = [left.min(DESK), (top - DESK).max(top * 0.5)];
            desk(s, place, mini::view(s))
        }
        Preview::Strip => foot(lyrics::desktop(s, cx.window_size().0)),
        Preview::QuickSearch => {
            let [w, h] = [width, cx.window_size().1].map(|v| v - 2. * DESK);
            desk(s, [DESK; 2], quick::preview(s, (w, h)))
        }
    };
    Some(
        col()
            .w_full()
            .h_full()
            .fill(s.theme.bg)
            .center()
            .child(inside),
    )
}

pub(super) fn wait(
    s: &mut State,
    ready: impl Fn(&State) -> Result<bool, String>,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        s.drain();
        if s.quit {
            return Err("The offline controller stopped".into());
        }
        if ready(s)? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!("Timed out preparing {:?}", s.page));
        }
        std::thread::park_timeout(Duration::from_millis(2));
    }
}

pub(super) fn start(page: &str, dark: bool) -> Result<State, String> {
    let still = page.strip_prefix("still-");
    let page = still.unwrap_or(page);
    let (wake, slot) = state::bridge();
    // The recorded pages have the covers of the design home.
    let listening = page.strip_prefix("listening-");
    let panel = listening.filter(|p| matches!(*p, "speed" | "sleep"));
    let page = if panel.is_some() {
        "episode"
    } else {
        listening.unwrap_or(page)
    };
    let (page, set) = match page.strip_prefix("recorded-") {
        Some(page) => (page, FixtureSet::Recorded),
        None => (page, FixtureSet::Demo),
    };
    let window = Transport::offline(wake, set)?;
    let Source::Fixtures(fixtures) = window.transport.catalog.source() else {
        return Err("No offline catalog".into());
    };
    let mut s = State::new(window, slot);
    s.settings.theme = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    s.settings.lyrics = true;
    s.update_theme();
    // The test resolver starts muted, then offline::prepare restores the
    // slider. Wait for that second snapshot before installing frozen playback.
    let volume = s.settings.volume;
    wait(&mut s, |s| {
        Ok(s.signed_in && s.player.as_ref().is_some_and(|p| p.volume == volume))
    })?;
    s.settings.keep_listening_stats = true;
    if listening.is_some() && page == "home" {
        let id = featherplay_core::model::PlaylistId("MPSPPLSoundings".into());
        let tracks = fixtures.playlist(&id).map_err(|e| e.to_string())?.tracks;
        let entries = tracks
            .iter()
            .take(4)
            .enumerate()
            .map(|(i, t)| {
                serde_json::json!({
                    "owner":"","id":t.id,"position_ms":900_000+i*122_000,"card":t
                })
            })
            .collect::<Vec<_>>();
        let marks: featherplay_core::player::EpisodeMarks =
            serde_json::from_value(entries.into()).map_err(|e| e.to_string())?;
        s.browse.episodes = marks.progress("");
        crate::home::listening(&mut s);
    }
    if still.is_some() {
        // Freeze the same display state used by the reference snapshots.
        // Keep real controller playback for gesture and timing tests.
        use featherplay_controller::controller::{PlayerState, QueueInfo, UiEvent, playing_from};
        let radio = fixtures.radio_page().map_err(|e| e.to_string())?;
        let tracks = if listening.is_some() {
            let id = featherplay_core::model::PlaylistId("MPSPPLSoundings".into());
            let mut tracks = fixtures.playlist(&id).map_err(|e| e.to_string())?.tracks;
            if panel.is_none() {
                tracks[0].duration = Some(Duration::from_secs(7000));
            }
            tracks
        } else {
            radio.tracks
        };
        let (track, upcoming) = tracks.split_first().ok_or("Empty offline radio")?;
        let position = Duration::from_secs(if panel.is_some() {
            825
        } else if listening.is_some() {
            4472
        } else {
            161
        });
        s.event(UiEvent::Player(Box::new(PlayerState {
            format: None,
            current: Some(track.clone()),
            upcoming: upcoming.to_vec().into(),
            playing: page != "queue",
            audible: false,
            loading: false,
            position: track
                .duration
                .filter(|&d| d < position)
                .map_or(position, |d| d / 3),
            shuffle: false,
            repeat: Default::default(),
            radio: listening.is_none(),
            volume: 0.7,
            volume_asked: 0,
            queue: QueueInfo {
                current: listening.map(|_| featherplay_core::queue::EntryId(1)),
                tuning: if listening.is_some() {
                    None
                } else {
                    radio.tuning
                },
                playing_from: playing_from(&tracks, 0, listening.is_none()),
                ..Default::default()
            },
            speed: 1.,
            crossfade: None,
        })));
    } else if matches!(
        page,
        "now-playing"
            | "now-playing-lyrics"
            | "now-playing-lyrics-full"
            | "lyrics"
            | "mini-player"
            | "desktop-lyrics"
            | "queue"
            | "comments"
            | "long-comments"
            | "comments-no-channel"
    ) {
        let tracks = fixtures.radio().map_err(|e| e.to_string())?;
        if !s.play_tracks(tracks, 0, s.source()) {
            return Err("Offline queue rejected".into());
        }
        wait(&mut s, |s| Ok(s.player.as_ref().is_some_and(|p| p.audible)))?;
        s.send(Action::Toggle);
        wait(&mut s, |s| {
            Ok(s.player.as_ref().is_some_and(|p| !p.playing))
        })?;
        s.seek(3200);
    }
    match page {
        "home" | "home-returning" => {
            wait(&mut s, home::perf_ready)?;
            if page == "home-returning" {
                home::preview_returning(&mut s)?;
            }
        }
        "home-overflow" => {
            wait(&mut s, home::perf_ready)?;
            // Playlists alone fit in the wide shortcut grid.
            let albums = fixtures
                .library_albums()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(HomeItem::Album)
                .collect::<Vec<_>>();
            home::library(&mut s.home, &albums, featherplay_store::LibraryList::Albums);
            home::preview_returning(&mut s)?;
        }
        "queue" | "comments" | "long-comments" | "comments-no-channel" => {
            s.settings.queue_open = true;
            s.queue_layout(true);
            s.toggle_queue();
            if page != "queue" {
                crate::queue::comments::preview(&mut s);
                wait(&mut s, |s| Ok(crate::queue::comments::ready(s)))?;
                if page == "long-comments" {
                    crate::queue::comments::long::fill(&mut s, 12);
                }
                if page == "comments-no-channel" {
                    crate::queue::comments::without_channel(&mut s);
                }
            }
            wait(&mut s, home::perf_ready)?;
            home::preview_returning(&mut s)?;
        }
        "now-playing" => s.navigate(Page::NowPlaying),
        // The lyrics beside the song, where others can be chosen.
        "now-playing-lyrics" => {
            s.settings.lyrics_lrclib = true;
            s.navigate(Page::NowPlaying);
            crate::queue::preview_lyrics(&mut s);
        }
        "lyrics" | "now-playing-lyrics-full" => {
            s.navigate(Page::Lyrics);
            if page != "lyrics" {
                lyrics::preview_immersive(&mut s);
            }
        }
        "playlist" | "long-playlist" => {
            let list = fixtures
                .library_playlists()
                .map_err(|e| e.to_string())?
                .into_iter()
                .next()
                .ok_or("Missing offline playlist")?;
            browse::open_place(
                &mut s,
                featherplay_controller::place::Place::Playlist(list.id),
            );
            if page == "long-playlist" {
                wait(&mut s, browse::perf_ready)?;
                browse::repeat_fixture(&mut s)?;
            }
        }
        "library" | "folders" => s.navigate(Page::Library),
        "settings-discord-lyrics" => {
            crate::preferences::preview_discord(&mut s);
            s.settings.lyrics = true;
            s.settings.discord_options.live_lyrics = true;
            s.settings.discord_options.lyric_status = true;
            s.navigate(Page::Settings);
        }
        "settings" | "settings-discord" => {
            if page == "settings-discord" {
                crate::preferences::preview_discord(&mut s);
            }
            s.navigate(Page::Settings);
        }
        "account" => s.navigate(Page::Account),
        "room" => s.navigate(Page::Room),
        "history" => s.navigate(Page::History),
        "explore" => s.navigate(Page::Explore),
        "stats" => {
            s.settings.keep_listening_stats = true;
            s.navigate(Page::Stats);
        }
        "album" => s.open_item(HomeItem::Album(
            fixtures
                .library_albums()
                .map_err(|e| e.to_string())?
                .into_iter()
                .next()
                .ok_or("Missing album")?,
        )),
        "artist" => s.open_item(HomeItem::Artist(
            fixtures
                .library_artists()
                .map_err(|e| e.to_string())?
                .into_iter()
                .next()
                .ok_or("Missing artist")?,
        )),
        "podcast" => {
            let marks: featherplay_core::player::EpisodeMarks = serde_json::from_str(
                r#"[
                {"owner":"","id":"soundings00","position_ms":900000},
                {"owner":"","id":"soundings01","position_ms":0,"played":true}
            ]"#,
            )
            .map_err(|e| e.to_string())?;
            s.browse.episodes = marks.progress("");
            browse::open_place(
                &mut s,
                featherplay_controller::place::Place::Playlist(
                    featherplay_core::model::PlaylistId("MPSPPLSoundings".into()),
                ),
            );
        }
        "episode" => browse::open_episode(
            &mut s,
            featherplay_core::model::TrackId("soundings00".into()),
        ),
        "search-podcasts" => browse::search_filtered(
            &mut s,
            "soundings".into(),
            featherplay_ytm::SearchFilter::Podcasts,
        ),
        "search-episodes" => browse::search_filtered(
            &mut s,
            "soundings".into(),
            featherplay_ytm::SearchFilter::Episodes,
        ),
        "search" => {
            browse::search(&mut s, "music".into());
        }
        "video-search" => {
            browse::search_filtered(
                &mut s,
                "pottery".into(),
                featherplay_ytm::SearchFilter::Videos,
            );
        }
        "mini-player" | "large-mini-player" => {
            s.settings.mini_large = page == "large-mini-player";
            mini::toggle(&mut s);
            s.preview = Some(Preview::Mini);
        }
        "quick-search" => {
            s.preview = Some(Preview::QuickSearch);
            quick::start_preview(&mut s);
        }
        "desktop-lyrics" => {
            s.preview = Some(Preview::Strip);
            s.settings.desktop_lyrics.on = true;
            lyrics::sync(&mut s);
        }
        "gallery" => s.gallery = Some(Box::new(gallery::Gallery::new(None)?)),
        page if page.starts_with("settings/") => {
            s.navigate(Page::Settings);
            let section = page.trim_start_matches("settings/");
            if !crate::preferences::preview_section(&mut s, section) {
                return Err("Unknown section".into());
            }
        }
        _ => match page.strip_prefix("gallery/") {
            Some(name) => s.gallery = Some(Box::new(gallery::Gallery::new(Some(name))?)),
            None => return Err("Unknown preview page".into()),
        },
    }
    if matches!(s.page, Page::Library | Page::List | Page::Search) {
        wait(&mut s, browse::perf_ready)?;
    }
    if page == "folders" {
        browse::preview_folders(&mut s)?;
    }
    wait(&mut s, |s| Ok(lyrics::ready(s)))?;
    if let Some(panel) = panel {
        s.settings.sleep_timer = true;
        s.browse.episodes = featherplay_core::player::EpisodeMarks::default().progress("");
        crate::controls::listening_panel(&mut s, panel == "speed");
    }
    Ok(s)
}

fn parse(
    argv: impl IntoIterator<Item = String>,
) -> Result<(String, bool, bool, Vec<String>), String> {
    let mut tokens = argv.into_iter();
    let mut seen = std::collections::HashSet::new();
    let mut page = "home".to_owned();
    let mut dark = true;
    let mut args = Vec::new();
    while let Some(flag) = tokens.next() {
        if !seen.insert(flag.clone()) {
            return Err(format!("Repeated option {flag}"));
        }
        match flag.as_str() {
            "--reference" => continue,
            "--settle" | "--realtime" => {
                args.push(flag);
                continue;
            }
            "--snap" | "--tree" | "--trace" | "--script" | "--size" | "--scale" | "--at"
            | "--frames" | "--page" | "--theme" => {}
            _ => return Err(format!("Unsupported headless option {flag}")),
        }
        let value = tokens
            .next()
            .filter(|v| !v.is_empty() && !v.starts_with('-'))
            .ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--page" => page = value,
            "--theme" => {
                dark = match value.as_str() {
                    "light" => false,
                    "dark" => true,
                    _ => return Err("Expected light or dark".into()),
                }
            }
            _ => args.extend([flag, value]),
        }
    }
    if !seen.contains("--scale") {
        args.extend(["--scale".to_owned(), "1".to_owned()]);
    }
    Ok((page, dark, seen.contains("--reference"), args))
}

pub(crate) fn run() -> Result<(), String> {
    let argv = std::env::args_os()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| "Invalid Unicode argument"))
        .collect::<Result<Vec<_>, _>>()?;
    if let [flag, folder, names @ ..] = argv.as_slice()
        && flag == "--gallery"
    {
        return gallery::pictures(folder.as_ref(), names);
    }
    if let [flag, file, script] = argv.as_slice()
        && flag == "--film"
    {
        // An unoptimised build needs more stack than the main thread has.
        let film = || film::film(file.as_ref(), script);
        return std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, film)
                .map_err(|e| e.to_string())?
                .join()
                .unwrap_or_else(|_| Err("The film panicked".into()))
        });
    }
    let (page, dark, reference, args) = parse(argv)?;
    let (args, extra) = tooling::try_parse_from(args).map_err(|e| e.message())?;
    if !extra.is_empty()
        || !args.headless()
        || (args.snap.is_none() && args.tree.is_none() && args.trace.is_none())
    {
        return Err("Specify --snap FILE.png, --tree FILE.json or --trace FILE.jsonl".into());
    }
    let _scope = tooling::HeadlessScopeGuard::enter();
    if let Some(name) = page.strip_prefix("words-") {
        let (w, h) = args.size.unwrap_or((1100., 760.));
        let state = lyrics::page::preview::state(name, dark, [w, h])?;
        return tooling::try_headless(lyrics::page::preview::app(state), args)
            .map_err(|e| e.message());
    }
    let app = ready(&page, dark, reference, &args)?;
    tooling::try_headless(app, args).map_err(|e| e.message())
}

/// Apart from `run`, so that a debug build has its copies of the state off the
/// stack again before anything is drawn.
#[inline(never)]
fn ready(
    page: &str,
    dark: bool,
    reference: bool,
    args: &tooling::Args,
) -> Result<rune::App<State>, String> {
    let mut state = start(page, dark)?;
    if reference {
        // Archived snapshots were still frames on an opaque CPU surface.
        // Keep this separate from the playback fixture so interaction tests
        // on the same song continue to exercise motion and glass.
        state.settings.reduce_motion = featherplay_store::ReduceMotion::On;
        state.settings.frosted_glass = false;
    }
    let mut app = shell::app(state);
    if args.settle {
        // Rune settles animation time. Our fixture decoders run on worker
        // threads, so also wait for the art the real viewport has mounted.
        // Leave the wake slot free for the actual capture runtime.
        app.spec.setup = None;
        let size = args.size.unwrap_or(app.spec.size);
        let mut rt = settling(app, size, rune::Env::new(dark, args.scale.unwrap_or(1.)));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let before = rt.stats.commits;
            rt.frame(1. / 60.);
            if crate::art::perf_ready(&rt.state) && rt.stats.commits == before {
                break;
            }
            if Instant::now() >= deadline {
                return Err("Offline artwork did not settle".into());
            }
            std::thread::park_timeout(Duration::from_millis(2));
        }
        app = shell::app(rt.state);
    }
    Ok(app)
}

/// The runtime that settles the page lives on the heap: it holds the whole state.
#[inline(never)]
fn settling(app: rune::App<State>, size: (f32, f32), env: rune::Env) -> Box<rune::Runtime<State>> {
    Box::new(app.headless_runtime(size, env))
}

#[cfg(test)]
pub(crate) fn mount(state: State, size: (f32, f32)) -> rune::Runtime<State> {
    let mut rt = shell::app(state).headless_runtime(size, rune::Env::new(true, 1.));
    rt.frame(0.);
    rt
}

#[cfg(test)]
pub(crate) fn reduced(state: State, size: (f32, f32)) -> rune::Runtime<State> {
    let mut rt = shell::app(state).headless_runtime(size, rune::Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    rt
}

/// Rune reports the shortcut modifier together with the physical key.
#[cfg(test)]
pub(crate) const PRIMARY: rune::Mods = rune::Mods {
    ctrl: !cfg!(target_os = "macos"),
    logo: cfg!(target_os = "macos"),
    ..rune::Mods::CMD
};

/// Queue a complete keystroke. The caller chooses when the next frame runs.
#[cfg(test)]
pub(crate) fn tap(rt: &mut rune::Runtime<State>, key: impl Into<rune::KeyEvent>) {
    let event = key.into();
    rt.key(event.clone());
    rt.key_up(event);
}

#[cfg(test)]
pub(crate) fn press(rt: &mut rune::Runtime<State>, key: impl Into<rune::KeyEvent>) {
    tap(rt, key);
    rt.frame(0.);
}

/// A menu can catch the focus if a row goes away, but is never a row itself.
#[cfg(test)]
#[track_caller]
pub(crate) fn menu_wraps(rt: &mut rune::Runtime<State>, first: &str, last: &str) {
    use rune::Key;
    for (key, row) in [
        (Key::End, last),
        (Key::Down, first),
        (Key::Up, last),
        (Key::Home, first),
        (Key::Tab, first),
    ] {
        press(rt, key.clone());
        assert_eq!(rt.presented_focus_key(), Some(row), "after {key:?}");
    }
}

/// Whether something is on its way. No commit says so.
#[cfg(test)]
pub(crate) fn travels(s: &State) -> bool {
    s.scene.moving() || s.sidebar.moving()
}

#[cfg(test)]
mod arrivals;
#[cfg(test)]
mod behind;
#[cfg(test)]
pub(crate) mod ceilings;
#[cfg(test)]
pub(crate) mod glass;
#[cfg(test)]
mod glide;
#[cfg(test)]
mod in_place;
#[cfg(test)]
mod input_regressions;
#[cfg(test)]
mod interactions;
#[cfg(test)]
pub(crate) mod journeys;
#[cfg(test)]
mod long_list;
#[cfg(test)]
mod long_pages;
#[cfg(test)]
mod long_text;
#[cfg(test)]
mod motion;
#[cfg(test)]
mod presses;
#[cfg(test)]
mod radio_art;
#[cfg(test)]
mod switches;

#[test]
fn desktop_flags_never_reach_the_offline_runtime() {
    for input in [
        "--native",
        "--script --native",
        "--tree out --account",
        "--snap out --inspect",
        "--theme dark --theme light",
    ] {
        assert!(
            parse(input.split_whitespace().map(str::to_owned)).is_err(),
            "{input}"
        );
    }
}
