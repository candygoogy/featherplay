//! Per-account playlist folders state, single-step Undo, and sidebar/Library projections.

#![allow(
    dead_code,
    reason = "playlist folder API wired in the folder interface branch"
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use featherplay_controller::{catalog::Source, task};
use featherplay_core::text::plain;
use featherplay_core::tr;
use featherplay_store::folders::{
    self as store, AccountFolders, Error, Folder, FolderId, ImportPlan, Layout, PortableFolder,
};
use featherplay_store::{LibraryCache, LibraryList, Paths};

use crate::State;
use crate::messages::{Message, Topic};

/// Cooldown after `Source::whose()` fails so repeated visits cannot become a request loop.
const WHOSE_RETRY_WAIT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    SignedOut,
    Loading,
    Ready,
    /// The file on disk was written by a newer featherplay; untouched and read-only.
    ReadOnly,
}

#[derive(Clone)]
struct Backing {
    paths: Paths,
    owner: String,
    cache: Option<LibraryCache>,
    post: crate::state::Post,
    generation: u64,
}

struct UndoEntry {
    id: u64,
    source: Arc<Source>,
    before: AccountFolders,
    /// Quiet edits (no notice card) expire after the same window an Undo notice stays.
    quiet_until: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Folders {
    generation: u64,
    edit_seq: u64,
    loading: bool,
    loaded: bool,
    read_only: bool,
    save_warned: bool,
    retry_after: Option<Instant>,
    data: AccountFolders,
    backing: Option<Backing>,
    undo: Option<UndoEntry>,
    #[cfg(all(test, feature = "probe"))]
    test_backing: Option<(Paths, String)>,
}

enum Fetch {
    Loaded(String, Result<AccountFolders, Error>),
    WhoseFailed,
    Skip,
}

impl Folders {
    fn persist(&self) {
        let Some(backing) = self.backing.clone() else {
            return;
        };
        let snapshot = self.data.clone();
        task::write_in_order(move || {
            if backing.cache.as_ref().is_some_and(|c| !c.active()) {
                return;
            }
            let generation = backing.generation;
            let res = store::save(&backing.paths, &backing.owner, &snapshot);
            if let Err(err) = &res {
                log::warn!("saving playlist folders failed: {err:?}");
            }
            backing.post.send(move |s| {
                if s.folders.generation != generation {
                    return;
                }
                if res.is_ok() {
                    s.folders.save_warned = false;
                } else if !s.folders.save_warned {
                    s.folders.save_warned = true;
                    s.notice(s.tr("Couldn't save playlist folders."));
                }
            });
        });
    }
}

fn signed_in(s: &State, source: &Source) -> bool {
    s.signed_in && !matches!(source, Source::SignedOut(_))
}
fn visible(s: &State) -> Option<&AccountFolders> {
    (s.signed_in && !s.folders.read_only).then_some(&s.folders.data)
}
fn title(data: &AccountFolders, id: &FolderId) -> String {
    data.folder(id)
        .map(|f| plain(&f.name).into_owned())
        .unwrap_or_default()
}

/// Single completion path for every load branch (fixtures, unsaved logins, async disk reads).
fn finish_load(
    s: &mut State,
    result: Result<AccountFolders, Error>,
    backing: Option<Backing>,
    notify: bool,
) {
    s.folders.loading = false;
    match result {
        Ok(data) => {
            s.folders.loaded = true;
            s.folders.read_only = false;
            s.folders.retry_after = None;
            s.folders.data = data;
            s.folders.backing = backing;
            if notify {
                s.home.folders_changed();
            }
        }
        Err(Error::Newer) => s.folders.read_only = true,
        Err(err) => log::warn!("loading playlist folders failed: {err:?}"),
    }
}

pub(crate) fn reset(s: &mut State) {
    s.withdraw_of(Topic::Folders);
    let (generation, edit_seq) = (s.folders.generation.wrapping_add(1), s.folders.edit_seq);
    #[cfg(all(test, feature = "probe"))]
    let test_backing = s.folders.test_backing.clone();
    *s.folders = Folders {
        generation,
        edit_seq,
        #[cfg(all(test, feature = "probe"))]
        test_backing,
        ..Folders::default()
    };
}

pub(crate) fn ensure_loaded(s: &mut State) {
    let source = s.source();
    if !signed_in(s, &source)
        || crate::account::pending(s)
        || s.folders.loaded
        || s.folders.loading
        || s.folders.read_only
        || s.folders.retry_after.is_some_and(|t| Instant::now() < t)
    {
        return;
    }
    #[cfg(all(test, feature = "probe"))]
    if matches!(&*source, Source::Fixtures(_))
        && let Some((paths, owner)) = s.folders.test_backing.clone()
    {
        let res = store::load(&paths, &owner);
        let backing = Backing {
            paths,
            owner,
            cache: None,
            post: s.post(),
            generation: s.folders.generation,
        };
        finish_load(s, res, Some(backing), false);
        return;
    }
    let paths = (!cfg!(test)).then(Paths::resolve);
    let Some((paths, (cache, identity))) = (!matches!(&*source, Source::Fixtures(_)))
        .then(|| paths.zip(crate::home::reading(s, &source)))
        .flatten()
    else {
        if !matches!(&*source, Source::Unreachable) {
            finish_load(s, Ok(AccountFolders::default()), None, false);
        }
        return;
    };
    s.folders.loading = true;
    let (generation, post) = (s.folders.generation, s.post());
    let reply_post = post.clone();
    task::boxed_on(&s.transport.runtime, async move {
        let fetched = fetch_account(&source, &cache, &identity, &paths).await;
        reply_post.send(move |s| {
            if s.folders.generation != generation || !Arc::ptr_eq(&s.source(), &source) {
                return;
            }
            match fetched {
                Fetch::Loaded(owner, res) if cache.active() => {
                    let backing = Backing {
                        paths,
                        owner,
                        cache: Some(cache),
                        post,
                        generation,
                    };
                    finish_load(s, res, Some(backing), true);
                }
                Fetch::WhoseFailed => {
                    s.folders.loading = false;
                    s.folders.retry_after = Some(Instant::now() + WHOSE_RETRY_WAIT);
                }
                _ => s.folders.loading = false,
            }
        });
    });
}

async fn fetch_account(source: &Source, cache: &LibraryCache, id: &str, paths: &Paths) -> Fetch {
    let (c, key) = (cache.clone(), id.to_owned());
    let cached = task::blocking(move || c.load::<String>(&key, LibraryList::FolderOwner))
        .await
        .ok()
        .flatten()
        .filter(|owner| store::valid_owner(owner));
    let owner = match cached {
        Some(owner) => owner,
        None if matches!(source, Source::Live(_)) => match source.whose().await {
            Ok(owner) if store::valid_owner(&owner) => {
                let (c, key, own) = (cache.clone(), id.to_owned(), owner.clone());
                task::write_in_order(move || {
                    let _ = c.save(&key, LibraryList::FolderOwner, &own);
                });
                owner
            }
            Ok(_) => return Fetch::WhoseFailed,
            Err(err) => {
                log::warn!("resolving account for playlist folders: {err}");
                return Fetch::WhoseFailed;
            }
        },
        None => return Fetch::Skip,
    };
    let (p, o) = (paths.clone(), owner.clone());
    Fetch::Loaded(
        owner,
        task::blocking(move || store::load(&p, &o))
            .await
            .unwrap_or(Err(Error::Read)),
    )
}

fn ensure_ready(s: &mut State) -> Result<Arc<Source>, Error> {
    let source = s.source();
    if !signed_in(s, &source) || crate::account::pending(s) {
        return Err(Error::SignedOut);
    }
    if !s.folders.loaded && !s.folders.loading && !s.folders.read_only {
        ensure_loaded(s);
    }
    if s.folders.read_only {
        Err(Error::Newer)
    } else if !s.folders.loaded {
        Err(Error::NotReady)
    } else if !matches!(&*source, Source::Unreachable)
        && !s.transport.catalog.accepts_write(&source)
    {
        Err(Error::SignedOut)
    } else {
        Ok(source)
    }
}

fn mutate<T>(
    s: &mut State,
    f: impl FnOnce(&mut AccountFolders) -> Result<(T, bool, Option<Message>), Error>,
) -> Result<T, Error> {
    let source = ensure_ready(s)?;
    let before = s.folders.data.clone();
    let (out, changed, notice) = f(&mut s.folders.data)?;
    if changed {
        s.folders.edit_seq = s.folders.edit_seq.wrapping_add(1);
        let edit_id = s.folders.edit_seq;
        let quiet_until = notice
            .is_none()
            .then(|| Instant::now() + Duration::from_secs_f64(crate::messages::STAYS[1]));
        s.folders.undo = Some(UndoEntry {
            id: edit_id,
            source,
            before,
            quiet_until,
        });
        s.folders.persist();
        s.home.folders_changed();
        s.withdraw_of(Topic::Folders);
        if let Some(message) = notice {
            s.tell(message.topic(Topic::Folders).undo(s.tr("Undo"), move |s| {
                let _ = undo_id(s, Some(edit_id));
            }));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Interface API (called by sidebar, Library and settings views)
// ---------------------------------------------------------------------------

pub(crate) fn status(s: &State) -> Status {
    if !signed_in(s, &s.source()) {
        Status::SignedOut
    } else if s.folders.read_only {
        Status::ReadOnly
    } else if s.folders.loaded {
        Status::Ready
    } else {
        Status::Loading
    }
}

pub(crate) fn list(s: &State) -> &[Folder] {
    visible(s).map_or(&[], AccountFolders::folders)
}
pub(crate) fn get<'a>(s: &'a State, id: &FolderId) -> Option<&'a Folder> {
    visible(s)?.folder(id)
}
pub(crate) fn folder_of<'a>(s: &'a State, playlist_id: &str) -> Option<&'a FolderId> {
    visible(s)?.folder_of(playlist_id)
}

pub(crate) fn can_undo(s: &State) -> bool {
    let Some(entry) = &s.folders.undo else {
        return false;
    };
    s.signed_in
        && !crate::account::pending(s)
        && !s.folders.read_only
        && entry.quiet_until.is_none_or(|until| Instant::now() < until)
        && Arc::ptr_eq(&s.source(), &entry.source)
        && (matches!(&*entry.source, Source::Unreachable)
            || s.transport.catalog.accepts_write(&entry.source))
}

pub(crate) fn sidebar(s: &State) -> Layout {
    let (pinned, playlists) = s.home.sidebar_playlist_ids();
    layout(s, &pinned, &playlists)
}

/// Library passes `&[]` for `pinned_ids`. Automatic lists pass through unchanged.
pub(crate) fn layout(s: &State, pinned_ids: &[String], playlist_ids: &[String]) -> Layout {
    visible(s).map_or_else(
        || AccountFolders::default().layout(pinned_ids, playlist_ids),
        |data| data.layout(pinned_ids, playlist_ids),
    )
}

pub(crate) fn create(s: &mut State, name: &str) -> Result<FolderId, Error> {
    mutate(s, |data| Ok((data.create(name, None)?, true, None)))
}
pub(crate) fn rename(s: &mut State, id: &FolderId, name: &str) -> Result<bool, Error> {
    mutate(s, |data| {
        let c = data.rename(id, name)?;
        Ok((c, c, None))
    })
}
pub(crate) fn reorder_folder(s: &mut State, id: &FolderId, to: usize) -> Result<bool, Error> {
    mutate(s, |data| {
        let c = data.reorder_folder(id, to)?;
        Ok((c, c, None))
    })
}

/// Deletes a folder locally. Its playlists return to top level; the service is untouched.
pub(crate) fn delete(s: &mut State, id: &FolderId) -> Result<Folder, Error> {
    mutate(s, |data| {
        let removed = data.delete(id)?;
        let notice = Message::of(plain(&removed.name).into_owned(), tr!("Folder deleted")).gone();
        Ok((removed, true, Some(notice)))
    })
}

/// Adds, moves between folders, or reorders `playlist_id` inside `folder`.
pub(crate) fn put_playlist(
    s: &mut State,
    folder: &FolderId,
    playlist_id: &str,
    at: Option<usize>,
) -> Result<bool, Error> {
    mutate(s, |data| {
        let prev = data.folder_of(playlist_id).cloned();
        let changed = data.put_playlist(folder, playlist_id, at)?;
        let notice = (changed && prev.as_ref() != Some(folder)).then(|| {
            let verb = if prev.is_some() {
                tr!("Moved to folder")
            } else {
                tr!("Added to folder")
            };
            Message::of(title(data, folder), verb).done()
        });
        Ok((changed, changed, notice))
    })
}

pub(crate) fn take_playlist(s: &mut State, playlist_id: &str) -> Result<Option<FolderId>, Error> {
    mutate(s, |data| {
        let prev = data.folder_of(playlist_id).map(|id| title(data, id));
        let from = data.take_playlist(playlist_id)?;
        let notice = from
            .is_some()
            .then(|| Message::of(prev.unwrap_or_default(), tr!("Removed from folder")).gone());
        Ok((from, notice.is_some(), notice))
    })
}

/// Remembers whether `id` is open or closed without making an Undo entry.
pub(crate) fn set_open(s: &mut State, id: &FolderId, open: bool) -> Result<bool, Error> {
    let _source = ensure_ready(s)?;
    if !s.folders.data.set_open(id, open)? {
        return Ok(false);
    }
    s.folders.persist();
    s.home.folders_changed();
    Ok(true)
}

/// Drops a pending quiet folder Undo when a later action posts its own Undo.
pub(crate) fn drop_quiet_undo(s: &mut State) {
    s.folders.undo.take_if(|e| e.quiet_until.is_some());
}

pub(crate) fn undo(s: &mut State) -> Result<bool, Error> {
    undo_id(s, None)
}

/// Ctrl+Z fallback for quiet folder edits (create, rename, reorder) when no notice offers Undo.
pub(crate) fn undo_key(s: &mut State) -> bool {
    s.folders
        .undo
        .take_if(|e| e.quiet_until.is_some_and(|t| Instant::now() >= t));
    s.folders
        .undo
        .as_ref()
        .is_some_and(|e| e.quiet_until.is_some())
        && can_undo(s)
        && undo(s).unwrap_or(false)
}

fn undo_id(s: &mut State, only: Option<u64>) -> Result<bool, Error> {
    let current = ensure_ready(s)?;
    let Some(mut entry) = s.folders.undo.take_if(|e| only.is_none_or(|id| e.id == id)) else {
        return Ok(false);
    };
    s.withdraw_of(Topic::Folders);
    if !Arc::ptr_eq(&current, &entry.source)
        || entry.quiet_until.is_some_and(|t| Instant::now() >= t)
    {
        return Ok(false);
    }
    entry.before.keep_open_from(&s.folders.data);
    let changed = s.folders.data != entry.before;
    s.folders.data = entry.before;
    if changed {
        s.folders.persist();
        s.home.folders_changed();
    }
    Ok(changed)
}

pub(crate) fn export_portable(s: &State) -> Vec<PortableFolder> {
    visible(s).map_or_else(Vec::new, AccountFolders::to_portable)
}
pub(crate) fn plan_import(
    s: &mut State,
    imported: &[PortableFolder],
) -> Result<Option<ImportPlan>, Error> {
    let _source = ensure_ready(s)?;
    s.folders.data.plan_import(imported)
}
pub(crate) fn apply_import(s: &mut State, plan: ImportPlan) -> Result<bool, Error> {
    mutate(s, |data| {
        let changed = data.apply_import(plan)?;
        let notice = changed.then(|| Message::line(tr!("Playlist folders loaded")).done());
        Ok((changed, changed, notice))
    })
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use featherplay_controller::controller::UiEvent;

    fn flush(s: &State) {
        assert!(
            s.transport
                .runtime
                .block_on(task::writes_done(Duration::from_secs(10)))
        );
    }

    #[test]
    fn every_structural_change_can_be_undone_once_and_delete_never_calls_service() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home-returning", true).unwrap();
        let mut actions = s.transport.capture_actions();

        // Create is quiet, still undone once by Ctrl+Z (undo_key).
        let _a = create(&mut s, "Jazz").unwrap();
        assert_eq!(list(&s).len(), 1);
        assert!(!s.tells_of(Topic::Folders));
        assert!(undo_key(&mut s));
        assert!(list(&s).is_empty());
        assert!(!can_undo(&s));
        assert!(!undo_key(&mut s));

        // Rename is quiet and undoable once.
        let a = create(&mut s, "Jazz").unwrap();
        let b = create(&mut s, "Ambient").unwrap();
        assert!(rename(&mut s, &a, "Late Jazz").unwrap());
        assert!(!s.tells_of(Topic::Folders));
        assert_eq!(get(&s, &a).unwrap().name, "Late Jazz");
        assert!(undo_key(&mut s));
        assert_eq!(get(&s, &a).unwrap().name, "Jazz");

        // Adding to a folder shows an Undo notice.
        assert!(put_playlist(&mut s, &a, "PLone", None).unwrap());
        assert!(s.tells_of(Topic::Folders));
        assert_eq!(folder_of(&s, "PLone"), Some(&a));
        assert!(undo(&mut s).unwrap());
        assert_eq!(folder_of(&s, "PLone"), None);

        // Reordering inside the same folder stays quiet and is undoable once.
        assert!(put_playlist(&mut s, &a, "PLone", None).unwrap());
        assert!(put_playlist(&mut s, &a, "PLtwo", None).unwrap());
        assert!(put_playlist(&mut s, &a, "PLtwo", Some(0)).unwrap());
        assert!(!s.tells_of(Topic::Folders));
        assert_eq!(get(&s, &a).unwrap().playlists, ["PLtwo", "PLone"]);
        assert!(undo_key(&mut s));
        assert_eq!(get(&s, &a).unwrap().playlists, ["PLone", "PLtwo"]);

        // Moving between folders shows an Undo notice.
        assert!(put_playlist(&mut s, &b, "PLone", None).unwrap());
        assert!(s.tells_of(Topic::Folders));
        assert_eq!(folder_of(&s, "PLone"), Some(&b));
        assert_eq!(get(&s, &a).unwrap().playlists, ["PLtwo"]);
        assert!(undo(&mut s).unwrap());
        assert_eq!(folder_of(&s, "PLone"), Some(&a));

        // Reordering folders stays quiet and is undoable once.
        assert!(reorder_folder(&mut s, &b, 0).unwrap());
        assert!(!s.tells_of(Topic::Folders));
        assert_eq!(list(&s)[0].id, b);
        assert!(undo_key(&mut s));
        assert_eq!(list(&s)[0].id, a);

        // Taking out of a folder shows an Undo notice.
        assert_eq!(take_playlist(&mut s, "PLone").unwrap(), Some(a.clone()));
        assert!(s.tells_of(Topic::Folders));
        assert_eq!(folder_of(&s, "PLone"), None);
        assert!(undo(&mut s).unwrap());
        assert_eq!(folder_of(&s, "PLone"), Some(&a));

        // Open/closed state makes no Undo entry and never clears an existing one.
        let _ = create(&mut s, "Temp").unwrap();
        assert!(set_open(&mut s, &a, false).unwrap());
        assert!(!get(&s, &a).unwrap().open);
        assert!(can_undo(&s));

        // Delete shows an Undo notice, returns playlists to top level, and never calls service.
        let removed = delete(&mut s, &a).unwrap();
        assert!(s.tells_of(Topic::Folders));
        assert_eq!(removed.playlists, ["PLone", "PLtwo"]);
        assert_eq!(folder_of(&s, "PLone"), None);
        assert_eq!(folder_of(&s, "PLtwo"), None);
        assert!(
            actions.try_recv().is_err(),
            "folder delete must not touch service"
        );
        assert!(undo(&mut s).unwrap());
        assert_eq!(get(&s, &a).unwrap().playlists, ["PLone", "PLtwo"]);
        assert!(!get(&s, &a).unwrap().open);
    }

    #[test]
    fn layout_keeps_pins_once_passes_automatic_lists_and_keeps_missing_playlist_slots() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home-returning", true).unwrap();
        let f = create(&mut s, "Rock").unwrap();
        put_playlist(&mut s, &f, "PLpin", None).unwrap();
        put_playlist(&mut s, &f, "PLnorm", None).unwrap();
        put_playlist(&mut s, &f, "PLmissing", None).unwrap();
        assert_eq!(
            put_playlist(&mut s, &f, "RDPN", None),
            Err(Error::InvalidPlaylist)
        );

        let shown = layout(
            &s,
            &["PLpin".into()],
            &[
                "LM".into(),
                "RDPN".into(),
                "PLpin".into(),
                "PLnorm".into(),
                "PLtop".into(),
            ],
        );
        assert_eq!(shown.pinned, ["PLpin"]);
        assert_eq!(shown.folders[0].playlists, ["PLnorm"]);
        assert_eq!(shown.unfoldered, ["LM", "RDPN", "PLtop"]);
        // Missing playlist keeps its saved slot on disk and in memory.
        assert_eq!(
            get(&s, &f).unwrap().playlists,
            ["PLpin", "PLnorm", "PLmissing"]
        );

        // Library passes empty pins: PLpin appears once inside its folder.
        let lib = layout(
            &s,
            &[],
            &[
                "RDPN".into(),
                "PLpin".into(),
                "PLnorm".into(),
                "PLtop".into(),
            ],
        );
        assert!(lib.pinned.is_empty());
        assert_eq!(lib.folders[0].playlists, ["PLpin", "PLnorm"]);
        assert_eq!(lib.unfoldered, ["RDPN", "PLtop"]);
    }

    #[test]
    fn accounts_never_see_each_others_folders_and_sign_out_keeps_them() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path());
        let mut s = crate::probe::start("home-returning", true).unwrap();

        s.folders.test_backing = Some((paths.clone(), "owner_a".into()));
        reset(&mut s);
        let fa = create(&mut s, "A Only").unwrap();
        put_playlist(&mut s, &fa, "PLa", None).unwrap();
        flush(&s);

        s.event(UiEvent::Account { signed_in: false });
        assert!(list(&s).is_empty());
        assert_eq!(status(&s), Status::SignedOut);
        assert_eq!(create(&mut s, "Nope"), Err(Error::SignedOut));

        s.folders.test_backing = Some((paths.clone(), "owner_b".into()));
        s.event(UiEvent::Account { signed_in: true });
        assert!(list(&s).is_empty());
        let fb = create(&mut s, "B Only").unwrap();
        put_playlist(&mut s, &fb, "PLb", None).unwrap();
        flush(&s);

        s.folders.test_backing = Some((paths.clone(), "owner_a".into()));
        s.event(UiEvent::Account { signed_in: true });
        ensure_loaded(&mut s);
        assert_eq!(list(&s).len(), 1);
        assert_eq!(list(&s)[0].name, "A Only");
        assert_eq!(list(&s)[0].playlists, ["PLa"]);
    }

    #[test]
    fn damaged_file_is_set_aside_newer_is_read_only_and_failures_recover() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path());
        let file = store::file_path(&paths, "owner_a");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();

        // Damaged file is set aside and starts empty.
        std::fs::write(&file, b"{broken").unwrap();
        let mut s = crate::probe::start("home-returning", true).unwrap();
        s.folders.test_backing = Some((paths.clone(), "owner_a".into()));
        reset(&mut s);
        ensure_loaded(&mut s);
        assert_eq!(status(&s), Status::Ready);
        assert!(list(&s).is_empty());
        assert!(!file.exists());

        // Newer version stays untouched and read-only.
        let newer =
            br#"{"format":"featherplay-folders","version":9,"next_id":1,"folders":[]}"#.to_vec();
        std::fs::write(&file, &newer).unwrap();
        reset(&mut s);
        ensure_loaded(&mut s);
        assert_eq!(status(&s), Status::ReadOnly);
        assert_eq!(create(&mut s, "Blocked"), Err(Error::Newer));
        assert_eq!(std::fs::read(&file).unwrap(), newer);

        // Temporary read failure retries on the next visit without restart.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        reset(&mut s);
        ensure_loaded(&mut s);
        assert_eq!(status(&s), Status::Loading);
        std::fs::remove_dir(&file).unwrap();
        ensure_loaded(&mut s);
        assert_eq!(status(&s), Status::Ready);

        // Failed write keeps folders visible on screen, warns once, and retries on next edit.
        std::fs::create_dir(&file).unwrap();
        let f = create(&mut s, "Visible").unwrap();
        flush(&s);
        s.drain();
        assert_eq!(status(&s), Status::Ready);
        assert_eq!(list(&s).len(), 1);
        assert!(s.folders.save_warned);
        let warned_once = s.folders.save_warned;
        assert!(rename(&mut s, &f, "Still Visible").unwrap());
        flush(&s);
        s.drain();
        assert!(warned_once && s.folders.save_warned);
        assert_eq!(get(&s, &f).unwrap().name, "Still Visible");

        std::fs::remove_dir(&file).unwrap();
        assert!(rename(&mut s, &f, "Saved Now").unwrap());
        flush(&s);
        s.drain();
        assert!(!s.folders.save_warned);
        assert_eq!(
            store::load(&paths, "owner_a").unwrap().folders()[0].name,
            "Saved Now"
        );
    }

    #[test]
    fn whose_failure_cooldown_prevents_retry_loop() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home-returning", true).unwrap();
        reset(&mut s);
        s.folders.retry_after = Some(Instant::now() + WHOSE_RETRY_WAIT);
        ensure_loaded(&mut s);
        assert_eq!(status(&s), Status::Loading);
        // Reset (account switch / reconnect) clears the cooldown.
        reset(&mut s);
        ensure_loaded(&mut s);
        assert_eq!(status(&s), Status::Ready);
    }

    #[test]
    fn portable_import_replans_on_concurrent_edit_and_undoes_once() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home-returning", true).unwrap();
        let keep = create(&mut s, "Keep").unwrap();
        put_playlist(&mut s, &keep, "PLkeep", None).unwrap();

        let incoming = vec![
            PortableFolder {
                name: "Keep".into(),
                playlists: vec!["PLextra".into()],
            },
            PortableFolder {
                name: "Imported".into(),
                playlists: vec!["PLnew".into(), "PLkeep".into()],
            },
        ];
        let plan = plan_import(&mut s, &incoming).unwrap().unwrap();
        assert_eq!((plan.added_folders, plan.added_playlists), (1, 2));

        // Concurrent local edit before apply_import is preserved via re-planning.
        let local_new = create(&mut s, "Local").unwrap();
        put_playlist(&mut s, &local_new, "PLnew", None).unwrap();

        assert!(apply_import(&mut s, plan).unwrap());
        assert!(s.tells_of(Topic::Folders));
        assert_eq!(get(&s, &keep).unwrap().playlists, ["PLkeep", "PLextra"]);
        assert_eq!(get(&s, &local_new).unwrap().playlists, ["PLnew"]);
        assert!(
            list(&s)
                .iter()
                .any(|f| f.name == "Imported" && f.playlists.is_empty())
        );

        assert!(undo(&mut s).unwrap());
        assert_eq!(list(&s).len(), 2);
        assert_eq!(get(&s, &keep).unwrap().playlists, ["PLkeep"]);
        assert_eq!(get(&s, &local_new).unwrap().playlists, ["PLnew"]);
        assert!(!undo(&mut s).unwrap());
    }

    #[test]
    fn undo_notice_works_through_messages_undo_once_and_clears_on_account_change() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let s = crate::probe::start("home-returning", true).unwrap();
        let mut rt = crate::browse::tests::still(s, (1280., 800.));
        rt.update(|s, _| {
            let f = create(s, "Night").unwrap();
            put_playlist(s, &f, "PLnight", None).unwrap();
            delete(s, &f).unwrap();
            assert!(list(s).is_empty());
        });
        rt.frame(0.);
        rt.update(|s, tx| {
            assert!(crate::messages::undo(s, tx));
            assert_eq!(list(s).len(), 1);
            assert_eq!(list(s)[0].playlists, ["PLnight"]);
            assert!(!crate::messages::undo(s, tx));
        });

        rt.update(|s, _| {
            create(s, "Temp").unwrap();
            assert!(can_undo(s));
            s.event(UiEvent::Account { signed_in: false });
            assert!(!can_undo(s));
        });
        rt.frame(0.);
        rt.update(|s, tx| {
            assert!(!crate::messages::undo(s, tx));
            assert!(!undo_key(s));
        });
    }

    #[test]
    fn quiet_undo_expires_and_yields_to_a_later_undo() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home-returning", true).unwrap();

        let a = create(&mut s, "Jazz").unwrap();
        assert!(rename(&mut s, &a, "Late Jazz").unwrap());
        assert!(can_undo(&s));

        // A plain informational message without Undo keeps the quiet folder Undo.
        s.mention(Message::line("Link copied"));
        assert!(can_undo(&s));

        // A later action with its own Undo drops the quiet folder Undo immediately.
        s.tell(Message::line("Playlist edited").undo(s.tr("Undo"), |_| {}));
        assert!(!can_undo(&s));
        assert!(!undo_key(&mut s));
        assert_eq!(get(&s, &a).unwrap().name, "Late Jazz");

        // Queue-style Undo (Message::of_edit) also drops a quiet folder Undo.
        assert!(rename(&mut s, &a, "Night Jazz").unwrap());
        assert!(can_undo(&s));
        s.tell(Message::line("Queue cleared").of_edit(1));
        assert!(!can_undo(&s));
        assert!(!undo_key(&mut s));
        assert_eq!(get(&s, &a).unwrap().name, "Night Jazz");

        // Once the Undo notice window elapses, Ctrl+Z no longer undoes the quiet edit.
        assert!(rename(&mut s, &a, "Final Jazz").unwrap());
        s.folders.undo.as_mut().unwrap().quiet_until =
            Some(Instant::now() - Duration::from_secs(1));
        assert!(!can_undo(&s));
        assert!(!undo_key(&mut s));
        assert!(!undo(&mut s).unwrap());
        assert_eq!(get(&s, &a).unwrap().name, "Final Jazz");
    }

    #[test]
    fn undo_preserves_current_open_closed_states() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home-returning", true).unwrap();

        let a = create(&mut s, "Jazz").unwrap();
        let b = create(&mut s, "Ambient").unwrap();
        assert!(get(&s, &a).unwrap().open);
        assert!(get(&s, &b).unwrap().open);

        // Close folder `a` after renaming it; Undo restores the old name and keeps `a` closed.
        assert!(rename(&mut s, &a, "Late Jazz").unwrap());
        assert!(set_open(&mut s, &a, false).unwrap());
        assert!(!get(&s, &a).unwrap().open);
        assert!(undo_key(&mut s));
        assert_eq!(get(&s, &a).unwrap().name, "Jazz");
        assert!(!get(&s, &a).unwrap().open);

        // Deleting `a` (closed), then closing `b`, then undoing keeps `b` closed and `a` closed.
        delete(&mut s, &a).unwrap();
        assert!(set_open(&mut s, &b, false).unwrap());
        assert!(undo(&mut s).unwrap());
        assert!(!get(&s, &a).unwrap().open);
        assert!(!get(&s, &b).unwrap().open);
    }
}
