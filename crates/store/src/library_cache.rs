//! The last good result of each Library list, so the Library shows at once and refreshes
//! behind it. Kept per identity (`featherplay_ytm::Identity::key`: "" for the session's own,
//! "2" or "0/<page id>" for another), under `{cache}/library/<identity>/<list>.json`.
//!
//! It holds what the lists show (titles, ids, thumbnail URLs), never cookies or secrets.
//! Signing out removes it all. A new sign-in drops lists that can be fetched again.
//! Expiry drops Home's feed. Without an account there is one list, Quick search picks, under
//! `{cache}/guest` (`guest`), which no account reads and no sign-in removes.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use featherplay_core::sync::RwLockExt;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{Paths, atomic};

/// Room for over a kilobyte per row in a 100,000-song library.
const MAX_BYTES: usize = 128 * 1024 * 1024;
/// For short lists of picks and save confirmations.
const MAX_SHORT: usize = 256 * 1024;

/// One of the Library's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryList {
    Liked,
    /// The songs saved to the library (the Library's Songs).
    Songs,
    Playlists,
    /// Acknowledged playlist saves that have not reached a complete list yet.
    ConfirmedPlaylists,
    Albums,
    Artists,
    Podcasts,
    /// The playlists, albums and artists opened or played lately, for the sidebar's order.
    /// Kept on this device only.
    Recent,
    /// The playlists, albums and artists played from lately (a song of theirs played long
    /// enough to count), for Home's Shortcuts. Kept on this device only.
    Played,
    /// The playlists that songs were added to last, for the menu beside a song's. Kept on this
    /// device only.
    Filled,
    /// How many liked songs there are, and liked videos that aren't songs, so that Liked songs
    /// offers both at once.
    LikedCounts,
    /// What was removed from Home's Shortcuts, by key, until it's played again.
    Hidden,
    /// What was removed from the sidebar's Recent, by key, until it's opened or played again.
    Dismissed,
    /// What the pins name (their titles and covers), so Shortcuts can show a pin that isn't
    /// in the library. The order is the settings' `pins`.
    Pinned,
    /// Artist channels whose pages use another id, learned from the page itself.
    ArtistPages,
    /// What was picked in Quick search last. Kept on this device only.
    Picked,
    /// Account key and login fingerprint, so an offline restart can open the right folders.
    /// Older players may change the saved login without clearing this entry.
    FolderOwner,
    /// Last known Music Premium entitlement for this login and identity.
    Premium,
    /// Home's feed as last fetched, so Home shows at once at the next start.
    Home,
}

impl LibraryList {
    fn file_name(self) -> &'static str {
        match self {
            LibraryList::Liked => "liked.json",
            LibraryList::Songs => "songs.json",
            LibraryList::Playlists => "playlists.json",
            LibraryList::ConfirmedPlaylists => "confirmed-playlists.json",
            LibraryList::Albums => "albums.json",
            LibraryList::Podcasts => "podcasts.json",
            // The subscriptions since 0.9.1; `artists.json` held the artists of the library's
            // songs (`older_file_name`).
            LibraryList::Artists => "subscriptions.json",
            LibraryList::Recent => "recent.json",
            LibraryList::Played => "played.json",
            LibraryList::Filled => "filled.json",
            LibraryList::LikedCounts => "liked-counts.json",
            LibraryList::Hidden => "hidden.json",
            LibraryList::Dismissed => "dismissed.json",
            LibraryList::Pinned => "pinned.json",
            LibraryList::ArtistPages => "artist-pages.json",
            LibraryList::Picked => "picked.json",
            LibraryList::FolderOwner => "folder-owner.json",
            LibraryList::Premium => "premium.json",
            LibraryList::Home => "home.json",
        }
    }

    fn max_bytes(self) -> usize {
        match self {
            LibraryList::Premium => 512,
            LibraryList::Picked | LibraryList::ConfirmedPlaylists | LibraryList::FolderOwner => {
                MAX_SHORT
            }
            _ => MAX_BYTES,
        }
    }

    /// Whether the list is kept on this device alone: a lost one can't be fetched again, so
    /// it's forced to the disk. The others come again with the next refresh.
    fn only_here(self) -> bool {
        !Self::FETCHED.contains(&self)
    }

    const FETCHED: [Self; 11] = [
        Self::Liked,
        Self::Songs,
        Self::Playlists,
        Self::ConfirmedPlaylists,
        Self::Albums,
        Self::Artists,
        Self::Podcasts,
        Self::LikedCounts,
        Self::FolderOwner,
        Self::Premium,
        Self::Home,
    ];

    /// The file an older version kept this list's place in, read until this version saves
    /// its own: after the upgrade the list shows what it showed before rather than nothing,
    /// until its first fetch.
    fn older_file_name(self) -> Option<&'static str> {
        match self {
            LibraryList::Artists => Some("artists.json"),
            _ => None,
        }
    }
}

/// The cache's directory and a permit shared by all its writers.
#[derive(Clone)]
pub struct LibraryCache {
    dir: PathBuf,
    permit: Arc<Permit>,
}

impl std::fmt::Debug for LibraryCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LibraryCache")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

struct Permit {
    login: Option<[u8; 32]>,
    /// All tasks for one login share the same permit. A replacement waits for
    /// the final rename, while queued and still-encoding writes are revoked.
    active: RwLock<bool>,
}

impl LibraryCache {
    pub fn new(paths: &Paths) -> LibraryCache {
        Self::at(paths.cache.join("library"), None)
    }

    /// The controller supplies only a fingerprint of a persisted login.
    pub fn for_login(paths: &Paths, login: [u8; 32]) -> Self {
        Self::at(paths.cache.join("library"), Some(login))
    }

    /// The lists of someone without an account.
    pub fn guest(paths: &Paths) -> LibraryCache {
        Self::at(paths.cache.join("guest"), None)
    }

    fn at(dir: PathBuf, login: Option<[u8; 32]>) -> Self {
        Self {
            dir,
            permit: Arc::new(Permit {
                login,
                active: RwLock::new(true),
            }),
        }
    }

    /// A slot such as "0" can belong to a different account after a login change.
    fn for_current_login<T: DeserializeOwned>(
        &self,
        identity: &str,
        list: LibraryList,
    ) -> Option<T> {
        let login = self.permit.login?;
        let (saved, value): ([u8; 32], T) = self.load(identity, list)?;
        (login == saved).then_some(value)
    }

    fn remember<T: Serialize>(
        &self,
        identity: &str,
        list: LibraryList,
        value: T,
    ) -> io::Result<()> {
        let Some(login) = self.permit.login else {
            return Ok(());
        };
        self.save(identity, list, &(login, value))
    }

    pub fn folder_owner(&self, identity: &str) -> Option<String> {
        self.for_current_login(identity, LibraryList::FolderOwner)
    }

    pub fn remember_folder_owner(&self, identity: &str, owner: &str) -> io::Result<()> {
        self.remember(identity, LibraryList::FolderOwner, owner)
    }

    pub fn premium(&self, identity: &str) -> Option<bool> {
        self.for_current_login(identity, LibraryList::Premium)
    }

    /// The last answer in this identity's place, also from before its login was renewed.
    /// Good enough to choose the first stream with: YouTube's own answer comes soon after.
    pub fn last_premium(&self, identity: &str) -> Option<bool> {
        let (_, premium): ([u8; 32], bool) = self.load(identity, LibraryList::Premium)?;
        Some(premium)
    }

    pub fn remember_premium(&self, identity: &str, premium: bool) -> io::Result<()> {
        self.remember(identity, LibraryList::Premium, premium)
    }

    pub fn revoke(&self) {
        *self.permit.active.write_or_recover() = false;
    }

    pub fn active(&self) -> bool {
        *self.permit.active.read_or_recover()
    }

    pub fn same_login(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.permit, &other.permit)
    }

    /// The list last saved for `identity`, else what an older version kept in its place
    /// (`LibraryList::older_file_name`). For display only. Use `update` to edit a list.
    pub fn load<T: DeserializeOwned>(&self, identity: &str, list: LibraryList) -> Option<T> {
        self.read(identity, list).ok().flatten()
    }

    fn read<T: DeserializeOwned>(
        &self,
        identity: &str,
        list: LibraryList,
    ) -> io::Result<Option<T>> {
        let active = self.permit.active.read_or_recover();
        if !*active {
            return Ok(None);
        }
        let read = |file: PathBuf| atomic::read_cache(&file, list.max_bytes());
        let bytes = read(self.file(identity, list)).or_else(|e| match list.older_file_name() {
            Some(older) if e.kind() == io::ErrorKind::NotFound => {
                read(self.dir.join(dir_name(identity)).join(older))
            }
            _ => Err(e),
        });
        drop(active);
        match bytes {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// On the ordered writer, edit the last saved list. Only a missing or damaged
    /// list starts empty. A failed read leaves the file alone for the next edit.
    pub fn update<T: Default + DeserializeOwned + Serialize>(
        &self,
        identity: &str,
        list: LibraryList,
        change: impl FnOnce(&mut T) -> bool,
    ) -> io::Result<()> {
        let mut value = self.read(identity, list)?.unwrap_or_default();
        if change(&mut value) {
            self.save(identity, list, &value)?;
        }
        Ok(())
    }

    /// Replaces the list saved for `identity` (atomically, so a crash leaves the old one; a
    /// power loss may take one that can be fetched again).
    pub fn save<T: Serialize>(
        &self,
        identity: &str,
        list: LibraryList,
        value: &T,
    ) -> io::Result<()> {
        if !self.active() {
            return Ok(());
        }
        let path = self.file(identity, list);
        let staged = atomic::stage_json(&path, list.only_here(), value, Some(list.max_bytes()));
        let active = self.permit.active.read_or_recover();
        if !*active {
            return Ok(());
        }
        staged?.commit()
    }

    /// Forgets every identity's lists.
    pub fn clear(&self) -> io::Result<()> {
        let active = self.permit.active.read_or_recover();
        if !*active {
            return Ok(());
        }
        match fs::remove_dir_all(&self.dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    /// Forgets `list` for every identity, keeping the other lists. One that can't be
    /// removed doesn't stop the others; the first error is returned.
    pub fn forget(&self, list: LibraryList) -> io::Result<()> {
        self.forget_lists(&[list])
    }

    /// A new sign-in keeps the lists that exist only on this device.
    pub fn forget_fetched(&self) -> io::Result<()> {
        self.forget_lists(&LibraryList::FETCHED)
    }

    fn forget_lists(&self, lists: &[LibraryList]) -> io::Result<()> {
        let active = self.permit.active.read_or_recover();
        if !*active {
            return Ok(());
        }
        let dirs = match fs::read_dir(&self.dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            other => other?,
        };
        let mut first = Ok(());
        let names = lists
            .iter()
            .flat_map(|list| std::iter::once(list.file_name()).chain(list.older_file_name()));
        for dir in dirs {
            let dir = dir?;
            if !dir.file_type()?.is_dir() {
                continue;
            }
            for name in names.clone() {
                match fs::remove_file(dir.path().join(name)) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) if first.is_ok() => first = Err(e),
                    _ => {}
                }
            }
        }
        first
    }

    fn file(&self, identity: &str, list: LibraryList) -> PathBuf {
        self.dir.join(dir_name(identity)).join(list.file_name())
    }
}

/// A directory name for an identity key: "own" for the session's own (""), otherwise the
/// key with anything but ASCII letters, digits and '-' replaced by '_' ("0/123" → "0_123").
/// Keys are digits and one '/', so distinct keys stay distinct.
fn dir_name(identity: &str) -> String {
    if identity.is_empty() {
        return "own".into();
    }
    identity
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list kept on this device alone must outlive a power cut; the others needn't wait
    /// for the disk.
    #[test]
    fn only_what_cannot_be_fetched_again_is_forced_to_the_disk() {
        let base = std::env::var("FEATHERPLAY_HOME").expect("set FEATHERPLAY_HOME for tests");
        let home = PathBuf::from(base).join(format!("test-forced-{}", std::process::id()));
        let paths = Paths::from_home(&home);
        let forced = |cache: LibraryCache, list| {
            let before = atomic::FORCED.get();
            cache.save("", list, &["a"]).unwrap();
            atomic::FORCED.get() - before
        };
        let local = [
            LibraryList::Recent,
            LibraryList::Played,
            LibraryList::Filled,
            LibraryList::Hidden,
            LibraryList::Dismissed,
            LibraryList::Pinned,
            LibraryList::ArtistPages,
            LibraryList::Picked,
        ];
        for list in local {
            assert_eq!(forced(LibraryCache::new(&paths), list), 1, "{list:?}");
        }
        assert_eq!(forced(LibraryCache::guest(&paths), LibraryList::Picked), 1);
        let fetched = [
            LibraryList::Liked,
            LibraryList::Songs,
            LibraryList::Playlists,
            LibraryList::ConfirmedPlaylists,
            LibraryList::Albums,
            LibraryList::Artists,
            LibraryList::Podcasts,
            LibraryList::LikedCounts,
            LibraryList::FolderOwner,
            LibraryList::Premium,
            LibraryList::Home,
        ];
        for list in fetched {
            assert_eq!(forced(LibraryCache::new(&paths), list), 0, "{list:?}");
        }
        let cache = LibraryCache::new(&paths);
        cache.forget_fetched().unwrap();
        for list in local {
            assert_eq!(
                cache.load::<Vec<String>>("", list),
                Some(vec!["a".to_owned()]),
                "{list:?}"
            );
        }
        for list in fetched {
            assert_eq!(cache.load::<Vec<String>>("", list), None, "{list:?}");
        }
        fs::remove_dir_all(&home).unwrap();
    }
}
