//! File operations for public covers, on the blocking pool.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use featherplay_store::{read_sealed, write_sealed};
use image::RgbaImage;
use sha2::{Digest, Sha256};

use crate::art::load::{Crop, MAX_BYTES, decode_crop};

const DISK_CAP: u64 = 200 * 1024 * 1024;
const REFRESH: Duration = Duration::from_secs(12 * 60 * 60);
const MAX_REPAIRS: usize = 256;

#[derive(Default)]
pub(super) struct Cache(Mutex<Index>);

#[derive(Default)]
struct Index {
    size: Option<u64>,
    // Hashed filenames only. A successful write leaves the name here but
    // clears its ticket, so normal eviction can still lead to a download.
    repairs: HashMap<OsString, Option<Arc<Repair>>>,
}

#[derive(Default)]
pub(super) struct Repair(AtomicBool);

impl Repair {
    /// A failed save can be retried. Only bad replacement bytes exhaust the repair.
    pub(super) fn decode_failed(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub(super) fn exhausted(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

pub(super) enum Read {
    Hit(RgbaImage, Vec<u8>),
    Miss,
    Repair(Arc<Repair>),
    Refused,
}

impl Cache {
    /// Leave existing files and all repairs to the tile that will decode them.
    pub(super) fn missing(&self, path: &Path) -> bool {
        if !matches!(path.try_exists(), Ok(false)) {
            return false;
        }
        let index = self.0.lock().unwrap_or_else(|e| e.into_inner());
        path.file_name()
            .is_some_and(|name| !index.repairs.contains_key(name))
    }

    pub(super) fn read(&self, path: &Path, edge: u32, crop: Crop) -> Read {
        match read_sealed(path, MAX_BYTES) {
            Ok(bytes) => {
                if let Some(decoded) = decode_crop(&bytes, edge, crop) {
                    touch(path);
                    return Read::Hit(decoded, bytes);
                }
                self.damaged(path, Some(&bytes))
            }
            Err(e) if e.kind() == ErrorKind::InvalidData => self.damaged(path, None),
            Err(_) => {
                let index = self.0.lock().unwrap_or_else(|e| e.into_inner());
                match path.file_name().and_then(|name| index.repairs.get(name)) {
                    Some(Some(ticket)) if ticket.exhausted() => Read::Refused,
                    Some(Some(ticket)) => Read::Repair(ticket.clone()),
                    _ => Read::Miss,
                }
            }
        }
    }

    fn damaged(&self, path: &Path, bad: Option<&[u8]>) -> Read {
        let Some(name) = path.file_name() else {
            return Read::Refused;
        };
        let mut index = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(Some(ticket)) = index.repairs.get(name) {
            return if ticket.exhausted() {
                Read::Refused
            } else {
                Read::Repair(ticket.clone())
            };
        }
        // Decoding runs without the lock. A different crop could already have
        // saved good bytes, so compare again under the writer's lock.
        let unchanged = match read_sealed(path, MAX_BYTES) {
            Ok(current) => bad == Some(current.as_slice()),
            Err(e) => bad.is_none() && e.kind() == ErrorKind::InvalidData,
        };
        if !unchanged {
            // Both crops joined the same transfer before reading the file.
            return Read::Miss;
        }
        if index.repairs.contains_key(name) || index.repairs.len() >= MAX_REPAIRS {
            return Read::Refused;
        }
        let len = fs::symlink_metadata(path).ok().map(|m| m.len());
        if fs::remove_file(path).is_ok() {
            index.size = index
                .size
                .zip(len)
                .map(|(total, n)| total.saturating_sub(n));
        }
        let ticket = Arc::new(Repair::default());
        index.repairs.insert(name.to_owned(), Some(ticket.clone()));
        Read::Repair(ticket)
    }

    pub(super) fn write(&self, path: &Path, bytes: &[u8]) {
        let Some(dir) = path.parent() else { return };
        let mut index = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // The scan counts whole files, including the seal. A replacement
        // contributes only the difference, even for an old unsealed file.
        let rest = index
            .size
            .and_then(|total| match fs::symlink_metadata(path) {
                Ok(old) => total.checked_sub(old.len()),
                Err(e) if e.kind() == ErrorKind::NotFound => Some(total),
                Err(_) => None,
            });
        // A cover can be fetched again, so it isn't forced to the disk: one a
        // power loss cut short reads as a miss.
        if write_sealed(path, bytes).is_err() {
            return;
        }
        if let Some(name) = path.file_name()
            && let Some(ticket) = index.repairs.get_mut(name)
        {
            *ticket = None;
        }
        if let Some(rest) = rest
            && let Ok(new) = fs::symlink_metadata(path)
            && let Some(size) = rest.checked_add(new.len())
            && size <= DISK_CAP
        {
            index.size = Some(size);
            return;
        }
        index.size = prune(dir);
    }
}

// Keep the names used by the existing cache.
pub(super) fn file_name(url: &str) -> String {
    let digest = Sha256::digest(url.as_bytes());
    let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("{hex}.img")
}

fn touch(path: &Path) {
    if let Ok(time) = fs::metadata(path).and_then(|m| m.modified())
        && time.elapsed().is_ok_and(|age| age >= REFRESH)
        && let Ok(file) = fs::OpenOptions::new().write(true).open(path)
    {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn prune(dir: &Path) -> Option<u64> {
    let mut files = Vec::<(SystemTime, u64, PathBuf)>::new();
    let mut size = 0u64;
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name();
        let Some(hash) = name.to_str().and_then(|s| s.strip_suffix(".img")) else {
            continue;
        };
        if hash.len() != 32 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_file() {
            size = size.saturating_add(meta.len());
            files.push((
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                meta.len(),
                entry.path(),
            ));
        }
    }
    if size > DISK_CAP {
        files.sort_unstable_by_key(|file| file.0);
        for (_, bytes, path) in files {
            if fs::remove_file(path).is_ok() {
                size -= bytes;
            }
            if size <= DISK_CAP / 10 * 9 {
                break;
            }
        }
    }
    Some(size)
}

#[test]
fn cache_size_tracks_sealed_files_including_replacements_and_removals() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::default();
    let a = dir.path().join(file_name("one"));
    let b = dir.path().join(file_name("two"));
    let check = || assert_eq!(cache.0.lock().unwrap().size, prune(dir.path()));
    cache.write(&a, b"abcd");
    cache.write(&b, b"efgh");
    check();
    cache.write(&a, b"abcd");
    check();
    cache.write(&a, b"changed");
    check();
    assert!(matches!(cache.read(&a, 120, Crop::Square), Read::Repair(_)));
    check();
}

#[test]
fn a_broken_entry_gets_one_repair_without_touching_its_neighbour() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::default();
    let path = dir.path().join(file_name("one"));
    let other = dir.path().join(file_name("two"));
    cache.write(&path, b"broken");
    cache.write(&other, b"untouched");
    assert_eq!(read_sealed(&path, MAX_BYTES).unwrap(), b"broken");
    let Read::Repair(first) = cache.read(&path, 120, Crop::Square) else {
        panic!("no attempt to replace the broken file");
    };
    assert!(!path.exists());
    assert_eq!(read_sealed(&other, MAX_BYTES).unwrap(), b"untouched");
    let Read::Repair(second) = cache.read(&path, 120, Crop::Video) else {
        panic!("second crop missed the repair");
    };
    assert!(!first.exhausted());
    assert!(!second.exhausted());
    first.decode_failed();
    assert!(second.exhausted(), "two decodes for one failed repair");
    assert!(matches!(cache.read(&path, 120, Crop::Video), Read::Refused));
    let missing = dir.path().join(file_name("missing"));
    assert!(matches!(cache.read(&missing, 120, Crop::Video), Read::Miss));

    cache.write(&path, b"broken again");
    assert!(matches!(cache.read(&path, 120, Crop::Video), Read::Refused));
    assert_eq!(read_sealed(&path, MAX_BYTES).unwrap(), b"broken again");

    let mut image = std::io::Cursor::new(Vec::new());
    RgbaImage::new(32, 32)
        .write_to(&mut image, image::ImageFormat::Png)
        .unwrap();
    cache.write(&path, image.get_ref());
    let Read::Hit(pixels, bytes) = cache.read(&path, 120, Crop::Square) else {
        panic!("lost a good replacement");
    };
    assert_eq!(pixels.dimensions(), (32, 32));
    assert_eq!(bytes, image.into_inner());

    // Another read decoded old bytes while a writer replaced them.
    assert!(matches!(
        cache.damaged(&path, Some(b"broken again")),
        Read::Miss
    ));
    cache.write(&other, &bytes);
    assert!(matches!(
        cache.damaged(&other, Some(b"untouched")),
        Read::Miss
    ));
    assert_eq!(read_sealed(&other, MAX_BYTES).unwrap(), bytes);
}
