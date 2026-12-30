use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use featherplay_core::sync::LockExt;

use crate::Paths;

/// Numbers the temp files, so two writes of one file at once (from two threads) each
/// rename their own instead of one taking the other's.
static WRITES: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    /// The files this thread forced to the disk.
    pub(crate) static FORCED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How long the load of a file waits for another program to let go of it.
pub(crate) const PATIENCE: Duration = Duration::from_secs(1);

/// The files that couldn't be read when they were loaded: another program (a backup, sync or
/// antivirus) had them open, or, for the settings, whatever the reason. What they hold isn't
/// known, so for the rest of the run they're left as they are: `Staged::commit` and `remove`
/// pass over them.
static HELD: Mutex<Held> = Mutex::new(Held {
    files: Vec::new(),
    aside: Vec::new(),
    tell: None,
});

struct Held {
    files: Vec<PathBuf>,
    /// The files put aside in this run, and where they are now.
    aside: Vec<(PathBuf, PathBuf)>,
    tell: Option<Box<dyn FnOnce() + Send>>,
}

/// Whether `path` couldn't be read in this run, so nothing is written over it.
pub fn is_held(path: &Path) -> bool {
    HELD.lock_or_recover().files.iter().any(|f| f == path)
}

/// Where the file at `path` is kept, if this run's load put it aside.
pub(crate) fn put_aside(path: &Path) -> Option<PathBuf> {
    let held = HELD.lock_or_recover();
    let (_, aside) = held.aside.iter().rfind(|(from, _)| from == path)?;
    Some(aside.clone())
}

/// Forgets that the file at `path` was put aside: a good one took its place.
pub(crate) fn forget_aside(path: &Path) {
    let mut held = HELD.lock_or_recover();
    held.aside.retain(|(from, _)| from != path);
}

/// Lets the next write replace the file at `path`, held or not: what it holds is to go.
pub(crate) fn let_go(path: &Path) {
    HELD.lock_or_recover().files.retain(|f| f != path);
}

/// Try every copy, even when another program has one open.
pub(crate) fn remove_aside(path: &Path) -> io::Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let copies = format!("{}{BROKEN}", name.to_string_lossy());
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    let mut result = Ok(());
    for entry in entries {
        let removed = match entry {
            Ok(e) if e.file_name().to_string_lossy().starts_with(&copies) => remove(&e.path()),
            Ok(_) => continue,
            Err(e) => Err(e),
        };
        result = result.and(removed);
    }
    result
}

/// Calls `tell` once, when the first file can't be read: now, if one couldn't be already.
pub fn on_held(tell: impl FnOnce() + Send + 'static) {
    let mut held = HELD.lock_or_recover();
    if held.files.is_empty() {
        held.tell = Some(Box::new(tell));
    } else {
        drop(held);
        tell();
    }
}

fn hold(path: &Path, why: &str) {
    log::warn!(
        "{} couldn't be read ({why}); defaults used, and it's left as it is until the next start",
        path.display()
    );
    let tell = {
        let mut held = HELD.lock_or_recover();
        held.files.push(path.to_owned());
        held.tell.take()
    };
    if let Some(tell) = tell {
        tell();
    }
}

/// Whether another program has the file open, so it can be read once that lets go. Any other
/// error may last for good: waiting for it, or leaving the file alone, would lose every later
/// save as well. Only the settings are left alone then too (`Settings::load`).
pub(crate) fn held_by_another(e: &io::Error) -> bool {
    if cfg!(windows) {
        // ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION.
        matches!(e.raw_os_error(), Some(32 | 33))
    } else {
        matches!(
            e.kind(),
            io::ErrorKind::ResourceBusy
                | io::ErrorKind::WouldBlock
                | io::ErrorKind::ExecutableFileBusy
        )
    }
}

/// Removes `path` if it exists.
pub(crate) fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Removes `path`, if it's there and not held.
pub fn remove(path: &Path) -> io::Result<()> {
    if is_held(path) {
        return Ok(());
    }
    remove_if_present(path)
}

/// Writes `bytes` to `path` atomically: a temp file of its own in the same directory, then
/// a rename over the target. Creates the parent directory if needed. Two writes at once both
/// succeed; which lands last is the callers' to order.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    stage(path, true, |file| file.write_all(bytes))?.commit()
}

/// Writes a cache file as `write` does, without forcing it to the disk first. A power loss
/// can then leave it cut short or zeroed, which its reader must take for no file: JSON does,
/// anything else needs `write_sealed`. For what can be fetched again, never for settings.
pub fn write_cache(path: &Path, bytes: &[u8]) -> io::Result<()> {
    stage(path, false, |file| file.write_all(bytes))?.commit()
}

/// What a sealed file starts with: this, the length of what follows and its checksum.
const SEAL: &[u8; 4] = b"FPC1";
const SEALED: usize = SEAL.len() + 16;

/// Writes a cache file as `write` does, without forcing it to the disk first. A power loss
/// can then leave the file renamed but cut short or zeroed, so it carries its length and a
/// checksum (`read_sealed`). For what can be fetched again, never for settings.
pub fn write_sealed(path: &Path, bytes: &[u8]) -> io::Result<()> {
    stage(path, false, |file| {
        file.write_all(SEAL)?;
        file.write_all(&(bytes.len() as u64).to_le_bytes())?;
        file.write_all(&checksum(bytes).to_le_bytes())?;
        file.write_all(bytes)
    })?
    .commit()
}

/// Reads what `write_sealed` wrote, up to `limit` bytes of it: an error when the file was cut
/// short or a part of it lost. A file without the seal was written before it, when each write
/// was forced to the disk, and reads whole; one that lost its start reads as such, and only
/// decoding it can tell (a zeroed cover never decodes).
pub fn read_sealed(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = read_cache(path, limit.saturating_add(SEALED))?;
    if !bytes.starts_with(&SEAL[..bytes.len().min(SEAL.len())]) {
        return if bytes.len() > limit {
            Err(io::ErrorKind::InvalidData.into())
        } else {
            Ok(bytes)
        };
    }
    let whole = bytes.len() >= SEALED && {
        let number =
            |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or_default());
        let body = &bytes[SEALED..];
        number(4) == body.len() as u64 && number(12) == checksum(body)
    };
    if !whole {
        return Err(io::ErrorKind::InvalidData.into());
    }
    bytes.drain(..SEALED);
    Ok(bytes)
}

/// FNV-1a: no guard against a forger, which a cache needs none of, but a block that was lost
/// or zeroed changes it.
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A malformed cache file should cost at most its read budget, even if it
/// grows between the length check and the read. Callers treat an error as a miss.
pub fn read_cache(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let len = usize::try_from(file.metadata()?.len()).map_err(|_| io::ErrorKind::InvalidData)?;
    if len > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(len.saturating_add(1))
        .map_err(io::Error::other)?;
    file.take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

/// Writes `value` to `path` as JSON, atomically as `write` does, without building the text in
/// memory first.
pub fn write_json(path: &Path, value: &impl serde::Serialize) -> io::Result<()> {
    stage_json(path, true, value, None)?.commit()
}

/// Stage a list with bounded buffering. The caller can still withdraw a
/// login's permission to publish while serialization or disk sync is running.
/// Without `sync` it isn't forced to the disk, as with `write_cache`.
pub(crate) fn stage_json<'a>(
    path: &'a Path,
    sync: bool,
    value: &impl serde::Serialize,
    limit: Option<usize>,
) -> io::Result<Staged<'a>> {
    stage(path, sync, |file| {
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        serde_json::to_writer(&mut writer, value)?;
        writer.flush()?;
        if let Some(max) = limit
            && writer.get_ref().metadata()?.len() > max as u64
        {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        Ok(())
    })
}

pub(crate) struct Staged<'a> {
    path: &'a Path,
    tmp: PathBuf,
    committed: bool,
}

impl Staged<'_> {
    /// Puts the file in place. One that couldn't be read in this run stays as it is, which
    /// isn't an error: the window has said so, and trying again wouldn't change it.
    pub fn commit(mut self) -> io::Result<()> {
        if is_held(self.path) {
            return Ok(());
        }
        fs::rename(&self.tmp, self.path)?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.tmp);
        }
    }
}

fn stage(
    path: &Path,
    sync: bool,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<Staged<'_>> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent"))?;
    fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    // Only its owner can read a new file. One that takes another's place keeps its rights.
    let mut new = File::options();
    new.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);
    let (staged, mut file) = loop {
        let mut tmp_name = name.to_os_string();
        tmp_name.push(format!(
            ".{}-{}.tmp",
            std::process::id(),
            WRITES.fetch_add(1, Ordering::Relaxed)
        ));
        let tmp = dir.join(tmp_name);
        match new.open(&tmp) {
            Ok(file) => {
                break (
                    Staged {
                        path,
                        tmp,
                        committed: false,
                    },
                    file,
                );
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    #[cfg(unix)]
    if let Ok(old) = fs::metadata(path) {
        let _ = file.set_permissions(old.permissions());
    }
    write(&mut file)?;
    if sync {
        file.sync_all()?;
        #[cfg(test)]
        FORCED.set(FORCED.get() + 1);
    }
    Ok(staged)
}

/// The process that made the temp file `name` (`stage`'s `<file>.<pid>-<n>.tmp`); `None` for
/// any other name.
fn staged_by(name: &str) -> Option<u32> {
    let (file, id) = name.strip_suffix(".tmp")?.rsplit_once('.')?;
    let (pid, n) = id.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (!file.is_empty() && digits(pid) && digits(n))
        .then(|| pid.parse().ok())
        .flatten()
}

/// Removes the temp files of saves that a crash or a power cut stopped, from the folders the
/// app saves in, and returns how many. Only `stage`'s own names, only plain files, and none
/// whose process still runs. Blocking: call it off the UI thread.
pub fn remove_leftovers(paths: &Paths) -> usize {
    let (config, cache) = (&paths.config, &paths.cache);
    let folders = [
        config.clone(),
        config.join("folders"),
        config.join("stats"),
        cache.clone(),
        cache.join("library"),
        cache.join("covers"),
    ];
    let mut removed = 0;
    for entry in folders
        .iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flatten()
        .flatten()
    {
        // Of the entry itself: a link isn't followed.
        let plain = entry.file_type().is_ok_and(|t| t.is_file());
        let gone = entry
            .file_name()
            .to_str()
            .and_then(staged_by)
            .is_some_and(|pid| !featherplay_platform::process::runs(pid));
        if plain && gone && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Reads the file at `path` for a loader that falls back to defaults, with `parse`. `None`
/// when there is no file, and in two cases where the defaults must not overwrite it at the
/// next save: one that can't be read or parsed is put aside first (`set_aside`), and one that
/// another program still holds after `PATIENCE`, or that can't be put aside, is left alone for
/// this run (`HELD`).
/// `parse`'s error text goes to the log, so it says where, not what (no values).
pub fn read_or_set_aside<T>(
    path: &Path,
    parse: impl FnOnce(&[u8]) -> Result<T, String>,
) -> Option<T> {
    parse_or_set_aside(path, PATIENCE, held_by_another, || fs::read(path), parse)
}

/// `read_or_set_aside` for a file worth more `patience`, left alone after errors of its own
/// choice (`leave`), or read through a size limit.
pub(crate) fn parse_or_set_aside<T>(
    path: &Path,
    patience: Duration,
    leave: impl Fn(&io::Error) -> bool,
    read: impl Fn() -> io::Result<Vec<u8>>,
    parse: impl FnOnce(&[u8]) -> Result<T, String>,
) -> Option<T> {
    let bytes = read_with_patience(path, patience, leave, read)?;
    let why = match bytes {
        Ok(bytes) => match parse(&bytes) {
            Ok(value) => return Some(value),
            Err(why) => why,
        },
        Err(e) => format!("unreadable: {e}"),
    };
    match set_aside(path, &why) {
        Some(aside) => HELD.lock_or_recover().aside.push((path.to_owned(), aside)),
        None => hold(path, &why),
    }
    None
}

/// A missing or held file has no value for this run. The caller decides
/// what to do with damaged data, which may be too private to put aside.
pub(crate) fn read_with_patience(
    path: &Path,
    patience: Duration,
    leave: impl Fn(&io::Error) -> bool,
    read: impl Fn() -> io::Result<Vec<u8>>,
) -> Option<io::Result<Vec<u8>>> {
    if is_held(path) {
        // A second load in this run goes the way of the first, even if the file is free by now.
        return None;
    }
    let until = Instant::now() + patience;
    loop {
        match read() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Err(e) if leave(&e) => {
                if Instant::now() >= until {
                    hold(path, &e.to_string());
                    return None;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            read => return Some(read),
        }
    }
}

/// What `set_aside` adds to a file's name, before the date.
const BROKEN: &str = ".broken-";

/// Moves a file its loader couldn't use to `<name>.broken-<UTC date>-<time>` next to it
/// (copied when it can't be moved), and logs why and where. The new name, if it went.
pub fn set_aside(path: &Path, why: &str) -> Option<PathBuf> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (y, m, d) = crate::stats::civil(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    let mut name = path.file_name()?.to_os_string();
    name.push(format!(
        "{BROKEN}{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        t / 3600,
        t / 60 % 60,
        t % 60
    ));
    let aside = path.with_file_name(name);
    let moved = fs::rename(path, &aside).or_else(|_| fs::copy(path, &aside).map(drop));
    match moved {
        Ok(()) => {
            log::warn!(
                "{} couldn't be loaded ({why}); kept as {}, defaults used",
                path.display(),
                aside.display()
            );
            Some(aside)
        }
        Err(e) => {
            log::warn!(
                "{} couldn't be loaded ({why}), nor kept aside ({e}); defaults used",
                path.display()
            );
            None
        }
    }
}
