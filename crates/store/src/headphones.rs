//! Saved headphone correction choices per local sound output: `{config}/headphones.json`.
//!
//! Kept local to this computer (never exported in the portable settings file, because output
//! keys name this computer's hardware and a chosen model belongs to that output). Read
//! leniently entry by entry: malformed entries are skipped while valid sibling outputs
//! survive; non-JSON or oversized files are set aside without crashing.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{Paths, atomic};

const VERSION: u32 = 1;
/// Maximum outputs remembered on disk.
pub const MAX_OUTPUTS: usize = 128;
/// Fits 128 entries even with six fully escaped 512-byte fields each.
const MAX_FILE_BYTES: usize = 1024 * 1024;
/// Maximum UTF-8 byte length for any saved string field or output key.
const MAX_STR_LEN: usize = 512;

/// Remembered headphone model, curve, strength and persistent on/off state for one local
/// sound output. `Original`/`Tuned` comparison is session-only and never stored here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedHeadphoneProfile {
    pub vendor: String,
    pub model: String,
    pub author: String,
    pub details: String,
    /// Deterministic curve identifier that survives model/curve re-indexing in newer lists.
    pub curve_id: String,
    /// Correction strength in `0..=100` percent.
    pub strength: u8,
    /// Persistent on/off switch for this output.
    pub enabled: bool,
}

#[derive(Serialize)]
struct File<'a> {
    version: u32,
    outputs: &'a BTreeMap<String, SavedHeadphoneProfile>,
}

// A future file may have a completely different shape, including its outputs.
#[derive(Deserialize)]
struct Header {
    #[serde(default)]
    version: u64,
}

fn newer(bytes: &[u8]) -> bool {
    serde_json::from_slice::<Header>(bytes).is_ok_and(|h| h.version > u64::from(VERSION))
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(default)]
    outputs: BTreeMap<String, serde_json::Value>,
}

/// All remembered per-output headphone choices on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadphoneProfiles {
    path: PathBuf,
    newer_file: bool,
    pub outputs: BTreeMap<String, SavedHeadphoneProfile>,
}

impl HeadphoneProfiles {
    /// Loads `{config}/headphones.json`. Missing files return an empty map without touching
    /// disk; corrupt files are set aside; held files are left untouched for this run.
    pub fn load(paths: &Paths) -> Self {
        let path = paths.config.join("headphones.json");
        let mut newer_file = false;
        let outputs = atomic::parse_or_set_aside(
            &path,
            atomic::PATIENCE,
            atomic::held_by_another,
            || atomic::read_cache(&path, MAX_FILE_BYTES),
            |bytes| {
                newer_file = newer(bytes);
                if newer_file {
                    Ok(BTreeMap::new())
                } else {
                    read_outputs(bytes)
                }
            },
        )
        .unwrap_or_default();
        Self {
            path,
            newer_file,
            outputs,
        }
    }

    pub fn newer_file(&self) -> bool {
        self.newer_file
    }

    /// Empty profile set backed by `paths` (for tests or fresh state).
    pub fn empty(paths: &Paths) -> Self {
        Self {
            path: paths.config.join("headphones.json"),
            newer_file: false,
            outputs: BTreeMap::new(),
        }
    }

    /// Atomically writes the saved profiles, or removes the file when no output has a choice.
    pub fn save(&self) -> io::Result<()> {
        // The ordered writer may hold a copy made before the file was replaced.
        if self.newer_file
            || match atomic::read_cache(&self.path, MAX_FILE_BYTES) {
                Ok(bytes) => newer(&bytes),
                Err(e) if e.kind() == io::ErrorKind::NotFound => false,
                Err(e) => return Err(e),
            }
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "newer headphone file",
            ));
        }
        if self.outputs.is_empty() {
            return atomic::remove(&self.path);
        }
        atomic::write(&self.path, &write(&self.outputs))
    }

    pub fn is_empty(&self) -> bool {
        self.outputs.is_empty()
    }

    pub fn get(&self, output_key: &str) -> Option<&SavedHeadphoneProfile> {
        self.outputs.get(output_key)
    }

    /// Rejects invalid entries or a full list without evicting another device's choice.
    pub fn set(&mut self, output_key: String, mut profile: SavedHeadphoneProfile) -> bool {
        if self.newer_file
            || !valid_text(&output_key, false)
            || !valid_text(&profile.vendor, false)
            || !valid_text(&profile.model, false)
            || !valid_text(&profile.author, false)
            || !valid_text(&profile.details, true)
            || !valid_text(&profile.curve_id, false)
        {
            return false;
        }
        if self.outputs.len() >= MAX_OUTPUTS && !self.outputs.contains_key(&output_key) {
            return false;
        }
        profile.strength = profile.strength.min(100);
        self.outputs.insert(output_key, profile);
        true
    }

    pub fn remove(&mut self, output_key: &str) -> bool {
        !self.newer_file && self.outputs.remove(output_key).is_some()
    }
}

fn valid_text(s: &str, allow_empty: bool) -> bool {
    (allow_empty || !s.trim().is_empty())
        && s.len() <= MAX_STR_LEN
        && !s.chars().any(char::is_control)
}

/// Serialises `outputs` (up to `MAX_OUTPUTS`) as JSON bytes.
pub fn write(outputs: &BTreeMap<String, SavedHeadphoneProfile>) -> Vec<u8> {
    if outputs.len() <= MAX_OUTPUTS {
        return serde_json::to_vec_pretty(&File {
            version: VERSION,
            outputs,
        })
        .unwrap_or_default();
    }
    let capped: BTreeMap<String, SavedHeadphoneProfile> = outputs
        .iter()
        .take(MAX_OUTPUTS)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    serde_json::to_vec_pretty(&File {
        version: VERSION,
        outputs: &capped,
    })
    .unwrap_or_default()
}

/// Parses `headphones.json` bytes, skipping invalid per-output entries and rejecting
/// non-JSON, non-object or oversized payloads.
pub fn read(bytes: &[u8]) -> Result<BTreeMap<String, SavedHeadphoneProfile>, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err("file exceeds size limit".into());
    }
    if newer(bytes) {
        return Err("newer headphone file".into());
    }
    read_outputs(bytes)
}

fn read_outputs(bytes: &[u8]) -> Result<BTreeMap<String, SavedHeadphoneProfile>, String> {
    let raw: RawFile = serde_json::from_slice(bytes).map_err(|e| crate::json_where(&e))?;
    let mut out = BTreeMap::new();
    for (key, value) in raw.outputs {
        if out.len() >= MAX_OUTPUTS {
            break;
        }
        if !valid_text(&key, false) {
            continue;
        }
        let Some(profile) = parse_entry(&value) else {
            continue;
        };
        out.insert(key, profile);
    }
    Ok(out)
}

fn parse_entry(value: &serde_json::Value) -> Option<SavedHeadphoneProfile> {
    let obj = value.as_object()?;
    let get_str = |field: &str, allow_empty: bool| -> Option<String> {
        let s = obj.get(field)?.as_str()?;
        valid_text(s, allow_empty).then(|| s.to_owned())
    };
    let vendor = get_str("vendor", false)?;
    let model = get_str("model", false)?;
    let author = get_str("author", false)?;
    let details = match obj.get("details") {
        Some(v) => {
            let s = v.as_str()?;
            valid_text(s, true).then(|| s.to_owned())?
        }
        None => String::new(),
    };
    let curve_id = get_str("curve_id", false)?;
    let strength = match obj.get("strength") {
        None => 100,
        Some(v) => {
            let n = v.as_i64()?;
            n.clamp(0, 100) as u8
        }
    };
    let enabled = match obj.get("enabled") {
        None => true,
        Some(v) => v.as_bool()?,
    };
    Some(SavedHeadphoneProfile {
        vendor,
        model,
        author,
        details,
        curve_id,
        strength,
        enabled,
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn sample(vendor: &str, model: &str, curve_id: &str, strength: u8) -> SavedHeadphoneProfile {
        SavedHeadphoneProfile {
            vendor: vendor.into(),
            model: model.into(),
            author: "oratory1990".into(),
            details: "Harman Target".into(),
            curve_id: curve_id.into(),
            strength,
            enabled: true,
        }
    }

    #[test]
    fn newer_headphones_file_survives_an_edit_and_an_empty_save() {
        let home = std::env::temp_dir().join(format!("fp-hp-newer-{}", std::process::id()));
        let paths = Paths::from_home(&home);
        std::fs::create_dir_all(&paths.config).unwrap();
        let path = paths.config.join("headphones.json");
        for bytes in [
            br#"{"version":2,"choices":["new"]}"#.as_slice(),
            br#"{"version":999,"outputs":["new"]}"#,
        ] {
            std::fs::write(&path, bytes).unwrap();
            let mut profiles = HeadphoneProfiles::load(&paths);
            assert!(read(bytes).is_err());
            assert!(profiles.newer_file());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            assert!(HeadphoneProfiles::empty(&paths).save().is_err());
            assert!(!profiles.set("dac".into(), sample("A", "B", "C", 100)));
            assert!(profiles.save().is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn partial_corruption_keeps_valid_sibling_outputs() {
        let raw = br#"{
            "version": 1,
            "outputs": {
                "dac-1": {
                    "vendor": "Beyerdynamic",
                    "model": "DT 900 Pro X",
                    "author": "oratory1990",
                    "details": "Harman Target",
                    "curve_id": "0123456789abcdef",
                    "strength": 150,
                    "enabled": true
                },
                "broken-type": {
                    "vendor": 42,
                    "model": "Oops"
                },
                "bad-strength": {
                    "vendor": "Sony",
                    "model": "WH-1000XM4",
                    "author": "oratory1990",
                    "details": "Harman Target",
                    "curve_id": "fedcba9876543210",
                    "strength": "loud",
                    "enabled": true
                },
                "": {
                    "vendor": "Apple",
                    "model": "AirPods Pro 2",
                    "author": "AutoEQ",
                    "details": "Measured by crinacle",
                    "curve_id": "aaaaaaaaaaaaaaaa",
                    "strength": 80,
                    "enabled": false
                }
            }
        }"#;
        let parsed = read(raw).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            parsed["dac-1"],
            sample("Beyerdynamic", "DT 900 Pro X", "0123456789abcdef", 100)
        );
    }

    #[test]
    fn full_list_roundtrips_and_only_accepts_updates() {
        let mut profiles = HeadphoneProfiles {
            path: PathBuf::new(),
            newer_file: false,
            outputs: BTreeMap::new(),
        };
        let long = "\"".repeat(MAX_STR_LEN);
        let entry = sample(&long, &long, &long, 50);
        for i in 0..MAX_OUTPUTS {
            assert!(profiles.set(i.to_string(), entry.clone()));
        }
        assert!(!profiles.set("extra".into(), entry));
        assert!(profiles.set("0".into(), sample("A", "B", "C", 100)));
        assert_eq!(read(&write(&profiles.outputs)).unwrap(), profiles.outputs);
    }

    #[test]
    fn portable_settings_export_leaves_outputs_and_headphones_out() {
        let settings = crate::Settings {
            output_device: Some("USB DAC (Personal)".into()),
            ..crate::Settings::default()
        };
        let file = crate::portable::File::capture(&settings);
        assert!(file.omitted());
        let dir = std::env::temp_dir().join(format!("fp-hp-export-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join("export.json");
        file.write(&out).unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!text.contains("USB DAC"), "{text}");
        assert!(!text.contains("headphone"), "{text}");
        assert!(!text.contains("\"output_device\""), "{text}");
    }

    fn clean_string(min: usize, max: usize) -> impl Strategy<Value = String> {
        proptest::collection::vec(0x21u8..=0x7Eu8, min..=max)
            .prop_map(|bytes| String::from_utf8(bytes).unwrap())
    }

    fn profile_strategy() -> impl Strategy<Value = SavedHeadphoneProfile> {
        (
            clean_string(1, 32),
            clean_string(1, 32),
            clean_string(1, 24),
            clean_string(0, 48),
            clean_string(1, 32),
            0u8..=100u8,
            any::<bool>(),
        )
            .prop_map(
                |(vendor, model, author, details, curve_id, strength, enabled)| {
                    SavedHeadphoneProfile {
                        vendor,
                        model,
                        author,
                        details,
                        curve_id,
                        strength,
                        enabled,
                    }
                },
            )
    }

    proptest! {
        #[test]
        fn unknown_versions_are_never_valid_profiles(version in u64::from(VERSION) + 1..=u64::MAX) {
            let bytes = format!(r#"{{"version":{version},"outputs":{{}}}}"#);
            prop_assert!(read(bytes.as_bytes()).is_err());
        }

        #[test]
        fn valid_profiles_roundtrip_exactly(
            outputs in proptest::collection::btree_map(
                clean_string(1, 48),
                profile_strategy(),
                0..20
            )
        ) {
            let bytes = write(&outputs);
            let decoded = read(&bytes).expect("valid serialized profiles must parse");
            prop_assert_eq!(decoded, outputs);
        }

        #[test]
        fn hostile_bytes_never_panic_and_satisfy_invariants(
            bytes in proptest::collection::vec(any::<u8>(), 0..4096)
        ) {
            if let Ok(outputs) = read(&bytes) {
                prop_assert!(outputs.len() <= MAX_OUTPUTS);
                for (key, profile) in &outputs {
                    prop_assert!(valid_text(key, false));
                    prop_assert!(valid_text(&profile.vendor, false));
                    prop_assert!(valid_text(&profile.model, false));
                    prop_assert!(valid_text(&profile.author, false));
                    prop_assert!(valid_text(&profile.details, true));
                    prop_assert!(valid_text(&profile.curve_id, false));
                    prop_assert!(profile.strength <= 100);
                }
            }
        }
    }
}
