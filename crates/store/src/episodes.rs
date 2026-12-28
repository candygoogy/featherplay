//! Local podcast resume points, kept apart from the last queue and the play log.

use std::{fs, io};

use featherplay_core::player::EpisodeMarks;

use crate::{Paths, atomic, json_where};

pub fn load(paths: &Paths) -> EpisodeMarks {
    let path = paths.config.join("episodes.json");
    // Even 256 entries of the longest accepted, fully escaped keys fit this limit.
    let read = || atomic::read_cache(&path, 512 * 1024);
    let mut marks: EpisodeMarks = atomic::parse_or_set_aside(
        &path,
        atomic::PATIENCE,
        atomic::held_by_another,
        read,
        |bytes| serde_json::from_slice(bytes).map_err(|e| json_where(&e)),
    )
    .unwrap_or_default();
    if paths
        .config
        .join("episodes.invalid")
        .try_exists()
        .unwrap_or(true)
    {
        marks.forget_signed_in();
    }
    marks
}

pub fn save(marks: &EpisodeMarks, paths: &Paths) -> io::Result<()> {
    let path = paths.config.join("episodes.json");
    if atomic::is_held(&path) {
        // The file keeps the marks it had, so a marker against them stays too.
        return Ok(());
    }
    let mut bytes = serde_json::to_vec(marks).map_err(io::Error::other)?;
    if bytes.len() > 512 * 1024 {
        let mut compact = marks.clone();
        let mut keep = 1_000;
        loop {
            compact.compact(keep);
            bytes = serde_json::to_vec(&compact).map_err(io::Error::other)?;
            if bytes.len() <= 512 * 1024 {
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
    if path.try_exists().is_ok_and(|exists| !exists) {
        return Ok(());
    }
    let marker = paths.config.join("episodes.invalid");
    if marker.try_exists().unwrap_or(false) {
        return Ok(());
    }
    atomic::write(&marker, b"").or_else(|_| remove(&path))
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
