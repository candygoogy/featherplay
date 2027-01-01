//! Desktop and AppImage rigs. Keep the real window, controller, audio sink and
//! update flow. Only catalog reads and stream resolution use local fixtures.

mod script;

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use featherplay_controller::catalog::{Catalog, Source};
use featherplay_controller::controller::Options;
use featherplay_controller::fixtures::Fixtures;
use featherplay_core::model::{Track, TrackId};
use featherplay_streams::{ResolvedStream, Via};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::{Page, Post, State, art, browse, home, preferences, search};
use script::Step;

fn script_path() -> Option<PathBuf> {
    std::env::var_os("FEATHERPLAY_PERF_SCRIPT")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

/// Called before controller startup. Even without an audio file the presence
/// of the resolver disables reading the music account and resolving live URLs.
pub(crate) fn prepare(catalog: &Catalog, mut options: Options) -> Result<Options, String> {
    if script_path().is_some() && std::env::var_os("FEATHERPLAY_PERF_FIXTURES").is_some() {
        let fixtures = Fixtures::load().map_err(|e| format!("perf fixtures: {e}"))?;
        catalog.set(Source::Fixtures(Arc::new(fixtures.lengthened_by(lengthen))));
        options.fixture_stream = Some(fixture_stream);
    }
    Ok(options)
}

fn lengthen(tracks: &mut Vec<Track>) {
    let Some(rows) = std::env::var("FEATHERPLAY_PERF_ROWS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
    else {
        return;
    };
    let count = tracks.len();
    if count > 0 && rows > count {
        for i in count..rows {
            tracks.push(tracks[i % count].clone());
        }
    }
}

fn fixture_stream() -> Option<ResolvedStream> {
    let path = std::path::absolute(std::env::var_os("FEATHERPLAY_PERF_AUDIO")?).ok()?;
    let url = reqwest::Url::from_file_path(&path).ok()?;
    if url.has_host() {
        return None;
    }
    let metadata = path.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    let webm = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("webm"));
    Some(ResolvedStream {
        hls: None,
        url: url.to_string(),
        mime: if webm { "audio/webm" } else { "audio/mp4" }.into(),
        itag: if webm { 251 } else { 140 },
        bitrate_kbps: 128,
        content_length: Some(metadata.len()),
        expires_at: SystemTime::now() + Duration::from_secs(6 * 3600),
        duration: None,
        available_at: None,
        video_title: None,
        first_tag: None,
        loudness_db: None,
        via: Via::Fixture,
    })
}

// Only the main window's on_frame_drawn advances this. Polls and unchanged
// frames cannot satisfy a navigation step by themselves.
static FRAMES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn painted() {
    FRAMES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn start(s: &mut State) -> Result<(), String> {
    let Some(path) = script_path() else {
        return Ok(());
    };
    let text = std::fs::read_to_string(path).map_err(|e| format!("perf script: {e}"))?;
    let out = std::env::var_os("FEATHERPLAY_PERF_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            featherplay_controller::diagnostics::log_dir(&featherplay_store::Paths::resolve())
                .join("perf.jsonl")
        });
    // The restarted AppImage writes its own version to the same file.
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(out)
        .map_err(|e| format!("perf output: {e}"))?;
    let post = s.post();
    s.transport.runtime.spawn(async move {
        if let Err(e) = run(&post, &mut file, &text).await {
            featherplay_controller::log!("perf: {e}");
        }
    });
    Ok(())
}

fn record(file: &mut impl Write, name: &str, arg: &str, mut fields: Value) -> Result<(), String> {
    fields["step"] = json!(name);
    fields["arg"] = json!(arg);
    fields["version"] = json!(env!("CARGO_PKG_VERSION"));
    let mut line = fields.to_string();
    line.push('\n');
    file.write_all(line.as_bytes())
        .map_err(|e| format!("perf output: {e}"))
}

async fn run(post: &Post, file: &mut File, text: &str) -> Result<(), String> {
    let steps = match script::parse(text) {
        Ok(steps) => steps,
        Err(error) => {
            record(file, "error", "", json!({"error": error}))?;
            return Err(error);
        }
    };
    record(file, "begin", "", json!({}))?;
    for step in steps {
        if step.name == "wait" {
            if let Ok(ms) = step.arg.parse::<u32>() {
                sleep(Duration::from_millis(u64::from(ms))).await;
                continue;
            }
            record(
                file,
                step.name,
                step.arg,
                json!({"error": "expected milliseconds"}),
            )?;
            continue;
        }
        if step.name == "quit" {
            record(file, "quit", "", json!({}))?;
            post.send(State::quit);
            return Ok(());
        }
        let seconds = match step.name {
            "startup" => 60,
            "play-row" => 40,
            _ => 20,
        };
        let fields = match timeout(Duration::from_secs(seconds), perform(post, step)).await {
            Ok(Ok(fields)) => fields,
            Ok(Err(error)) => json!({"error": error}),
            Err(_) => json!({"timeout": true, "error": "step timed out"}),
        };
        record(file, step.name, step.arg, fields)?;
    }
    record(file, "end", "", json!({}))
}

/// Only the action and status reads run on the UI thread. A queued action
/// whose deadline elapsed while the window was busy must not run late.
async fn ui<T: Send + 'static>(
    post: &Post,
    f: impl FnOnce(&mut State) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    post.send(move |s: &mut State| {
        if !send.is_closed() && !s.quit {
            let _ = send.send(f(s));
        }
    });
    receive.await.map_err(|_| "window closed".to_owned())?
}

enum Wait {
    Page(Page),
    Song(TrackId),
    Pressed,
}

fn dispatch(s: &mut State, step: Step<'_>) -> Result<Wait, String> {
    let page = match step.name {
        "startup" => Page::Home,
        "go" if step.arg == "about" => {
            preferences::perf_about(s);
            Page::Settings
        }
        "go" => {
            let page = match step.arg {
                "home" => Page::Home,
                "library" => Page::Library,
                "history" => Page::History,
                "settings" => Page::Settings,
                "now-playing" => Page::NowPlaying,
                _ => return Err("unknown page".into()),
            };
            s.navigate(page);
            page
        }
        "library" => {
            if !browse::perf_library(s, step.index()?) {
                return Err("unknown library tab".into());
            }
            Page::Library
        }
        "open-card" if s.page == Page::Home => {
            let item = home::perf_card(s, step.index()?).ok_or("no such Home card")?;
            s.open_item(item);
            Page::List
        }
        "back" => {
            s.back();
            s.page
        }
        "search" => {
            search::perf_search(s, step.arg.to_owned());
            Page::Search
        }
        "play-row" if matches!(s.page, Page::List | Page::Library | Page::Search) => {
            let previous = s.transport.catalog.play_id();
            let id = browse::perf_play(s, step.index()?).ok_or("no such track row")?;
            // A disabled or stale pick must not time the previous queue.
            if previous == s.transport.catalog.play_id() || s.transport.actions.is_closed() {
                return Err("the player did not accept the row".into());
            }
            return Ok(Wait::Song(id));
        }
        "press" => {
            let pressed = match step.arg {
                "Check for updates" => preferences::perf_check(s),
                "Restart to update" => preferences::perf_restart(s),
                _ => false,
            };
            return pressed
                .then_some(Wait::Pressed)
                .ok_or_else(|| "action unavailable".into());
        }
        _ => return Err(format!("line {}: unsupported step on this page", step.line)),
    };
    Ok(Wait::Page(page))
}

async fn perform(post: &Post, step: Step<'_>) -> Result<Value, String> {
    let (line, name, arg) = (step.line, step.name.to_owned(), step.arg.to_owned());
    let (start, before, wait) = ui(post, move |s| {
        let before = if name == "startup" {
            0
        } else {
            FRAMES.load(Ordering::Relaxed)
        };
        let start = Instant::now();
        let wait = dispatch(
            s,
            Step {
                line,
                name: &name,
                arg: &arg,
            },
        )?;
        Ok((start, before, wait))
    })
    .await?;
    match wait {
        // A successful restart can close the window before another paint.
        Wait::Pressed => Ok(json!({})),
        Wait::Song(id) => audible(post, start, id).await,
        Wait::Page(page) => settle(post, page, before).await,
    }
}

async fn audible(post: &Post, start: Instant, wanted: TrackId) -> Result<Value, String> {
    loop {
        sleep(Duration::from_millis(20)).await;
        let id = wanted.clone();
        let heard = ui(post, move |s| {
            let audible = s
                .player
                .as_ref()
                .is_some_and(|p| p.audible && p.current.as_ref().is_some_and(|t| t.id == id));
            Ok(audible.then(|| start.elapsed().as_secs_f64() * 1000.0))
        })
        .await?;
        if let Some(ms) = heard {
            return Ok(json!({"audible": ms}));
        }
    }
}

async fn settle(post: &Post, page: Page, before: u64) -> Result<Value, String> {
    let mut ready_at = None;
    loop {
        sleep(Duration::from_millis(20)).await;
        let ready = ui(post, move |s| {
            if s.page != page || FRAMES.load(Ordering::Relaxed) == before {
                return Ok(false);
            }
            let loaded = match page {
                Page::Home | Page::History => home::perf_ready(s)?,
                Page::Library | Page::Search | Page::List => browse::perf_ready(s)?,
                _ => true,
            };
            Ok(loaded && art::perf_ready(s))
        })
        .await?;
        // Allow newly mounted tiles to start their work. Waiting for
        // all frames to stop would hang during ordinary playback.
        if !ready {
            ready_at = None;
        } else if ready_at.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(250)
        {
            return Ok(json!({}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_compact_json_lines_for_both_rig_readers() {
        let mut bytes = Vec::new();
        record(&mut bytes, "startup", "", json!({})).unwrap();
        record(&mut bytes, "play-row", "0", json!({"audible": 42.5})).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains(r#""arg":"""#));
        assert!(lines[1].contains(r#""step":"play-row""#));
        assert!(lines[1].contains(r#""audible":42.5"#));
        for line in lines {
            let value: Value = serde_json::from_str(line).unwrap();
            assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
            assert!(value.get("timeout").is_none() && value.get("error").is_none());
        }
    }
}
