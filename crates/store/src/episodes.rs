//! Local podcast resume points, kept apart from the last queue and the play log.

use std::{fs, io};

use featherplay_core::player::EpisodeMarks;

use crate::{Paths, atomic};

const LIMIT: usize = 512 * 1024;

pub fn load(paths: &Paths) -> EpisodeMarks {
    load_with_cleanup(paths).0
}

/// Old versions could leave damaged copies with titles and account keys.
/// A sign-out marker also means the last write may have been interrupted.
pub fn load_with_cleanup(paths: &Paths) -> (EpisodeMarks, io::Result<()>) {
    let path = paths.config.join("episodes.json");
    let cleanup = atomic::remove_aside(&path);
    // Even 256 entries of the longest accepted, fully escaped keys fit this limit.
    let bytes = atomic::read_with_patience(
        &path,
        atomic::PATIENCE,
        |e| e.kind() != io::ErrorKind::InvalidData,
        || atomic::read_cache(&path, LIMIT),
    );
    // EpisodeMarks already skips bad rows and keeps positions with a bad card.
    // Only an oversized file or a broken list loses the whole set.
    let marks = match bytes {
        None => Some(EpisodeMarks::default()),
        Some(data) => data.ok().and_then(|b| serde_json::from_slice(&b).ok()),
    };
    let damaged = marks.is_none();
    let mut marks = marks.unwrap_or_default();
    let invalid = paths.config.join("episodes.invalid").try_exists();
    if !matches!(invalid, Ok(false)) {
        marks.forget_signed_in();
    }
    let repaired = invalid.and_then(|signed_out| {
        if damaged || signed_out {
            save(&marks, paths)?;
        }
        Ok(())
    });
    (marks, cleanup.and(repaired))
}

pub fn save(marks: &EpisodeMarks, paths: &Paths) -> io::Result<()> {
    let path = paths.config.join("episodes.json");
    if atomic::is_held(&path) {
        // A held file keeps its marker. Sign-out must say what was left.
        if paths.config.join("episodes.invalid").try_exists()? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        return Ok(());
    }
    let mut bytes = serde_json::to_vec(marks).map_err(io::Error::other)?;
    if bytes.len() > LIMIT {
        let mut compact = marks.clone();
        let mut keep = 1_000;
        loop {
            compact.compact(keep);
            bytes = serde_json::to_vec(&compact).map_err(io::Error::other)?;
            if bytes.len() <= LIMIT {
                break;
            }
            // Longest possible escaped offset keys fit even with all 256 slots full.
            if keep == 0 {
                return Err(io::Error::other("episode file too large"));
            }
            keep /= 2;
        }
    }
    atomic::write(&path, &bytes)?;
    remove(&paths.config.join("episodes.invalid"))
}

/// On sign-out, ignore signed-in positions even if the next write is interrupted.
pub fn invalidate(paths: &Paths) -> io::Result<()> {
    let path = paths.config.join("episodes.json");
    let marker = paths.config.join("episodes.invalid");
    let result = if path.try_exists().unwrap_or(true) && !marker.try_exists().unwrap_or(false) {
        atomic::write(&marker, b"").or_else(|_| remove(&path))
    } else {
        Ok(())
    };
    result.and(atomic::remove_aside(&path))
}

fn remove(path: &std::path::Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static CASE: AtomicU64 = AtomicU64::new(0);

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]
        #[test]
        fn episodes_load_handles_hostile_bytes_and_roundtrips_saved_marks(
            bytes in prop::collection::vec(any::<u8>(), 0..4096),
            at in 1u64..=604_800_000,
        ) {
            let root = std::env::var_os("FEATHERPLAY_HOME").map_or_else(
                || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp"),
                PathBuf::from,
            );
            let n = CASE.fetch_add(1, Ordering::Relaxed);
            let root = root.join(format!("episodes-prop-{}-{n}", std::process::id()));
            let p = Paths {
                config: root.join("config"),
                cache: root.join("cache"),
                state: root.join("state"),
            };
            fs::create_dir_all(&p.config).unwrap();
            fs::write(p.config.join("episodes.json"), &bytes).unwrap();
            let marks = load(&p);
            save(&marks, &p).unwrap();
            let reloaded = load(&p);

            // A later unreadable row must not supersede a usable position.
            let rows = serde_json::json!([
                {"owner":"2","id":"a","position_ms":at,"card":bytes},
                {"owner":"2","id":"a","position_ms":bytes},
            ]);
            fs::write(p.config.join("episodes.json"), serde_json::to_vec(&rows).unwrap()).unwrap();
            let progress = load(&p).progress("2");
            let _ = fs::remove_dir_all(&root);
            prop_assert_eq!(reloaded, marks);
            let id = featherplay_core::model::TrackId("a".into());
            prop_assert_eq!(progress.position(&id), Some(std::time::Duration::from_millis(at)));
        }
    }
}
