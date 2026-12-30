//! Per-account playlist folders in `{config}/folders/<owner>.json`.
//!
//! One level only; a playlist belongs to at most one folder per account. Damaged or oversized
//! files are set aside (`.broken-*`) and start empty; newer versions stay untouched and read-only.
//! Exceeding [`MAX_BYTES`] on edit or save is refused, never truncated.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use featherplay_core::sync::LockExt;
use std::path::PathBuf;
use std::{fs, io};

use serde::{Deserialize, Serialize};

use crate::{Paths, atomic};

const FORMAT: &str = "featherplay-folders";
pub const VERSION: u32 = 1;
pub const MAX_BYTES: usize = 256 * 1024;
pub const MAX_NAME_CHARS: usize = 150;
pub const MAX_ID_LEN: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FolderId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Folder {
    pub id: FolderId,
    pub name: String,
    pub open: bool,
    pub playlists: Vec<String>,
}

/// Folder names and bare playlist IDs only, for opt-in portable settings files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableFolder {
    pub name: String,
    pub playlists: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    EmptyName,
    InvalidName,
    InvalidPlaylist,
    NotFound,
    TooLarge,
    Damaged,
    Newer,
    Held,
    Read,
    Write,
    SignedOut,
    NotReady,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountFolders {
    next_id: u64,
    folders: Vec<Folder>,
}

impl Default for AccountFolders {
    fn default() -> Self {
        Self {
            next_id: 1,
            folders: Vec::new(),
        }
    }
}

/// Projected layout for sidebar (with pins) or Library (empty pins).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub pinned: Vec<String>,
    pub folders: Vec<Folder>,
    pub unfoldered: Vec<String>,
}

/// Planned non-deleting merge of portable folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPlan {
    pub merged: AccountFolders,
    pub added_folders: usize,
    pub added_playlists: usize,
    base: AccountFolders,
    imported: Vec<PortableFolder>,
}

impl ImportPlan {
    /// Does this proposal still describe the collection it was reviewed against?
    pub fn based_on(&self, current: &AccountFolders) -> bool {
        &self.base == current
    }

    /// Original file entries, for a fresh review after a local change.
    pub fn imported(&self) -> &[PortableFolder] {
        &self.imported
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileDoc {
    format: String,
    version: u32,
    next_id: u64,
    folders: Vec<Folder>,
}

/// Strips the `VL` browse prefix, matching `featherplay_ytm::convert::bare_playlist_id`.
pub fn bare_playlist_id(id: &str) -> &str {
    id.strip_prefix("VL").unwrap_or(id)
}

fn check_name(raw: &str, canonical: bool) -> Result<String, Error> {
    let err = |e| if canonical { Error::Damaged } else { e };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Err(err(Error::EmptyName))
    } else if (canonical && trimmed != raw)
        || trimmed.chars().count() > MAX_NAME_CHARS
        || trimmed.chars().any(char::is_control)
    {
        Err(err(Error::InvalidName))
    } else {
        Ok(trimmed.to_owned())
    }
}

/// Whether a playlist can have a local folder (excludes automatic lists).
pub fn accepts_playlist(id: &str) -> bool {
    check_playlist_id(id, false).is_ok()
}

fn check_playlist_id(raw: &str, canonical: bool) -> Result<&str, Error> {
    let bare = bare_playlist_id(raw);
    let ok = (!canonical || bare == raw)
        && (1..=MAX_ID_LEN).contains(&bare.len())
        && !bare.chars().any(|c| c.is_control() || c.is_whitespace())
        && !matches!(bare, "LM" | "LL" | "RDPN" | "SE")
        && !(bare.starts_with("MPSP") && bare.len() > 4);
    ok.then_some(bare).ok_or(if canonical {
        Error::Damaged
    } else {
        Error::InvalidPlaylist
    })
}

fn valid_slug(s: &str, max: usize) -> bool {
    (1..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub fn valid_owner(owner: &str) -> bool {
    valid_slug(owner, 128)
}

fn validate_entries<'a>(
    entries: impl IntoIterator<Item = (Option<&'a str>, &'a str, &'a [String])>,
) -> Result<(), Error> {
    let (mut seen_folders, mut seen_playlists) = (HashSet::new(), HashSet::new());
    for (id, name, playlists) in entries {
        if id.is_some_and(|id| !valid_slug(id, 64) || !seen_folders.insert(id)) {
            return Err(Error::Damaged);
        }
        check_name(name, true)?;
        for playlist in playlists {
            if !seen_playlists.insert(check_playlist_id(playlist, true)?) {
                return Err(Error::Damaged);
            }
        }
    }
    Ok(())
}

pub fn validate_portable(folders: &[PortableFolder]) -> Result<(), Error> {
    validate_entries(
        folders
            .iter()
            .map(|f| (None, f.name.as_str(), f.playlists.as_slice())),
    )
}

fn take_unseen(ids: &[String], seen: &mut HashSet<String>) -> Vec<String> {
    ids.iter()
        .filter(|id| seen.insert(bare_playlist_id(id).to_owned()))
        .cloned()
        .collect()
}

impl AccountFolders {
    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }
    pub fn len(&self) -> usize {
        self.folders.len()
    }
    pub fn folder(&self, id: &FolderId) -> Option<&Folder> {
        self.folders.iter().find(|f| &f.id == id)
    }
    pub fn folder_of(&self, playlist_id: &str) -> Option<&FolderId> {
        let bare = bare_playlist_id(playlist_id);
        self.folders
            .iter()
            .find(|f| f.playlists.iter().any(|p| p == bare))
            .map(|f| &f.id)
    }
    fn index(&self, id: &FolderId) -> Result<usize, Error> {
        self.folders
            .iter()
            .position(|f| &f.id == id)
            .ok_or(Error::NotFound)
    }

    pub fn validate(&self) -> Result<(), Error> {
        if self.next_id == 0 {
            return Err(Error::Damaged);
        }
        validate_entries(self.folders.iter().map(|f| {
            (
                Some(f.id.0.as_str()),
                f.name.as_str(),
                f.playlists.as_slice(),
            )
        }))
    }

    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let doc = FileDoc {
            format: FORMAT.to_owned(),
            version: VERSION,
            next_id: self.next_id,
            folders: self.folders.clone(),
        };
        let bytes = serde_json::to_vec(&doc).map_err(|_| Error::Write)?;
        (bytes.len() <= MAX_BYTES)
            .then_some(bytes)
            .ok_or(Error::TooLarge)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_BYTES {
            return Err(Error::TooLarge);
        }
        let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Error::Damaged)?;
        let obj = raw.as_object().ok_or(Error::Damaged)?;
        if obj.get("format").and_then(serde_json::Value::as_str) != Some(FORMAT) {
            return Err(Error::Damaged);
        }
        match obj.get("version").and_then(serde_json::Value::as_u64) {
            Some(v) if v > u64::from(VERSION) => return Err(Error::Newer),
            Some(v) if v == u64::from(VERSION) => {}
            _ => return Err(Error::Damaged),
        }
        let doc: FileDoc = serde_json::from_slice(bytes).map_err(|_| Error::Damaged)?;
        let folders = Self {
            next_id: doc.next_id,
            folders: doc.folders,
        };
        folders.validate()?;
        Ok(folders)
    }

    fn alloc_id(&mut self) -> FolderId {
        loop {
            let n = self.next_id;
            // Even a damaged counter visits distinct IDs. At most len + 1 tries.
            self.next_id = self.next_id.wrapping_add(1).max(1);
            let candidate = format!("f{n}");
            if !self.folders.iter().any(|f| f.id.0 == candidate) {
                return FolderId(candidate);
            }
        }
    }

    fn commit(&mut self, next: Self) -> Result<(), Error> {
        next.encode()?;
        *self = next;
        Ok(())
    }

    fn edit_folder(
        &mut self,
        id: &FolderId,
        f: impl FnOnce(&mut Folder) -> bool,
    ) -> Result<bool, Error> {
        let pos = self.index(id)?;
        let mut next = self.clone();
        if !f(&mut next.folders[pos]) {
            return Ok(false);
        }
        self.commit(next)?;
        Ok(true)
    }

    pub fn create(&mut self, name: &str, at: Option<usize>) -> Result<FolderId, Error> {
        let name = check_name(name, false)?;
        let mut next = self.clone();
        let id = next.alloc_id();
        let pos = at.map_or(next.folders.len(), |i| i.min(next.folders.len()));
        next.folders.insert(
            pos,
            Folder {
                id: id.clone(),
                name,
                open: true,
                playlists: Vec::new(),
            },
        );
        self.commit(next)?;
        Ok(id)
    }

    pub fn rename(&mut self, id: &FolderId, name: &str) -> Result<bool, Error> {
        let name = check_name(name, false)?;
        self.edit_folder(id, |f| (f.name != name).then(|| f.name = name).is_some())
    }

    pub fn delete(&mut self, id: &FolderId) -> Result<Folder, Error> {
        Ok(self.folders.remove(self.index(id)?))
    }

    pub fn put_playlist(
        &mut self,
        folder: &FolderId,
        playlist_id: &str,
        at: Option<usize>,
    ) -> Result<bool, Error> {
        self.move_playlists(Some(folder), [playlist_id], at)
    }

    /// Keep shelf order and validate the resulting file just once, even for Select all.
    pub fn move_playlists<'a>(
        &mut self,
        folder: Option<&FolderId>,
        ids: impl IntoIterator<Item = &'a str>,
        at: Option<usize>,
    ) -> Result<bool, Error> {
        let target = folder.map(|id| self.index(id)).transpose()?;
        let mut selected = HashSet::new();
        let mut ordered = Vec::new();
        for raw in ids {
            let id = check_playlist_id(raw, false)?;
            if selected.insert(id) {
                ordered.push(id.to_owned());
            }
        }
        let mut next = self.clone();
        for f in &mut next.folders {
            f.playlists.retain(|p| !selected.contains(p.as_str()));
        }
        if let Some(target) = target {
            let list = &mut next.folders[target].playlists;
            let at = at.unwrap_or(list.len()).min(list.len());
            list.splice(at..at, ordered);
        }
        if next.folders == self.folders {
            return Ok(false);
        }
        self.commit(next)?;
        Ok(true)
    }

    pub fn take_playlist(&mut self, playlist_id: &str) -> Result<Option<FolderId>, Error> {
        let bare = check_playlist_id(playlist_id, false)?;
        Ok(self.folders.iter_mut().find_map(|f| {
            let pos = f.playlists.iter().position(|p| p == bare)?;
            f.playlists.remove(pos);
            Some(f.id.clone())
        }))
    }

    pub fn reorder_folder(&mut self, id: &FolderId, to: usize) -> Result<bool, Error> {
        let from = self.index(id)?;
        let to = to.min(self.folders.len().saturating_sub(1));
        if from == to {
            return Ok(false);
        }
        let folder = self.folders.remove(from);
        self.folders.insert(to, folder);
        Ok(true)
    }

    pub fn set_open(&mut self, id: &FolderId, open: bool) -> Result<bool, Error> {
        self.edit_folder(id, |f| (f.open != open).then(|| f.open = open).is_some())
    }

    /// Copies the current open/closed state of every folder that still exists in `current`.
    pub fn keep_open_from(&mut self, current: &Self) {
        for folder in &mut self.folders {
            if let Some(now) = current.folder(&folder.id) {
                folder.open = now.open;
            }
        }
    }

    /// Projects `pinned_ids` and `playlist_ids` through folders. Pins appear once; Library
    /// passes empty `pinned_ids`. Automatic and non-foldered IDs pass through unchanged.
    pub fn layout(&self, pinned_ids: &[String], playlist_ids: &[String]) -> Layout {
        let mut seen = HashSet::new();
        let pinned = take_unseen(pinned_ids, &mut seen);
        let available: HashSet<&str> = playlist_ids.iter().map(|id| bare_playlist_id(id)).collect();
        let folders = self
            .folders
            .iter()
            .map(|f| {
                let playlists = f
                    .playlists
                    .iter()
                    .filter(|p| available.contains(p.as_str()) && seen.insert((*p).clone()))
                    .cloned()
                    .collect();
                Folder {
                    id: f.id.clone(),
                    name: f.name.clone(),
                    open: f.open,
                    playlists,
                }
            })
            .collect();
        let unfoldered = take_unseen(playlist_ids, &mut seen);
        Layout {
            pinned,
            folders,
            unfoldered,
        }
    }

    pub fn to_portable(&self) -> Vec<PortableFolder> {
        self.folders
            .iter()
            .map(|f| PortableFolder {
                name: f.name.clone(),
                playlists: f.playlists.clone(),
            })
            .collect()
    }

    pub fn plan_import(&self, imported: &[PortableFolder]) -> Result<Option<ImportPlan>, Error> {
        validate_portable(imported)?;
        let mut merged = self.clone();
        let mut assigned: HashSet<String> = merged
            .folders
            .iter()
            .flat_map(|f| f.playlists.iter().cloned())
            .collect();
        // Match equal names once each, in their original order. Folders just
        // imported are not candidates for the next occurrence of the name.
        let mut available = HashMap::<&str, Vec<usize>>::new();
        for (i, f) in self.folders.iter().enumerate().rev() {
            available.entry(&f.name).or_default().push(i);
        }
        let (mut added_folders, mut added_playlists) = (0, 0);
        for pf in imported {
            let playlists: Vec<String> = pf
                .playlists
                .iter()
                .filter(|p| assigned.insert((*p).clone()))
                .cloned()
                .collect();
            added_playlists += playlists.len();
            if let Some(i) = available.get_mut(pf.name.as_str()).and_then(Vec::pop) {
                merged.folders[i].playlists.extend(playlists);
            } else {
                added_folders += 1;
                let id = merged.alloc_id();
                merged.folders.push(Folder {
                    id,
                    name: pf.name.clone(),
                    open: true,
                    playlists,
                });
            }
        }
        if added_folders == 0 && added_playlists == 0 {
            return Ok(None);
        }
        merged.encode()?;
        Ok(Some(ImportPlan {
            merged,
            added_folders,
            added_playlists,
            base: self.clone(),
            imported: imported.to_vec(),
        }))
    }

    /// Applies a planned import, re-planning if `self` changed in between.
    pub fn apply_import(&mut self, plan: ImportPlan) -> Result<bool, Error> {
        let next = if plan.based_on(self) {
            plan.merged
        } else if let Some(replanned) = self.plan_import(plan.imported())? {
            replanned.merged
        } else {
            return Ok(false);
        };
        self.commit(next)?;
        Ok(true)
    }
}

pub fn dir_path(paths: &Paths) -> PathBuf {
    paths.config.join("folders")
}
pub fn file_path(paths: &Paths, owner: &str) -> PathBuf {
    dir_path(paths).join(format!("{owner}.json"))
}

// A sign-out retires the library cache, but only an explicit clear retires
// folder files. Keep the same lock through each final write and removal.
static CLEARS: Mutex<BTreeMap<PathBuf, u64>> = Mutex::new(BTreeMap::new());

#[derive(Clone)]
pub struct FolderFile {
    paths: Paths,
    owner: String,
    generation: u64,
}

impl FolderFile {
    /// Capture the generation together with the data, never on a delayed save.
    pub fn open(paths: Paths, owner: String) -> Result<(Self, AccountFolders), Error> {
        let clears = CLEARS.lock_or_recover();
        let generation = clears.get(&paths.config).copied().unwrap_or_default();
        let data = load(&paths, &owner)?;
        Ok((
            Self {
                paths,
                owner,
                generation,
            },
            data,
        ))
    }

    pub fn save(&self, folders: &AccountFolders) -> Result<(), Error> {
        self.if_current(|| write(&self.paths, &self.owner, folders))
    }

    fn if_current(&self, save: impl FnOnce() -> Result<(), Error>) -> Result<(), Error> {
        let clears = CLEARS.lock_or_recover();
        if self.generation != clears.get(&self.paths.config).copied().unwrap_or_default() {
            return Ok(());
        }
        save()
    }
}

/// Loads `owner`'s folders. Damaged or oversized files are set aside (`.broken-*`) and start
/// empty; newer versions stay untouched ([`Error::Newer`]); held/read errors are temporary.
pub fn load(paths: &Paths, owner: &str) -> Result<AccountFolders, Error> {
    if !valid_owner(owner) {
        return Err(Error::SignedOut);
    }
    let path = file_path(paths, owner);
    let aside = |why, err| {
        atomic::set_aside(&path, why)
            .map(|_| AccountFolders::default())
            .ok_or(err)
    };
    let bytes = match atomic::read_cache(&path, MAX_BYTES) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(AccountFolders::default()),
        Err(e) if atomic::held_by_another(&e) => return Err(Error::Held),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            return aside("too large", Error::TooLarge);
        }
        Err(_) => return Err(Error::Read),
    };
    match AccountFolders::decode(&bytes) {
        Ok(folders) => Ok(folders),
        Err(Error::Damaged) => aside("damaged", Error::Damaged),
        Err(e) => Err(e),
    }
}

/// Atomically saves `owner`'s folders. Refuses over [`MAX_BYTES`] or a newer file on disk.
fn write(paths: &Paths, owner: &str, folders: &AccountFolders) -> Result<(), Error> {
    if !valid_owner(owner) {
        return Err(Error::SignedOut);
    }
    let bytes = folders.encode()?;
    let path = file_path(paths, owner);
    if atomic::read_cache(&path, MAX_BYTES)
        .ok()
        .is_some_and(|b| matches!(AccountFolders::decode(&b), Err(Error::Newer)))
    {
        return Err(Error::Newer);
    }
    if folders.is_empty() {
        atomic::remove(&path).map_err(|_| Error::Write)
    } else {
        atomic::write(&path, &bytes).map_err(|_| Error::Write)
    }
}

/// Removes `{config}/folders/`, including every account file and `.broken-*` copies set aside.
pub fn clear(paths: &Paths) -> io::Result<()> {
    let mut clears = CLEARS.lock_or_recover();
    let generation = clears.entry(paths.config.clone()).or_default();
    *generation = generation.wrapping_add(1);
    match fs::remove_dir_all(dir_path(paths)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::write as save;
    use super::*;
    use proptest::prelude::*;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    static CASE: AtomicU64 = AtomicU64::new(0);

    fn temp_paths(name: &str) -> Paths {
        let base = std::env::var_os("FEATHERPLAY_HOME").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp"),
            PathBuf::from,
        );
        let n = CASE.fetch_add(1, Ordering::Relaxed);
        let root = base.join(format!("folders-{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        Paths::from_home(&root)
    }

    fn clean(paths: &Paths) {
        if let Some(root) = paths.config.parent() {
            let _ = fs::remove_dir_all(root);
        }
    }

    #[test]
    fn crud_reordering_open_state_and_single_folder_membership() {
        let mut f = AccountFolders::default();
        let a = f.create("  Ambient  ", None).unwrap();
        let b = f.create("Focus", None).unwrap();
        assert_eq!(f.folder(&a).unwrap().name, "Ambient");
        assert!(f.folder(&a).unwrap().open);

        assert!(!f.rename(&a, "Ambient").unwrap());
        assert!(f.rename(&a, "Chill").unwrap());
        assert_eq!(f.folder(&a).unwrap().name, "Chill");
        assert_eq!(f.rename(&a, "   "), Err(Error::EmptyName));
        assert_eq!(f.rename(&a, "Bad\nName"), Err(Error::InvalidName));

        // Put strips VL prefix, rejects special lists, moves across folders and reorders inside.
        assert!(f.put_playlist(&a, "VLPLone", None).unwrap());
        assert!(f.put_playlist(&a, "PLtwo", None).unwrap());
        assert_eq!(f.folder(&a).unwrap().playlists, ["PLone", "PLtwo"]);
        assert_eq!(f.folder_of("VLPLone"), Some(&a));
        for special in ["LM", "LL", "RDPN", "SE", "MPSPPLshow"] {
            assert_eq!(
                f.put_playlist(&a, special, None),
                Err(Error::InvalidPlaylist)
            );
        }

        // Reorder inside the same folder via put_playlist.
        assert!(f.put_playlist(&a, "PLtwo", Some(0)).unwrap());
        assert_eq!(f.folder(&a).unwrap().playlists, ["PLtwo", "PLone"]);
        assert!(!f.put_playlist(&a, "PLtwo", Some(0)).unwrap());

        // Move between folders keeps one folder at most.
        assert!(f.put_playlist(&b, "PLone", None).unwrap());
        assert_eq!(f.folder(&a).unwrap().playlists, ["PLtwo"]);
        assert_eq!(f.folder(&b).unwrap().playlists, ["PLone"]);

        // Reorder folders and remember open/closed.
        assert!(f.reorder_folder(&b, 0).unwrap());
        assert_eq!(f.folders()[0].id, b);
        assert!(f.set_open(&b, false).unwrap());
        assert!(!f.folder(&b).unwrap().open);
        assert!(!f.set_open(&b, false).unwrap());

        // Take out and delete return playlists to top level.
        assert_eq!(f.take_playlist("PLone").unwrap(), Some(b.clone()));
        assert_eq!(f.folder_of("PLone"), None);
        let removed = f.delete(&a).unwrap();
        assert_eq!(removed.playlists, ["PLtwo"]);
        assert_eq!(f.folder_of("PLtwo"), None);
    }

    #[test]
    fn accounts_have_separate_files_and_persist_across_reloads() {
        let paths = temp_paths("accounts");
        let mut a = AccountFolders::default();
        let fa = a.create("Account A", None).unwrap();
        a.put_playlist(&fa, "PLshared", None).unwrap();
        save(&paths, "owner_a", &a).unwrap();

        assert!(load(&paths, "owner_b").unwrap().is_empty());
        let mut b = AccountFolders::default();
        let fb = b.create("Account B", None).unwrap();
        b.put_playlist(&fb, "PLother", None).unwrap();
        save(&paths, "owner_b", &b).unwrap();

        assert_eq!(load(&paths, "owner_a").unwrap(), a);
        assert_eq!(load(&paths, "owner_b").unwrap(), b);
        clean(&paths);
    }

    #[test]
    fn damaged_and_oversized_files_are_set_aside_while_newer_stays_untouched_and_clear_removes_copies()
     {
        let paths = temp_paths("safety");
        let dir = dir_path(&paths);
        fs::create_dir_all(&dir).unwrap();

        // Damaged file is set aside beside the target and starts empty; another account is unaffected.
        let mut b = AccountFolders::default();
        b.create("Safe B", None).unwrap();
        save(&paths, "owner_b", &b).unwrap();

        let file_a = file_path(&paths, "owner_a");
        let damaged = b"{not json".to_vec();
        fs::write(&file_a, &damaged).unwrap();
        assert!(load(&paths, "owner_a").unwrap().is_empty());
        assert!(!file_a.exists());
        let copies: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("owner_a.json.broken-")
            })
            .collect();
        assert_eq!(copies.len(), 1);
        assert_eq!(fs::read(copies[0].path()).unwrap(), damaged);
        assert_eq!(load(&paths, "owner_b").unwrap(), b);

        // Oversized file is also set aside and starts empty.
        let huge = vec![b' '; MAX_BYTES + 1];
        fs::write(&file_a, &huge).unwrap();
        assert!(load(&paths, "owner_a").unwrap().is_empty());

        // Newer version stays untouched on disk and refuses writes.
        let newer =
            br#"{"format":"featherplay-folders","version":2,"next_id":1,"folders":[],"extra":1}"#
                .to_vec();
        fs::write(&file_a, &newer).unwrap();
        assert_eq!(load(&paths, "owner_a"), Err(Error::Newer));
        let mut attempt = AccountFolders::default();
        attempt.create("Blocked", None).unwrap();
        assert_eq!(save(&paths, "owner_a", &attempt), Err(Error::Newer));
        assert_eq!(fs::read(&file_a).unwrap(), newer);

        // Clearing traces removes the folder directory including copies set aside.
        clear(&paths).unwrap();
        assert!(!dir.exists());
        clean(&paths);
    }

    #[test]
    fn size_limit_is_refused_without_truncating_or_losing_previous_file() {
        let paths = temp_paths("limit");
        let mut initial = AccountFolders::default();
        let f0 = initial.create("Keep", None).unwrap();
        initial.put_playlist(&f0, "PLkeep", None).unwrap();
        save(&paths, "acct", &initial).unwrap();
        let before_bytes = fs::read(file_path(&paths, "acct")).unwrap();

        let mut grown = initial.clone();
        // Seed close to MAX_BYTES in one import, then step across the boundary with put_playlist.
        let seed = vec![PortableFolder {
            name: "Keep".into(),
            playlists: (0..2_000usize).map(|i| format!("PL{i:0120}")).collect(),
        }];
        let plan = grown.plan_import(&seed).unwrap().unwrap();
        assert!(grown.apply_import(plan).unwrap());
        let mut refused = false;
        for i in 2_000..2_500usize {
            match grown.put_playlist(&f0, &format!("PL{i:0120}"), None) {
                Ok(true) => {}
                Ok(false) => unreachable!(),
                Err(Error::TooLarge) => {
                    refused = true;
                    break;
                }
                Err(e) => panic!("unexpected {e:?}"),
            }
        }
        assert!(refused);
        assert!(grown.encode().unwrap().len() <= MAX_BYTES);

        let mut over = AccountFolders::default();
        over.create("Huge", None).unwrap();
        over.folders[0].playlists = (0..2_500usize).map(|i| format!("PL{i:0120}")).collect();
        assert_eq!(save(&paths, "acct", &over), Err(Error::TooLarge));
        assert_eq!(fs::read(file_path(&paths, "acct")).unwrap(), before_bytes);
        assert_eq!(load(&paths, "acct").unwrap(), initial);
        clean(&paths);
    }

    #[test]
    fn layout_keeps_pins_once_passes_automatic_lists_unchanged_and_omits_missing_ids() {
        let mut f = AccountFolders::default();
        let jazz = f.create("Jazz", None).unwrap();
        f.put_playlist(&jazz, "PLpin", None).unwrap();
        f.put_playlist(&jazz, "PLin", None).unwrap();
        f.put_playlist(&jazz, "PLmissing", None).unwrap();

        let pins = vec!["PLpin".to_owned(), "RDPN".to_owned()];
        let list = vec![
            "LM".to_owned(),
            "RDPN".to_owned(),
            "SE".to_owned(),
            "MPSPPLshow".to_owned(),
            "PLpin".to_owned(),
            "PLin".to_owned(),
            "PLfree".to_owned(),
        ];

        let sidebar = f.layout(&pins, &list);
        assert_eq!(sidebar.pinned, ["PLpin", "RDPN"]);
        // Folder count reflects only what is shown (PLin); PLmissing keeps its saved slot.
        assert_eq!(sidebar.folders[0].playlists, ["PLin"]);
        assert_eq!(
            f.folder(&jazz).unwrap().playlists,
            ["PLpin", "PLin", "PLmissing"]
        );
        // Automatic lists and non-foldered playlists pass through unchanged and in order.
        assert_eq!(sidebar.unfoldered, ["LM", "SE", "MPSPPLshow", "PLfree"]);

        // Library layout passes empty pins: PLpin shows once inside its folder, automatic lists pass through.
        let library = f.layout(&[], &list);
        assert!(library.pinned.is_empty());
        assert_eq!(library.folders[0].playlists, ["PLpin", "PLin"]);
        assert_eq!(
            library.unfoldered,
            ["LM", "RDPN", "SE", "MPSPPLshow", "PLfree"]
        );
    }

    #[test]
    fn a_clear_invalidates_an_earlier_writer_but_not_the_next_login() {
        let paths = temp_paths("clear-in-flight");
        let (old, mut data) = FolderFile::open(paths.clone(), "alice".into()).unwrap();
        let id = data.create("Work", None).unwrap();
        old.save(&data).unwrap();
        data.rename(&id, "Edited").unwrap();
        // A clear racing a save that already passed the check must go second.
        std::thread::scope(|threads| {
            old.if_current(|| {
                let (ready, wait) = std::sync::mpsc::channel();
                let p = &paths;
                threads.spawn(move || {
                    ready.send(CLEARS.try_lock().is_err()).unwrap();
                    clear(p).unwrap();
                });
                assert!(wait.recv().unwrap());
                write(&paths, "alice", &data)
            })
            .unwrap();
        });
        assert!(!dir_path(&paths).exists());
        // A queued save that reaches the check after the clear must do nothing.
        old.save(&data).unwrap();
        assert!(!dir_path(&paths).exists());
        let (current, mut fresh) = FolderFile::open(paths.clone(), "alice".into()).unwrap();
        fresh.create("New", None).unwrap();
        current.save(&fresh).unwrap();
        old.save(&data).unwrap();
        assert_eq!(load(&paths, "alice").unwrap(), fresh);
        clean(&paths);
    }

    #[test]
    fn failed_clear_reports_the_error_and_still_retires_old_writers() {
        let paths = temp_paths("clear-error");
        let (old, mut data) = FolderFile::open(paths.clone(), "alice".into()).unwrap();
        data.create("Old", None).unwrap();
        fs::create_dir_all(&paths.config).unwrap();
        fs::write(dir_path(&paths), b"blocked").unwrap();
        assert!(clear(&paths).is_err());
        fs::remove_file(dir_path(&paths)).unwrap();
        old.save(&data).unwrap();
        assert!(!dir_path(&paths).exists());
        clean(&paths);
    }

    #[test]
    fn folder_ids_wrap_and_skip_occupied_numbers() {
        let doc = br#"{"format":"featherplay-folders","version":1,"next_id":18446744073709551615,"folders":[]}"#;
        let mut data = AccountFolders::decode(doc).unwrap();
        let last = data.create("Last", None).unwrap();
        assert_eq!(last.0, format!("f{}", u64::MAX));
        assert_eq!(data.next_id, 1);
        data.create("One", None).unwrap();
        data.next_id = u64::MAX;
        let mut restored = AccountFolders::decode(&data.encode().unwrap()).unwrap();
        assert_eq!(restored.create("Two", None).unwrap().0, "f2");
        data.next_id = u64::MAX;
        let plan = data.plan_import(&restored.to_portable()).unwrap().unwrap();
        assert_eq!(plan.merged, restored);
    }

    #[test]
    fn portable_import_merges_without_deleting() {
        let mut local = AccountFolders::default();
        let work = local.create("Work", None).unwrap();
        let chill = local.create("Chill", None).unwrap();
        local.put_playlist(&work, "PL1", None).unwrap();
        local.put_playlist(&work, "PL2", None).unwrap();
        local.put_playlist(&chill, "PL3", None).unwrap();
        local.set_open(&work, false).unwrap();

        let imported = vec![
            PortableFolder {
                name: "Work".into(),
                playlists: vec!["PL2".into(), "PL4".into()],
            },
            PortableFolder {
                name: "Gym".into(),
                playlists: vec!["PL5".into(), "PL1".into()],
            },
        ];
        let plan = local.plan_import(&imported).unwrap().unwrap();
        assert_eq!((plan.added_folders, plan.added_playlists), (1, 2));
        assert_eq!(plan.merged.len(), 3);
        assert!(!plan.merged.folder(&work).unwrap().open);
        assert_eq!(
            plan.merged.folder(&work).unwrap().playlists,
            ["PL1", "PL2", "PL4"]
        );
        assert_eq!(plan.merged.folder(&chill).unwrap().playlists, ["PL3"]);
        assert_eq!(plan.merged.folders()[2].name, "Gym");
        assert_eq!(plan.merged.folders()[2].playlists, ["PL5"]);
        assert!(plan.merged.plan_import(&imported).unwrap().is_none());

        // If folders change between plan_import and apply_import, apply_import re-plans
        // instead of overwriting the concurrent edit.
        let concurrent = local.create("Concurrent", None).unwrap();
        local.put_playlist(&concurrent, "PL5", None).unwrap();
        assert!(local.apply_import(plan).unwrap());
        assert_eq!(local.folder(&concurrent).unwrap().playlists, ["PL5"]);
        assert_eq!(
            local.folder(&work).unwrap().playlists,
            ["PL1", "PL2", "PL4"]
        );
        assert!(
            local
                .folders()
                .iter()
                .any(|f| f.name == "Gym" && f.playlists.is_empty())
        );
    }

    fn folder_name() -> impl Strategy<Value = String> {
        "[A-Za-z0-9 _-]{1,24}"
            .prop_map(|s| s.trim().to_owned())
            .prop_filter("non-empty name", |s| !s.is_empty())
    }

    fn playlist_id() -> impl Strategy<Value = String> {
        "[A-Za-z0-9_-]{4,16}".prop_map(|tail| format!("PL{tail}"))
    }

    fn account_strategy() -> impl Strategy<Value = AccountFolders> {
        prop::collection::vec(
            (
                folder_name(),
                any::<bool>(),
                prop::collection::vec(playlist_id(), 0..6),
            ),
            0..8,
        )
        .prop_map(|specs| {
            let mut acc = AccountFolders::default();
            for (name, open, playlists) in specs {
                if let Ok(id) = acc.create(&name, None) {
                    let _ = acc.set_open(&id, open);
                    for pl in playlists {
                        if acc.folder_of(&pl).is_none() {
                            let _ = acc.put_playlist(&id, &pl, None);
                        }
                    }
                }
            }
            acc
        })
    }

    proptest! {
        #[test]
        fn file_roundtrips_and_enforces_invariants(acc in account_strategy()) {
            let bytes = acc.encode().unwrap();
            let decoded = AccountFolders::decode(&bytes).unwrap();
            prop_assert_eq!(&decoded, &acc);
            prop_assert_eq!(decoded.encode().unwrap(), bytes);
        }

        #[test]
        fn hostile_truncated_newer_or_oversized_bytes_never_panic_or_corrupt(
            junk in prop::collection::vec(any::<u8>(), 0..512),
            version in 2u32..10_000,
            cut in any::<usize>(),
            acc in account_strategy(),
        ) {
            let _ = AccountFolders::decode(&junk);
            let bytes = acc.encode().unwrap();
            if bytes.len() > 1 {
                prop_assert!(AccountFolders::decode(&bytes[..cut % (bytes.len() - 1)]).is_err());
            }
            let newer = serde_json::to_vec(&serde_json::json!({
                "format": FORMAT,
                "version": version,
                "next_id": 1,
                "folders": []
            }))
            .unwrap();
            prop_assert_eq!(AccountFolders::decode(&newer), Err(Error::Newer));
            let mut huge = vec![b' '; MAX_BYTES + 1];
            huge[0] = b'{';
            prop_assert_eq!(AccountFolders::decode(&huge), Err(Error::TooLarge));
        }

        #[test]
        fn portable_round_trip_preserves_duplicate_and_empty_folders(
            counts in prop::collection::vec(0..4, 3..12),
        ) {
            let mut original = AccountFolders::default();
            for (i, n) in counts.into_iter().enumerate() {
                let name = ["Work", "work", "Work"][i % 3];
                let id = original.create(name, None).unwrap();
                for j in 0..n {
                    original.put_playlist(&id, &format!("PL{i}_{j}"), None).unwrap();
                }
            }
            let file = original.to_portable();
            for existing in 0..=2 {
                let mut local = AccountFolders::default();
                for folder in &file[..existing] {
                    local.create(&folder.name, None).unwrap();
                }
                let plan = local.plan_import(&file).unwrap().unwrap();
                prop_assert_eq!(plan.added_folders, file.len() - existing);
                local.apply_import(plan).unwrap();
                prop_assert_eq!(local.to_portable(), file.clone());
                prop_assert!(local.plan_import(&file).unwrap().is_none());
            }
        }

        #[test]
        fn portable_import_never_deletes_and_preserves_invariants(
            local in account_strategy(),
            incoming in account_strategy(),
        ) {
            let portable = incoming.to_portable();
            if let Some(plan) = local.plan_import(&portable).unwrap() {
                for orig in local.folders() {
                    let after = plan.merged.folder(&orig.id).unwrap();
                    prop_assert_eq!(&after.name, &orig.name);
                    prop_assert_eq!(after.open, orig.open);
                    for p in &orig.playlists {
                        prop_assert!(after.playlists.contains(p));
                    }
                }
                prop_assert!(plan.merged.validate().is_ok());
            }
        }
    }
}
