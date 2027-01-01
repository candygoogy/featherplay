//! Pictures of one page while it is used, drawn offscreen by a real GPU:
//! `--film FILE.png "still-mini-player 440x260 1.5 light glass; hover mini-play; shot 0 6 12"`.
//! Each `shot` is a frame in the row, and `row` starts the next one.

use std::path::Path;
use std::sync::{Arc, Mutex};

use featherplay_controller::controller::{
    Action, FileProblem, PlayerState, QueueAction, TogetherPhase, UiEvent,
};
use featherplay_core::model::PlaylistId;
use featherplay_store::LibraryList;
use featherplay_ytm::{HomeItem, PlaylistSummary};
use image::RgbaImage;
use rune::tooling::{HeadlessScopeGuard, HeadlessStepper, HeadlessStepperConfig};
use rune::{Key, KeyEvent, Mods};

use super::gallery::join;
use crate::{Page, State, browse, home, lyrics, mini, playlists, preferences, quick, rooms, shell};

const FPS: f64 = 120.;

struct Film {
    stepper: HeadlessStepper<State>,
    rows: Vec<Vec<RgbaImage>>,
    playing: bool,
    /// The part of the window that is kept, in its pixels.
    crop: Option<[u32; 4]>,
    /// What was pressed since the player hears nothing.
    asked: Option<tokio::sync::mpsc::UnboundedReceiver<Action>>,
    scale: f32,
    /// The answers that the page waits for.
    kept: (Option<browse::Kept>, Option<home::Kept>),
    related: Option<featherplay_core::radio::RadioPage>,
}

impl Film {
    fn steps(&mut self, n: usize) -> Result<(), String> {
        for _ in 0..n {
            if self.playing {
                self.stepper.runtime_mut().update(|s, _| {
                    s.position_ms += (1000. / FPS) as u64;
                });
            }
            self.stepper.step_frame()?;
        }
        Ok(())
    }

    /// It comes as news does, without a press.
    fn change(&mut self, change: impl FnOnce(&mut State) + Send + 'static) {
        self.stepper.runtime().state.post().send(change);
    }

    /// What the player says of itself.
    fn player(&mut self, change: impl FnOnce(&mut PlayerState) + Send + 'static) {
        self.change(|s| {
            if let Some(mut player) = s.player.clone() {
                change(&mut player);
                s.event(UiEvent::Player(player));
            }
        });
    }

    fn shot(&mut self) -> Result<(), String> {
        let frame = self.stepper.read_rgba_buffer()?;
        let (w, h) = frame.size();
        let mut picture =
            RgbaImage::from_raw(w, h, frame.bytes).ok_or("The frame came back short")?;
        if let Some([x, y, w, h]) = self.crop {
            picture = image::imageops::crop_imm(&picture, x, y, w, h).to_image();
        }
        self.rows.last_mut().ok_or("No row")?.push(picture);
        Ok(())
    }

    fn at(&self, key: &str) -> Result<(f32, f32), String> {
        let rt = self.stepper.runtime();
        let [x, y, w, h] = rt.presented(key).ok_or_else(|| format!("No {key}"))?.0;
        Ok((x + w * 0.5, y + h * 0.5))
    }

    fn act(&mut self, act: &str) -> Result<(), String> {
        let (verb, rest) = act.split_once(' ').unwrap_or((act, ""));
        let number = || {
            rest.parse::<usize>()
                .map_err(|_| format!("No number in {act}"))
        };
        match verb {
            "wait" => self.steps(number()?)?,
            // An answer comes from another thread, in its own time.
            "real" => {
                for _ in 0..number()? {
                    std::thread::park_timeout(std::time::Duration::from_millis(8));
                    self.steps(1)?;
                }
            }
            // Only this and a little around it, from now on.
            "crop" => {
                let rt = self.stepper.runtime();
                let [x, y, w, h] = rt.presented(rest).ok_or_else(|| format!("No {rest}"))?.0;
                let around = [x - 6., y - 6., w + 12., h + 12.];
                self.crop = Some(around.map(|v| (v * self.scale).round().max(0.) as u32));
            }
            "row" => self.rows.push(Vec::new()),
            "shot" => {
                // The frames after now that are drawn.
                let mut now = 0;
                for at in rest
                    .split_whitespace()
                    .chain(rest.is_empty().then_some("0"))
                {
                    let at = at.parse::<usize>().map_err(|e| e.to_string())?;
                    self.steps(at.saturating_sub(now))?;
                    now = at;
                    self.shot()?;
                }
            }
            "hover" | "click" | "press" => {
                let (x, y) = self.at(rest)?;
                let rt = self.stepper.runtime_mut();
                rt.pointer_move(x, y);
                if verb != "hover" {
                    rt.pointer_down(x, y);
                }
                if verb == "click" {
                    rt.pointer_up(x, y);
                }
            }
            // A menu on a card, a song or the bar.
            "second" => {
                let (x, y) = self.at(rest)?;
                let rt = self.stepper.runtime_mut();
                rt.pointer_move(x, y);
                rt.secondary_down(x, y);
                rt.secondary_up(x, y);
            }
            "wheel" => {
                let (key, by) = rest.split_once(' ').ok_or("Wheel what, how far?")?;
                let by: f32 = by.parse().map_err(|_| format!("No number in {act}"))?;
                let (x, y) = self.at(key)?;
                self.stepper.runtime_mut().wheel(x, y, -by);
            }
            "queue" => self.change(State::toggle_queue),
            "online" => self.change(browse::recovery::online),
            "comments" => {
                crate::queue::comments::compose::moment(
                    &mut self.stepper.runtime_mut().state,
                    rest,
                )?;
                self.change(|_| ());
            }
            // The page, or Related, as it is before its first answer, then with it.
            "waits" => {
                let s = &mut self.stepper.runtime_mut().state;
                if rest == "related" {
                    crate::queue::preview_related(s, &mut self.related);
                } else if matches!(s.library(), Page::Library | Page::List | Page::Search) {
                    browse::preview_wait(s, &mut self.kept.0);
                } else {
                    home::preview_wait(s, &mut self.kept.1);
                }
                self.change(|_| ());
            }
            "say" => {
                let line = rest.to_owned();
                self.change(move |s| s.notice(line));
            }
            "damaged-settings" => self.change(|s| {
                let old = Path::new("config").join("settings.toml.broken-20261226-154348");
                s.event(UiEvent::FilesHeld(FileProblem::DamagedSettings(old)));
            }),
            // What was pressed, where it is, or outside of it.
            "release" => {
                let (x, y) = if rest.is_empty() {
                    (1., 1.)
                } else {
                    self.at(rest)?
                };
                let rt = self.stepper.runtime_mut();
                rt.pointer_move(x, y);
                rt.pointer_up(x, y);
            }
            "leave" => self.stepper.runtime_mut().pointer_move(1., 1.),
            "key" => {
                let (mods, name) = match rest.split_once('+') {
                    Some(("shift", name)) => (Mods::SHIFT, name),
                    Some(("ctrl", name)) => match name.strip_prefix("shift+") {
                        Some(key) => (Mods::CMD | Mods::SHIFT, key),
                        None => (Mods::CTRL, name),
                    },
                    _ => (Mods::NONE, rest),
                };
                let key = match name {
                    "escape" => Key::Escape,
                    "enter" => Key::Enter,
                    "tab" => Key::Tab,
                    "up" => Key::Up,
                    "down" => Key::Down,
                    "left" => Key::Left,
                    "right" => Key::Right,
                    "delete" => Key::Delete,
                    "all" => Key::Command('a'),
                    "=" | "-" | "0" | "/" => Key::Command(name.as_bytes()[0] as char),
                    _ => return Err(format!("No key {name}")),
                };
                let event = KeyEvent { key, mods };
                self.stepper.runtime_mut().key(event.clone());
                self.stepper.runtime_mut().key_up(event);
            }
            "type" => {
                for letter in rest.chars() {
                    let event = KeyEvent::from(Key::Text(letter.to_string()));
                    self.stepper.runtime_mut().key(event.clone());
                    self.stepper.runtime_mut().key_up(event);
                }
            }
            // What is asked over the page: a playlist's name or end, or the window's.
            "ask" if rest == "close" => self.change(State::ask_close),
            "ask" => {
                let (what, name) = rest.split_once(' ').unwrap_or((rest, ""));
                playlists::preview(&mut self.stepper.runtime_mut().state, what, name)?;
                self.change(|_| ());
            }
            // An import that has come this far, or something carried over the window.
            "import" => {
                let mut came = Ok(());
                self.stepper.runtime_mut().update(|s, tx| {
                    came = crate::imports::preview(s, rest, tx);
                    tx.request_poll();
                });
                came?;
            }
            "drop" => {
                let file = std::path::PathBuf::from(rest);
                self.change(move |s| crate::imports::take(s, file));
            }
            "shows" => {
                browse::preview_shows(&mut self.stepper.runtime_mut().state)?;
                self.change(|_| ());
            }
            // The page as it is when nothing, or not all, came.
            "bad" => {
                let s = &mut self.stepper.runtime_mut().state;
                if s.library() == crate::Page::Home {
                    crate::home::preview(s, rest)?;
                } else {
                    super::wait(s, crate::browse::perf_ready)?;
                    crate::browse::preview(s, rest)?;
                }
                self.change(|_| ());
            }
            // The account liked this many videos that aren't songs, or they can't be had.
            "videos" => {
                let s = &self.stepper.runtime_mut().state;
                let of = s.transport.catalog.fixtures().ok_or("No offline lists")?;
                of.answer_liked_videos(match rest {
                    "off" => Err(featherplay_ytm::ApiError::Network("offline".into())),
                    n => Ok(super::videos(&of, n.parse().map_err(|_| "No number")?)),
                });
            }
            // Also where the sidebar with its link is away.
            "liked" => self.change(crate::browse::liked),
            // So many pins and recent rows in the sidebar.
            "recent" => {
                let mut counts = rest.split(' ').map(str::parse);
                let (Some(Ok(pins)), Some(Ok(count))) = (counts.next(), counts.next()) else {
                    return Err(format!("No two numbers in {act}"));
                };
                self.change(move |s| crate::home::preview_recent(s, pins, count));
            }
            // The steps of signing in, or what the account opens.
            "signin" => {
                let step = rest.to_owned();
                self.change(move |s| crate::account::preview(s, &step));
            }
            // The account has this many playlists of its own.
            "own" => {
                let names = [
                    "Late drives",
                    "Kitchen",
                    "Rainy Sunday",
                    "Running, slowly",
                    "For the garden",
                    "Songs my sister sent me on the way to the coast",
                    "Focus",
                    "Old favourites",
                ];
                let n = number()?;
                self.change(move |s| {
                    let covers = s.player.as_ref().map(|p| p.upcoming.clone());
                    let covers = covers.unwrap_or_default();
                    let own = names.iter().take(n).enumerate().map(|(i, name)| {
                        HomeItem::Playlist(PlaylistSummary {
                            id: PlaylistId(format!("PLown{i}")),
                            title: (*name).to_owned(),
                            author: None,
                            count: None,
                            views: None,
                            avatar: None,
                            thumbnail: covers.get(i).and_then(|song| song.thumbnail.clone()),
                            web_only: false,
                            owned: true,
                        })
                    });
                    let own: Vec<_> = own.collect();
                    crate::home::library(&mut s.home, &own, LibraryList::Playlists);
                });
            }
            // A room at one of its moments, or the way into one.
            "room" => {
                let step = rest.to_owned();
                crate::rooms::moment(&mut self.stepper.runtime_mut().state, &step)?;
                self.change(|_| ());
            }
            // Nothing on the desktop installs the update.
            "package" => self.change(|s| {
                use featherplay_controller::updates::install::{
                    OpenError, Package, install_command,
                };
                let path = "/home/maren/.cache/featherplay/updates/featherplay_0.12.0_amd64.deb";
                let command = install_command(Package::Deb, path);
                preferences::package::show(s, Package::Deb, &OpenError::NoInstaller, command);
            }),
            // Home's shelves go on past the window's edge, as an account's do.
            "long" => self.change(crate::home::lengthen),
            // Nobody is signed in.
            "guest" => self.change(|s| s.event(UiEvent::Account { signed_in: false })),
            "play" => self.playing = rest != "off",
            "at" => {
                let ms = number()? as u64;
                self.change(move |s| s.position_ms = ms);
            }
            "mini" => self.change(mini::toggle),
            // No answer comes to what was typed last.
            "late" => self.change(quick::late),
            "search" => {
                let leaves = rest == "off";
                self.change(move |s| {
                    if leaves {
                        quick::end_preview(s);
                    } else {
                        s.preview = Some(super::Preview::QuickSearch);
                        quick::start_preview(s);
                    }
                });
            }
            "strip" | "lock" => {
                let (lock, on) = (verb == "lock", rest != "off");
                self.change(move |s| {
                    let prefs = &mut s.settings.desktop_lyrics;
                    if lock {
                        prefs.locked = on;
                    } else {
                        prefs.on = on;
                    }
                    lyrics::sync(s);
                });
            }
            // How large the desktop lyrics are: 0, 1 or 2.
            "size" => {
                let sizes = featherplay_store::StripSize::ALL;
                let size = *sizes.get(number()?).ok_or("No such size")?;
                self.change(move |s| s.settings.desktop_lyrics.size = size);
            }
            "words" => {
                let kind = rest.to_owned();
                self.change(move |s| lyrics::preview_words(s, &kind));
            }
            "next" => self.player(|p| {
                if let Some(next) = p.upcoming.first().cloned() {
                    p.current = Some(next);
                    p.upcoming = p.upcoming[1..].to_vec().into();
                }
            }),
            // Up next was changed on another device, or is over.
            "queue-moved" => self.player(|p| {
                let mut songs = p.upcoming.to_vec();
                songs.rotate_left(1);
                p.upcoming = songs.into();
            }),
            // More songs than fit.
            "queue-long" => self.player(|p| p.upcoming = [&p.upcoming[..]; 8].concat().into()),
            "queue-over" => self.player(|p| p.upcoming = Vec::new().into()),
            "stopped" => {
                self.player(|p| p.playing = false);
                self.change(|s| {
                    s.event(UiEvent::Stopped {
                        text: "",
                        help: None,
                        network_song: None,
                    });
                });
            }
            "logins" => {
                let on = rest != "off";
                self.change(move |s| preferences::connected(s, on));
            }
            // The account says who is signed in.
            "named" => {
                let on = rest != "off";
                self.change(move |s| s.account.unnamed = !on);
            }
            "synced" => {
                let how = rest.to_owned();
                self.change(move |s| {
                    browse::synced(s, |items| match &*how {
                        "goes" => drop(items.remove(1)),
                        "comes" => {
                            let mut item = items[2].clone();
                            if let HomeItem::Playlist(list) = &mut item {
                                list.id = PlaylistId("PL-new".into());
                            }
                            items.insert(1, item);
                        }
                        _ => items.rotate_left(1),
                    });
                });
            }
            "zoom" => {
                let zoom = number()? as u8;
                self.change(move |s| s.settings.zoom = zoom);
            }
            // The player hears nothing from now on, and what was pressed `loads`, `sounds`,
            // `rests` or `fails` by these words.
            "deaf" => {
                let transport = &mut self.stepper.runtime_mut().state.transport;
                self.asked = Some(transport.capture_actions());
            }
            "song" => {
                let asked = self.asked.as_mut().ok_or("The player answers itself")?;
                let mut last = None;
                while let Ok(action) = asked.try_recv() {
                    if let Action::QueueFrom(edit, ..) = action {
                        last = Some(edit);
                    }
                }
                let how = rest.to_owned();
                self.change(move |s| {
                    let Some(mut p) = s.player.clone() else {
                        return;
                    };
                    match last {
                        Some(QueueAction::PlayFrom {
                            tracks,
                            start,
                            from,
                            ..
                        }) => {
                            p.current = tracks.get(start).cloned();
                            p.queue.playing_from = from;
                        }
                        Some(QueueAction::SkipTo(id)) => {
                            let song = p.upcoming.row(id).and_then(|i| p.upcoming.get(i));
                            p.current = song.cloned();
                        }
                        _ => {}
                    }
                    p.queue.answered = s.queue.asked;
                    p.playing = matches!(how.as_str(), "loads" | "sounds");
                    (p.loading, p.audible) = (how == "loads", how == "sounds");
                    s.event(UiEvent::Player(p));
                    if how == "fails" {
                        s.event(UiEvent::Stopped {
                            text: "Playback stopped.",
                            help: None,
                            network_song: None,
                        });
                    }
                });
            }
            "radio-off" => self.player(|p| p.queue.tuning = None),
            "radio-pending" | "radio-failed" | "radio-selected" => {
                let choice = number()?;
                let pending = verb == "radio-pending";
                let failed = verb == "radio-failed";
                self.player(move |p| {
                    let Some(tuning) = p.queue.tuning.as_mut() else {
                        return;
                    };
                    if choice >= tuning.choices.len() {
                        return;
                    }
                    p.queue.tuning_pending = pending.then_some(choice);
                    p.queue.tuning_failed = failed.then_some(choice);
                    if !pending && !failed {
                        std::sync::Arc::make_mut(tuning).selected = choice;
                    }
                });
            }
            "none" => self.player(|p| p.current = None),
            "title" => {
                let title = rest.to_owned();
                self.change(move |s| {
                    if let Some(track) = s.player.as_mut().and_then(|p| p.current.as_mut()) {
                        track.title = title;
                    }
                });
            }
            // The name of its album.
            "album" => {
                let title = rest.to_owned();
                self.change(move |s| {
                    let track = s.player.as_mut().and_then(|p| p.current.as_mut());
                    if let Some(album) = track.and_then(|t| t.album.as_mut()) {
                        album.title = title;
                    }
                });
            }
            // A colour theme, by its name in the settings.
            "colours" => {
                let theme = featherplay_store::ColourTheme::ALL
                    .into_iter()
                    .find(|theme| format!("{theme:?}") == rest)
                    .ok_or_else(|| format!("No theme {rest}"))?;
                self.change(move |s| {
                    s.settings.colour_theme = theme;
                    s.update_theme();
                });
            }
            // This one opened a room, and two are in it.
            "host" => self.change(|s| {
                let room = rooms::preview(true, TogetherPhase::Open);
                s.rooms.changed(Some(room));
            }),
            // How long the account takes to answer, and which write it refuses.
            "account" => {
                let mut numbers = rest.split_whitespace().map(str::parse);
                let takes = numbers.next().and_then(Result::ok).ok_or("No time")?;
                let book = crate::browse::Book {
                    takes: std::time::Duration::from_millis(takes),
                    refuses: numbers.next().and_then(Result::ok).map(|n: u64| n as usize),
                    ..Default::default()
                };
                self.change(move |s| s.browse.pretend = Some(Arc::new(Mutex::new(book))));
            }
            // How long each step of a copy takes, and which write gets no answer.
            "copies" => {
                let mut numbers = rest.split_whitespace().map(str::parse);
                let takes = numbers.next().and_then(Result::ok).ok_or("No time")?;
                let book = playlists::copy::Book {
                    takes: std::time::Duration::from_millis(takes),
                    loses: numbers.next().and_then(Result::ok).map(|n: u64| n as usize),
                    ..Default::default()
                };
                self.change(move |s| s.playlists.pretend = Some(Arc::new(Mutex::new(book))));
            }
            "still" => self.change(|s| {
                s.settings.reduce_motion = featherplay_store::ReduceMotion::On;
            }),
            _ => return Err(format!("No {verb} in a film")),
        }
        Ok(())
    }
}

pub(crate) fn film(file: &Path, script: &str) -> Result<(), String> {
    let _scope = HeadlessScopeGuard::enter();
    let mut acts = script.split(';').map(str::trim).filter(|a| !a.is_empty());
    let mut head = acts.next().ok_or("An empty film")?.split_whitespace();
    let page = head.next().ok_or("No page")?;
    let size = head.next().and_then(|v| v.split_once('x'));
    let (w, h) = size.ok_or("No size")?;
    let read = |v: &str| v.parse::<f32>().map_err(|e| e.to_string());
    let scale = read(head.next().ok_or("No scale")?)?;
    let looks: Vec<_> = head.collect();
    let dark = !looks.contains(&"light");
    let mut state = super::start(page, dark)?;
    if looks.contains(&"pt-BR") {
        state.settings.language = "pt-BR".into();
        crate::i18n::Language::new(&state.settings);
    }
    // A mixed queue to exercise the second tab without a live account.
    if looks.contains(&"mixed") {
        let source = state.source();
        let featherplay_controller::catalog::Source::Fixtures(demo) = &*source else {
            return Err("Missing fixtures".into());
        };
        let mut song = demo
            .radio()
            .map_err(|e| e.to_string())?
            .into_iter()
            .next()
            .ok_or("Missing song")?;
        // Keep this film independent of any song's text.
        song.id.0 = "song-without-words".into();
        let mut player = state.player.clone().ok_or("Missing play state")?;
        let episode = player.current.clone().ok_or("Missing episode")?;
        let notes = player
            .upcoming
            .first()
            .cloned()
            .ok_or("Missing next episode")?;
        let mut empty = notes.clone();
        empty.id.0 = if looks.contains(&"failed-notes") {
            "missing-notes"
        } else {
            "soundings05"
        }
        .into();
        player.position = std::time::Duration::from_secs(787);
        if looks.contains(&"earlier") {
            for track in [&song, &notes, &song, &episode] {
                crate::queue::event(&mut state, &UiEvent::TrackStarted(Box::new(track.clone())));
            }
        }
        player.upcoming = vec![song, episode, notes, empty].into();
        state.event(UiEvent::Player(player));
    }
    state.desk = looks.contains(&"glass");
    state.settings.mini_lyrics = looks.contains(&"words");
    if looks.contains(&"contrast") {
        state.settings.colour_theme = if dark {
            featherplay_store::ColourTheme::HighContrastDark
        } else {
            featherplay_store::ColourTheme::HighContrastLight
        };
        state.update_theme();
    }
    // The picture is clear where the desktop's material would show.
    let mica = looks.contains(&"mica");
    if mica {
        state.settings.backdrop = featherplay_store::Backdrop::Mica;
    }
    let frosted = looks.contains(&"frosted");
    if frosted {
        state.settings.frosted_glass = true;
        state.settings.renderer = featherplay_store::Renderer::Gpu;
        state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    }
    lyrics::sync(&mut state);
    let config = HeadlessStepperConfig::default()
        .size(read(w)?, read(h)?)
        .scale(scale)
        .fps(FPS)
        .transparent(mica)
        .dark(dark);
    let mut film = Film {
        stepper: HeadlessStepper::new(shell::app(state), config)?,
        rows: vec![Vec::new()],
        playing: false,
        crop: None,
        asked: None,
        scale,
        kept: (None, None),
        related: None,
    };
    if frosted {
        // Glass is only drawn on real hardware, and Windows may give another adapter.
        let info = film.stepper.gpu().adapter.get_info();
        let tier = rune::render::render_tier_for_adapter(&info);
        if tier != rune::RenderTier::HardwareGpu {
            return Err(format!(
                "NOT RUN: glass needs a hardware GPU, found {}",
                info.name
            ));
        }
        let rt = film.stepper.runtime_mut();
        rt.set_renderer_kind(rune::RendererKind::Gpu);
        rt.set_render_tier(Some(tier));
    }
    // The covers are read on other threads.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    film.steps(2)?;
    while !crate::art::perf_ready(film.stepper.state()) && std::time::Instant::now() < deadline {
        std::thread::park_timeout(std::time::Duration::from_millis(2));
        film.steps(1)?;
    }
    film.steps(120)?;
    for act in acts {
        film.act(act)?;
    }
    if film.rows.iter().all(Vec::is_empty) {
        film.shot()?;
    }
    let rows: Vec<_> = film.rows.iter().map(|row| join(row, false)).collect();
    join(&rows, true).save(file).map_err(|e| e.to_string())
}
