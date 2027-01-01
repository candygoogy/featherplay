//! Plays one local `.m4a` or `.webm` through `AudioEngine` on the default output device, the
//! way the app plays a song (`AudioEngine::new`, `set_volume`, `load`, `play`, then its events),
//! and prints what happened. For the Linux sound rig (`scripts/rig/sound/`), which records the
//! sound server's sink while this plays:
//!
//! ```text
//! cargo run -p featherplay-audio --example play_file -- <file> [--volume 0..1] [--seconds N] [--tmp DIR] [--device ID]
//! cargo run -p featherplay-audio --example play_file -- --list
//! ```
//!
//! `--device` plays on an output from `--list` (its id, before the tab) instead of the default.
//!
//! It plays to the end (or for `--seconds`, then pauses). Every line the engine logs is echoed
//! to stdout as `log: …`, among them its glitch report: `late output callback(s)` and `ring
//! ran dry` (`glitches.rs`), which the rig counts as underruns. The last lines are `rig: key=value`
//! facts. Exits 1 on an engine error, no device, or no `Started`/`Ended` in time.
//!
//! On Linux it also reports the process's CPU, as % of one core: while it played
//! (`cpu_playing_pct`) and over `PAUSED_SPELL` once the pause has stopped the output
//! (`cpu_paused_pct`), where a stream left spinning shows (cpal's ALSA pause did on a stream
//! WSLg's server had stalled).
#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line tool: its output is the report"
)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use featherplay_audio::{AudioEngine, AudioEvent, StreamSource};

/// From `load` to the first sound reaching the device.
const START_TIMEOUT: Duration = Duration::from_secs(10);
/// After the pause: the engine stops the output 1 s in (`STOP_AFTER`), then this long is
/// measured.
const PAUSED_SETTLE: Duration = Duration::from_millis(1500);
const PAUSED_SPELL: Duration = Duration::from_secs(5);

/// The process's CPU time so far (user + system, all threads), from `/proc/self/stat`, in
/// clock ticks of 10 ms (USER_HZ is 100 on every Linux the rig runs).
#[cfg(target_os = "linux")]
fn cpu_time() -> Option<Duration> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The fields after the command name, which is in parentheses and may hold spaces.
    let rest = stat.rsplit_once(')')?.1;
    let f: Vec<&str> = rest.split_whitespace().collect();
    // utime and stime are fields 14 and 15, so 11 and 12 after the state (field 3).
    let ticks = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
    Some(Duration::from_millis(ticks * 10))
}

#[cfg(not(target_os = "linux"))]
fn cpu_time() -> Option<Duration> {
    None
}

/// CPU used between two readings over `wall`, as % of one core, to two decimals.
fn cpu_pct(from: Option<Duration>, to: Option<Duration>, wall: Duration) -> Option<f64> {
    let used = to?.checked_sub(from?)?;
    (wall > Duration::ZERO)
        .then(|| (used.as_secs_f64() / wall.as_secs_f64() * 10_000.0).round() / 100.0)
}

struct Echo;

static T0: OnceLock<Instant> = OnceLock::new();

impl log::Log for Echo {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::Level::Info
    }

    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            let ms = T0.get().map_or(0, |t| t.elapsed().as_millis());
            println!("log: [{ms:>6} ms] {} {}", r.level(), r.args());
        }
    }

    fn flush(&self) {}
}

static ECHO: Echo = Echo;

struct Args {
    file: PathBuf,
    volume: f32,
    seconds: Option<f64>,
    tmp: PathBuf,
    device: Option<String>,
}

fn args() -> Result<Args, String> {
    let mut file = None;
    let mut volume = 1.0;
    let mut seconds = None;
    let mut tmp = std::env::temp_dir().join("featherplay-play-file");
    let mut device = None;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut value = || it.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--volume" => {
                volume = value()?
                    .parse()
                    .ok()
                    .filter(|v| (0.0..=1.0).contains(v))
                    .ok_or("--volume takes 0 to 1")?;
            }
            "--seconds" => {
                seconds = Some(
                    value()?
                        .parse()
                        .ok()
                        .filter(|s: &f64| *s > 0.0)
                        .ok_or("--seconds takes a positive number")?,
                );
            }
            "--tmp" => tmp = PathBuf::from(value()?),
            "--device" => device = Some(value()?),
            _ if file.is_none() && !a.starts_with("--") => file = Some(PathBuf::from(a)),
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    Ok(Args {
        file: file.ok_or(
            "usage: play_file <file> [--volume 0..1] [--seconds N] [--tmp DIR] [--device ID] | --list",
        )?,
        volume,
        seconds,
        tmp,
        device,
    })
}

/// The `StreamSource` the app's fixtures give a local file (`perf::fixture_stream`).
fn source(path: &std::path::Path) -> Result<StreamSource, String> {
    let path = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let len = std::fs::metadata(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    let webm = path.extension().is_some_and(|e| e == "webm");
    let p = path.to_string_lossy().replace('\\', "/");
    Ok(StreamSource {
        hls: None,
        url: format!("file:///{}", p.trim_start_matches('/')),
        mime: if webm { "audio/webm" } else { "audio/mp4" }.into(),
        content_length: Some(len),
        duration: None,
        loudness_db: None,
    })
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("play_file: {e}");
            println!("rig: result=error");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    if std::env::args().nth(1).as_deref() == Some("--list") {
        for d in featherplay_audio::output_devices() {
            println!("{}\t{}", d.id, d.name);
        }
        return Ok(());
    }
    let a = args()?;
    let src = source(&a.file)?;
    T0.get_or_init(Instant::now);
    log::set_logger(&ECHO).map_err(|e| e.to_string())?;
    log::set_max_level(log::LevelFilter::Info);

    std::fs::create_dir_all(&a.tmp).map_err(|e| format!("{}: {e}", a.tmp.display()))?;
    let engine = AudioEngine::new(a.device.as_deref(), &a.tmp)?;
    let events = engine.events();
    engine.set_volume(a.volume);
    let t = Instant::now();
    engine.load(src, Duration::ZERO);
    engine.play();

    let mut started = None;
    let mut cpu_at_start = None;
    let mut buffering = 0u32;
    let mut stop_at = None;
    let ended;
    loop {
        let deadline = match (started, stop_at) {
            (None, _) => t + START_TIMEOUT,
            (Some(_), Some(at)) => at,
            // A whole track: the engine says when it ends; this only stops a hang.
            (Some(s), None) => s + Duration::from_secs(3600),
        };
        let left = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(left) {
            Ok(AudioEvent::Started) => {
                let now = Instant::now();
                started = Some(now);
                cpu_at_start = cpu_time();
                stop_at = a.seconds.map(|s| now + Duration::from_secs_f64(s));
                println!("rig: started_after_ms={}", (now - t).as_millis());
            }
            Ok(AudioEvent::Ended) => {
                ended = true;
                break;
            }
            Ok(AudioEvent::Buffering(true)) => buffering += 1,
            Ok(AudioEvent::Error(e)) => return Err(format!("engine error: {e}")),
            Ok(AudioEvent::NoDevice) => return Err("no output device".into()),
            Ok(AudioEvent::DeviceLost) => return Err("the output device was lost".into()),
            Ok(_) => {}
            Err(_) if started.is_none() => {
                return Err(format!("no sound within {START_TIMEOUT:?}"));
            }
            Err(_) => {
                // `--seconds` is up: a pause makes the engine report its glitches.
                engine.pause();
                ended = false;
                break;
            }
        }
    }
    let played = started.map_or(Duration::ZERO, |s| s.elapsed());
    let cpu_playing = cpu_pct(cpu_at_start, cpu_time(), played);
    let position = engine.position();
    if ended {
        // The app pauses when a queue runs out; the measurement below needs the same.
        engine.pause();
    }
    // The glitch report goes out on the engine thread as it handles the pause.
    std::thread::sleep(Duration::from_millis(300));
    println!("rig: ended={ended}");
    println!("rig: played_ms={}", played.as_millis());
    println!("rig: position_ms={}", position.as_millis());
    println!("rig: buffering={buffering}");
    std::thread::sleep(PAUSED_SETTLE.saturating_sub(Duration::from_millis(300)));
    let before = cpu_time();
    std::thread::sleep(PAUSED_SPELL);
    if let Some(p) = cpu_playing {
        println!("rig: cpu_playing_pct={p}");
    }
    if let Some(p) = cpu_pct(before, cpu_time(), PAUSED_SPELL) {
        println!("rig: cpu_paused_pct={p}");
    }
    println!("rig: result=ok");
    Ok(())
}
