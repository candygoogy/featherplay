//! Per-account playlist folders state, single-step Undo, and sidebar/Library projections.

mod drag;
mod interface;
pub(crate) use drag::*;
pub(crate) use interface::*;

use std::sync::Arc;
use std::time::{Duration, Instant};

use featherplay_controller::{catalog::Source, task};
use featherplay_core::text::plain;
use featherplay_core::{tr, trn};
use featherplay_store::folders::{self as store, AccountFolders, Error, Folder, FolderId};
use featherplay_store::folders::{ImportPlan, PortableFolder};
use featherplay_store::{LibraryCache, Paths};

use crate::State;
use crate::messages::{Message, Topic};

/// Cooldown after `Source::account()` fails so repeated visits cannot become a request loop.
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
    file: store::FolderFile,
    post: crate::state::Post,
    generation: u64,
}

struct UndoEntry {
    id: u64,
    /// Notices up to this number were posted before the edit.
    after_notice: u64,
    source: Arc<Source>,
    before: Arc<AccountFolders>,
    moved: Option<Subject>,
    /// Quiet edits (no notice card) expire after the same window an Undo notice stays.
    quiet_until: Option<Instant>,
}

/// A sign-in, the same after a reconnect, and one of its channels.
type Channel = (u64, String);

fn channel(source: &Source) -> Option<Channel> {
    match source {
        Source::Live(api) => Some((api.session_number(), api.identity().key())),
        _ => None,
    }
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
    data: Arc<AccountFolders>,
    ui: interface::Interface,
    pub(crate) include_in_file: bool,
    backing: Option<Backing>,
    undo: Option<UndoEntry>,
    /// What each channel of a sign-in that wasn't saved has, until it ends.
    unsaved: Vec<(Channel, Arc<AccountFolders>)>,
    #[cfg(all(test, feature = "probe"))]
    test_backing: Option<(Paths, String)>,
}

enum Fetch {
    Loaded(Result<(store::FolderFile, AccountFolders), Error>),
    WhoseFailed,
    Skip,
}

fn persist(s: &mut State) {
    let Some(backing) = s.folders.backing.clone() else {
        if let Some(channel) = channel(&s.source()) {
            let data = s.folders.data.clone();
            let unsaved = &mut s.folders.unsaved;
            unsaved.retain(|(c, _)| c.0 == channel.0 && *c != channel);
            unsaved.push((channel, data));
        }
        if !s.folders.save_warned && matches!(&*s.source(), Source::Live(_)) {
            s.folders.save_warned = true;
            s.notice(s.tr("This sign-in wasn’t saved. Folders last until featherplay closes."));
        }
        return;
    };
    let snapshot = s.folders.data.clone();
    let queued = task::try_write_in_order(move || {
        let generation = backing.generation;
        let res = backing.file.save(&snapshot);
        if let Err(err) = &res {
            log::warn!("saving playlist folders failed: {err:?}");
        }
        backing.post.send(move |s| {
            if s.folders.generation != generation {
                return;
            }
            if res.is_ok() {
                s.folders.save_warned = false;
            } else {
                save_failed(s);
            }
        });
    });
    if !queued {
        save_failed(s);
    }
}

fn save_failed(s: &mut State) {
    if !s.folders.save_warned {
        s.folders.save_warned = true;
        s.notice(s.tr("Couldn't save playlist folders."));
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
fn finish_load(s: &mut State, result: Result<AccountFolders, Error>, backing: Option<Backing>) {
    s.folders.loading = false;
    match result {
        Ok(data) => {
            s.folders.loaded = true;
            s.folders.read_only = false;
            s.folders.retry_after = None;
            s.folders.data = Arc::new(data);
            s.folders.backing = backing;
            changed_views(s, None);
        }
        Err(Error::Newer) => {
            s.folders.read_only = true;
            s.notice(s.tr("A newer version saved your playlist folders. They’re read-only here."));
        }
        Err(err) => log::warn!("loading playlist folders failed: {err:?}"),
    }
}

pub(crate) fn reset(s: &mut State) {
    s.withdraw_of(Topic::Folders);
    let (generation, edit_seq) = (s.folders.generation.wrapping_add(1), s.folders.edit_seq);
    let mut unsaved = std::mem::take(&mut s.folders.unsaved);
    if !s.signed_in {
        unsaved.clear();
    }
    #[cfg(all(test, feature = "probe"))]
    let test_backing = s.folders.test_backing.clone();
    *s.folders = Folders {
        generation,
        edit_seq,
        unsaved,
        #[cfg(all(test, feature = "probe"))]
        test_backing,
        ..Folders::default()
    };
    changed_views(s, None);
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
        let result = store::FolderFile::open(paths, owner);
        finish_open(s, result);
        return;
    }
    let paths = (!cfg!(test)).then(Paths::resolve);
    #[cfg(all(test, feature = "probe"))]
    let paths = paths.or_else(|| s.folders.test_backing.as_ref().map(|(p, _)| p.clone()));
    let Some((paths, (cache, identity))) = (!matches!(&*source, Source::Fixtures(_)))
        .then(|| paths.zip(crate::home::reading(s, &source)))
        .flatten()
    else {
        if !matches!(&*source, Source::Unreachable) {
            let mut unsaved = s.folders.unsaved.iter();
            let data = channel(&source)
                .and_then(|channel| unsaved.find(|(c, _)| *c == channel))
                .map(|(_, data)| (**data).clone());
            finish_load(s, Ok(data.unwrap_or_default()), None);
        }
        return;
    };
    s.folders.loading = true;
    let (generation, post) = (s.folders.generation, s.post());
    task::boxed_on(&s.transport.runtime, async move {
        let fetched = fetch_account(&source, &cache, &identity, &paths).await;
        post.send(move |s| {
            if s.folders.generation != generation || !Arc::ptr_eq(&s.source(), &source) {
                return;
            }
            match fetched {
                Fetch::Loaded(result) if cache.active() => finish_open(s, result),
                Fetch::WhoseFailed => {
                    s.folders.loading = false;
                    s.folders.retry_after = Some(Instant::now() + WHOSE_RETRY_WAIT);
                }
                _ => s.folders.loading = false,
            }
        });
    });
}

fn finish_open(s: &mut State, result: Result<(store::FolderFile, AccountFolders), Error>) {
    match result {
        Ok((file, data)) => {
            let backing = Backing {
                file,
                post: s.post(),
                generation: s.folders.generation,
            };
            finish_load(s, Ok(data), Some(backing));
        }
        Err(err) => finish_load(s, Err(err), None),
    }
}

async fn fetch_account(source: &Source, cache: &LibraryCache, id: &str, paths: &Paths) -> Fetch {
    let (c, key) = (cache.clone(), id.to_owned());
    let cached = task::blocking(move || c.folder_owner(&key))
        .await
        .ok()
        .flatten()
        .filter(|owner| store::valid_owner(owner));
    let owner = match cached {
        Some(owner) => owner,
        None if matches!(source, Source::Live(_) | Source::Fixtures(_)) => {
            // Never an owner that only this session has: the next sign-in wouldn't find the file.
            match source.account().await {
                Ok(owner) if store::valid_owner(&owner) => {
                    let (c, key, own) = (cache.clone(), id.to_owned(), owner.clone());
                    task::write_in_order(move || {
                        let _ = c.remember_folder_owner(&key, &own);
                    });
                    owner
                }
                Ok(_) => return Fetch::WhoseFailed,
                Err(err) => {
                    log::warn!("resolving account for playlist folders: {err}");
                    return Fetch::WhoseFailed;
                }
            }
        }
        None => return Fetch::Skip,
    };
    // A quick return to the same account must see its last queued save.
    let paths = paths.clone();
    let (reply, result) = tokio::sync::oneshot::channel();
    task::write_in_order(move || {
        let _ = reply.send(store::FolderFile::open(paths, owner));
    });
    Fetch::Loaded(result.await.unwrap_or(Err(Error::Read)))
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
    } else if !s.transport.catalog.accepts_write(&source) {
        Err(Error::SignedOut)
    } else {
        Ok(source)
    }
}

fn mutate<T>(
    s: &mut State,
    moved: Option<Subject>,
    f: impl FnOnce(&mut AccountFolders) -> Result<(T, bool, Option<Message>), Error>,
) -> Result<T, Error> {
    let source = ensure_ready(s)?;
    let before = s.folders.data.clone();
    let (out, changed, notice) = f(Arc::make_mut(&mut s.folders.data))?;
    if changed {
        s.folders.edit_seq = s.folders.edit_seq.wrapping_add(1);
        let edit_id = s.folders.edit_seq;
        let quiet_until = notice
            .is_none()
            .then(|| Instant::now() + Duration::from_secs_f64(crate::messages::STAYS[1]));
        changed_views(s, moved.as_ref());
        s.folders.undo = Some(UndoEntry {
            id: edit_id,
            after_notice: s.messages.last(),
            source,
            before,
            moved,
            quiet_until,
        });
        persist(s);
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
        && s.transport.catalog.accepts_write(&entry.source)
}

fn changed_views(s: &mut State, moved: Option<&Subject>) {
    let data = s.folders.data.clone();
    s.home
        .folders_changed(data.clone(), draft(s, Place::Sidebar), moved);
    crate::browse::folders_changed(s, data, draft(s, Place::Library), moved);
}

fn create_with(
    s: &mut State,
    name: &str,
    with: &[String],
    at: Option<usize>,
) -> Result<FolderId, Error> {
    let name_on_card = moved_name(s, with);
    let id = mutate(s, single(with), |data| {
        if with.is_empty() {
            return Ok((data.create(name, at)?, true, None));
        };
        // One edit and one Undo, even if the second part exceeds the size limit.
        let mut next = data.clone();
        let id = next.create(name, at)?;
        next.move_playlists(Some(&id), with.iter().map(String::as_str), None)?;
        *data = next;
        let notice = move_notice(with.len(), name_on_card, title(data, &id));
        Ok((id, true, Some(notice)))
    })?;
    s.browse.filed(with);
    Ok(id)
}

pub(crate) fn rename(s: &mut State, id: &FolderId, name: &str) -> Result<bool, Error> {
    mutate(s, None, |data| {
        let c = data.rename(id, name)?;
        Ok((c, c, None))
    })
}
pub(crate) fn reorder_folder(s: &mut State, id: &FolderId, to: usize) -> Result<bool, Error> {
    mutate(s, Some(Subject::Folder(id.clone())), |data| {
        let c = data.reorder_folder(id, to)?;
        Ok((c, c, None))
    })
}

/// Deletes a folder locally. Its playlists return to top level; the service is untouched.
pub(crate) fn delete(s: &mut State, id: &FolderId) -> Result<Folder, Error> {
    mutate(s, Some(Subject::Folder(id.clone())), |data| {
        let removed = data.delete(id)?;
        let notice = Message::line(tr!(
            "Deleted folder {}. Your playlists stay in Library.",
            plain(&removed.name)
        ))
        .gone();
        Ok((removed, true, Some(notice)))
    })
}

fn single(ids: &[String]) -> Option<Subject> {
    match ids {
        [id] => Some(Subject::Playlist(id.clone())),
        _ => None,
    }
}

fn move_notice(n: usize, name: String, folder: String) -> Message {
    Message::line(trn!("Moved {} to {}" | "Moved {} to {}" % n, name, folder)).done()
}

fn moved_name(s: &State, ids: &[String]) -> String {
    if let [id] = ids
        && let Some((_, name)) = s.home.folder_choices().find(|(p, _)| *p == id)
    {
        return plain(name).into_owned();
    }
    let n = ids.len();
    trn!("{n} playlist" | "{n} playlists" % n)
}

fn file(
    s: &mut State,
    ids: &[String],
    to: Option<&FolderId>,
    at: Option<usize>,
) -> Result<bool, Error> {
    // An ordinary drop keeps members already there in their original slots.
    // Only an explicit insertion is allowed to reorder them.
    let moved: Vec<_> = ids
        .iter()
        .filter(|id| at.is_some() || folder_of(s, id) != to)
        .cloned()
        .collect();
    let Some(first) = moved.first() else {
        return Ok(false);
    };
    let from = folder_of(s, first).cloned();
    let notice = if let Some(folder) = to {
        (at.is_none() || moved.iter().any(|id| folder_of(s, id) != to)).then(|| {
            move_notice(
                moved.len(),
                moved_name(s, &moved),
                title(&s.folders.data, folder),
            )
        })
    } else {
        let name = moved_name(s, &moved);
        let text = match from {
            Some(ref source) if moved.iter().all(|id| folder_of(s, id) == Some(source)) => {
                trn!(
                    "Removed {} from {}" | "Removed {} from {}" % moved.len(),
                    name,
                    title(&s.folders.data, source)
                )
            }
            _ => tr!("Removed {} from their folders", name),
        };
        Some(Message::line(text).gone())
    };
    let changed = mutate(s, single(&moved), |data| {
        let changed = data.move_playlists(to, moved.iter().map(String::as_str), at)?;
        Ok((changed, changed, notice))
    })?;
    if changed {
        s.browse.filed(&moved);
    }
    Ok(changed)
}

fn put_playlist(
    s: &mut State,
    folder: &FolderId,
    id: &str,
    at: Option<usize>,
) -> Result<bool, Error> {
    file(s, &[id.to_owned()], Some(folder), at)
}

/// Remembers whether `id` is open or closed without making an Undo entry.
pub(crate) fn set_open(s: &mut State, id: &FolderId, open: bool) -> Result<bool, Error> {
    let _source = ensure_ready(s)?;
    if !Arc::make_mut(&mut s.folders.data).set_open(id, open)? {
        return Ok(false);
    }
    persist(s);
    s.home
        .folders_changed(s.folders.data.clone(), draft(s, Place::Sidebar), None);
    Ok(true)
}

/// Drops a pending quiet folder Undo when a later action posts its own Undo.
pub(crate) fn drop_quiet_undo(s: &mut State) {
    s.folders.undo.take_if(|e| e.quiet_until.is_some());
}

pub(crate) fn undo(s: &mut State) -> Result<bool, Error> {
    undo_id(s, None)
}

/// A quiet folder edit takes Ctrl+Z only ahead of an older notice.
pub(crate) fn undo_key(s: &mut State) -> bool {
    s.folders
        .undo
        .take_if(|e| e.quiet_until.is_some_and(|t| Instant::now() >= t));
    s.folders.undo.as_ref().is_some_and(|e| {
        e.quiet_until.is_some()
            && s.messages
                .undo_number()
                .is_none_or(|id| id <= e.after_notice)
    }) && can_undo(s)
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
    Arc::make_mut(&mut entry.before).keep_open_from(&s.folders.data);
    let changed = s.folders.data != entry.before;
    s.folders.data = entry.before;
    if changed {
        persist(s);
        changed_views(s, entry.moved.as_ref());
    }
    Ok(changed)
}

/// This is an opt-in for one export, scoped to this login.
pub(crate) fn capture(s: &mut State) -> featherplay_store::portable::File {
    use featherplay_store::portable::File;
    if std::mem::take(&mut s.folders.include_in_file)
        && ready(s)
        && s.transport.catalog.accepts_write(&s.source())
    {
        File::capture_with_folders(&s.settings, &s.folders.data)
    } else {
        File::capture(&s.settings)
    }
}

/// A reviewed merge belongs to one source and one load of its folders.
pub(crate) struct Incoming {
    owner: Arc<Source>,
    generation: u64,
    pub(crate) plan: ImportPlan,
}

impl Incoming {
    pub(crate) fn unchanged(&self, s: &State) -> bool {
        self.plan.based_on(&s.folders.data)
    }

    pub(crate) fn current(&self, s: &State) -> bool {
        self.generation == s.folders.generation
            && Arc::ptr_eq(&self.owner, &s.source())
            && status(s) == Status::Ready
            && !crate::account::pending(s)
            && s.transport.catalog.accepts_write(&self.owner)
    }
}

pub(crate) fn plan_import(
    s: &mut State,
    imported: &[PortableFolder],
) -> Result<Option<Incoming>, Error> {
    let owner = ensure_ready(s)?;
    Ok(s.folders.data.plan_import(imported)?.map(|plan| Incoming {
        owner,
        generation: s.folders.generation,
        plan,
    }))
}
pub(crate) fn apply_import(s: &mut State, incoming: Incoming) -> Result<bool, Error> {
    if !incoming.current(s) {
        return Err(Error::SignedOut);
    }
    mutate(s, None, |data| {
        let changed = data.apply_import(incoming.plan)?;
        let notice = changed.then(|| Message::line(tr!("Playlist folders loaded")).done());
        Ok((changed, changed, notice))
    })
}

/// Join the new folder Undo to a settings change without ever undoing
/// a more recent edit, even if the user switches accounts.
pub(crate) fn join_undo(s: &mut State) -> u64 {
    s.withdraw_of(Topic::Folders);
    s.folders.edit_seq
}

pub(crate) fn undo_import(s: &mut State, id: u64) -> bool {
    undo_id(s, Some(id)).unwrap_or(false)
}

#[cfg(feature = "probe")]
pub(crate) fn preview(s: &mut State) {
    let mut groups = AccountFolders::default();
    for (name, range, open) in [
        ("Long drives", 0..3, true),
        ("At home", 3..6, false),
        ("Sunday", 6..6, false),
    ] {
        let id = groups.create(name, None).unwrap();
        for i in range {
            groups
                .put_playlist(&id, &format!("PLfolder{i}"), None)
                .unwrap();
        }
        groups.set_open(&id, open).unwrap();
    }
    finish_load(s, Ok(groups), None);
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use featherplay_controller::controller::UiEvent;

    fn create(s: &mut State, name: &str) -> Result<FolderId, Error> {
        create_with(s, name, &[], None)
    }

    pub(super) fn flush(s: &State) {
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
        assert_eq!(folder_of(&s, "PLone"), Some(&a));
        assert!(file(&mut s, &["PLone".into()], None, None).unwrap());
        assert_eq!(folder_of(&s, "PLone"), None);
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

        let shown = s.folders.data.layout(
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
        let lib = s.folders.data.layout(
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

    // Only poll the folder read. Other pages of the mock Live session stay offline.
    fn login(s: &mut State, paths: &Paths, owner: Option<&str>) {
        let idle = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let runtime = std::mem::replace(&mut s.transport.runtime, idle.handle().clone());
        let cache = LibraryCache::for_login(paths, [1; 32]);
        s.transport.catalog.fixture_login(&cache, owner.is_some());
        if let Some(owner) = owner {
            let Source::Live(api) = s.transport.catalog.source() else {
                unreachable!()
            };
            cache
                .remember_folder_owner(&api.identity().key(), owner)
                .unwrap();
        }
        s.event(UiEvent::Account { signed_in: true });
        s.transport.runtime = runtime;
        s.folders.test_backing = Some((paths.clone(), String::new()));
        reset(s);
        ensure_loaded(s);
    }

    fn loaded(s: &mut State) {
        crate::probe::wait(s, |s| Ok(status(s) == Status::Ready)).unwrap();
    }

    fn hold_writer() -> std::sync::mpsc::Sender<()> {
        let (go, wait) = std::sync::mpsc::channel();
        task::write_in_order(move || {
            let _ = wait.recv_timeout(Duration::from_secs(10));
        });
        go
    }

    #[test]
    fn an_accepted_edit_outlives_sign_out_and_an_immediate_return() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path());
        let mut s = crate::probe::start("home-returning", true).unwrap();
        login(&mut s, &paths, Some("alice"));
        loaded(&mut s);
        let id = create(&mut s, "Work").unwrap();
        flush(&s);
        let go = hold_writer();
        rename(&mut s, &id, "Edited").unwrap();
        s.folders.include_in_file = true;
        s.transport.catalog.sign_out();
        // The controller can revoke the login before the UI receives its event.
        assert!(!can_undo(&s));
        assert!(capture(&mut s).folders().is_empty());
        s.event(UiEvent::Account { signed_in: false });
        assert!(!can_undo(&s));
        login(&mut s, &paths, Some("alice"));
        go.send(()).unwrap();
        loaded(&mut s);
        flush(&s);
        assert_eq!(get(&s, &id).unwrap().name, "Edited");
        assert_eq!(store::load(&paths, "alice").unwrap().folders(), list(&s));
    }

    #[test]
    fn switching_accounts_keeps_queued_edits_and_undo_with_their_owner() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path());
        let mut s = crate::probe::start("home-returning", true).unwrap();
        login(&mut s, &paths, Some("alice"));
        loaded(&mut s);
        let go = hold_writer();
        let id = create(&mut s, "Alice").unwrap();
        rename(&mut s, &id, "Never").unwrap();
        assert!(undo(&mut s).unwrap());
        s.folders.include_in_file = true;
        login(&mut s, &paths, Some("bob"));
        go.send(()).unwrap();
        loaded(&mut s);
        assert!(!s.folders.include_in_file);
        assert!(list(&s).is_empty() && !can_undo(&s));
        create(&mut s, "Bob").unwrap();
        assert!(task::finish_writes(Duration::from_secs(3)));
        assert_eq!(store::load(&paths, "bob").unwrap().folders(), list(&s));
        assert_eq!(
            store::load(&paths, "alice").unwrap().folders()[0].name,
            "Alice"
        );
    }

    #[test]
    fn clearing_cancels_both_a_queued_save_and_its_undo() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path());
        let mut s = crate::probe::start("home-returning", true).unwrap();
        login(&mut s, &paths, Some("alice"));
        loaded(&mut s);
        let id = create(&mut s, "Old").unwrap();
        flush(&s);
        let go = hold_writer();
        rename(&mut s, &id, "Revised").unwrap();
        assert!(undo(&mut s).unwrap());
        s.folders.include_in_file = true;
        s.transport.catalog.sign_out();
        s.event(UiEvent::Account { signed_in: false });
        assert!(!s.folders.include_in_file);
        store::clear(&paths).unwrap();
        go.send(()).unwrap();
        flush(&s);
        assert!(!store::dir_path(&paths).exists());
        login(&mut s, &paths, Some("alice"));
        loaded(&mut s);
        assert!(list(&s).is_empty() && !can_undo(&s));
        create(&mut s, "New").unwrap();
        flush(&s);
        assert_eq!(store::load(&paths, "alice").unwrap().folders(), list(&s));
    }

    #[test]
    fn unsaved_login_warns_once_and_only_exports_on_request() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path());
        let mut s = crate::probe::start("home-returning", true).unwrap();
        s.transport.catalog.set(Source::Unreachable);
        s.event(UiEvent::Account { signed_in: true });
        ensure_loaded(&mut s);
        assert_eq!(status(&s), Status::Loading);
        login(&mut s, &paths, None);
        loaded(&mut s);
        s.messages.hush();
        let id = create(&mut s, "Only here").unwrap();
        assert!(
            s.said()
                .is_some_and(|text| text.contains("until featherplay closes"))
        );
        s.messages.hush();
        rename(&mut s, &id, "Later").unwrap();
        assert!(s.said().is_none());
        assert!(undo_key(&mut s));
        assert!(capture(&mut s).folders().is_empty());
        s.folders.include_in_file = true;
        let path = dir.path().join("export.json");
        capture(&mut s).write(&path).unwrap();
        let file = featherplay_store::portable::File::read(&path).unwrap();
        assert_eq!(file.folders()[0].name, "Only here");
        assert!(capture(&mut s).folders().is_empty());
        flush(&s);
        assert!(!store::dir_path(&paths).exists());
    }

    /// They have no file, so a look at another channel must not be the end of them.
    #[test]
    fn unsaved_folders_wait_for_their_channel_until_the_sign_in_ends() {
        use featherplay_ytm::{Identity, YtMusic};
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path());
        let mut s = crate::probe::start("home-returning", true).unwrap();
        login(&mut s, &paths, None);
        let brand = Identity::new(0, Some("321")).unwrap();
        let turn = |s: &mut State, cookie: &str, identity: &Identity| {
            let version = "1.20261101.01.00";
            let api = YtMusic::resume(&format!("SAPISID={cookie};"), identity, version).unwrap();
            s.transport.catalog.set(Source::Live(api));
            s.event(UiEvent::Identity(identity.clone()));
            ensure_loaded(s);
            list(s).iter().map(|f| f.name.clone()).collect::<Vec<_>>()
        };
        let own = Identity::default();
        assert!(turn(&mut s, "first", &own).is_empty());
        create(&mut s, "Mine").unwrap();
        assert!(turn(&mut s, "first", &brand).is_empty());
        create(&mut s, "Brand").unwrap();
        assert_eq!(turn(&mut s, "first", &own), ["Mine"]);
        s.event(UiEvent::Unreachable);
        assert_eq!(turn(&mut s, "first", &brand), ["Brand"]);
        assert!(turn(&mut s, "second", &own).is_empty());
        s.event(UiEvent::Account { signed_in: false });
        s.event(UiEvent::Account { signed_in: true });
        assert!(turn(&mut s, "first", &own).is_empty());
        assert!(!store::dir_path(&paths).exists());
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
    fn a_reused_slot_needs_the_owner_of_this_login_even_offline() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let s = crate::probe::start("home-returning", true).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path());
        let cache = LibraryCache::for_login(&paths, [1; 32]);
        // An older version signs in to slot 0 without clearing folder-owner.json.
        cache
            .save("0", featherplay_store::LibraryList::FolderOwner, &"alice")
            .unwrap();
        let offline = |cache: &LibraryCache| {
            s.transport
                .runtime
                .block_on(fetch_account(&Source::Unreachable, cache, "0", &paths))
        };
        assert!(matches!(offline(&cache), Fetch::Skip));
        let (file, mut alice) = store::FolderFile::open(paths.clone(), "alice".into()).unwrap();
        alice.create("Private", None).unwrap();
        file.save(&alice).unwrap();
        cache.remember_folder_owner("0", "alice").unwrap();
        let restart = LibraryCache::for_login(&paths, [1; 32]);
        assert!(matches!(offline(&restart), Fetch::Loaded(Ok((_, groups))) if groups == alice));

        let bob = LibraryCache::for_login(&paths, [2; 32]);
        assert!(matches!(offline(&bob), Fetch::Skip));
        // Reconnecting must learn the new owner before opening a file.
        let connected = s.source();
        let fetched = s
            .transport
            .runtime
            .block_on(fetch_account(&connected, &bob, "0", &paths));
        let Fetch::Loaded(Ok((file, mut groups))) = fetched else {
            panic!("no owner")
        };
        assert!(groups.is_empty());
        groups.create("Other", None).unwrap();
        file.save(&groups).unwrap();
        assert_eq!(store::load(&paths, "alice").unwrap(), alice);
        assert!(matches!(offline(&bob), Fetch::Loaded(Ok((_, saved))) if saved == groups));
        assert!(matches!(offline(&restart), Fetch::Skip));
    }

    #[test]
    fn unreachable_never_becomes_a_temporary_login_and_reconnect_reloads() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::from_home(dir.path());
        let mut s = crate::probe::start("home-returning", true).unwrap();
        s.folders.test_backing = Some((paths.clone(), String::new()));
        let cache = LibraryCache::for_login(&paths, [1; 32]);
        s.transport.catalog.fixture_login(&cache, true);
        s.transport.catalog.set(Source::Unreachable);
        s.event(UiEvent::Unreachable);
        ensure_loaded(&mut s);
        crate::probe::wait(&mut s, |s| Ok(!s.folders.loading)).unwrap();
        assert!(list(&s).is_empty());
        assert_eq!(create(&mut s, "Lost"), Err(Error::NotReady));
        assert!(!s.folders.save_warned && !can_undo(&s));
        login(&mut s, &paths, Some("alice"));
        loaded(&mut s);
        let id = create(&mut s, "Music").unwrap();
        flush(&s);
        s.transport.catalog.set(Source::Unreachable);
        s.event(UiEvent::Unreachable);
        ensure_loaded(&mut s);
        loaded(&mut s);
        rename(&mut s, &id, "Offline").unwrap();
        assert!(can_undo(&s));
        s.transport.catalog.sign_out();
        assert!(!can_undo(&s));
        assert_eq!(undo(&mut s), Err(Error::SignedOut));
        login(&mut s, &paths, Some("alice"));
        loaded(&mut s);
        assert_eq!(get(&s, &id).unwrap().name, "Offline");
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
    fn folder_review_cannot_cross_accounts_or_a_reload() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut a = crate::probe::start("home-returning", true).unwrap();
        let mut b = crate::probe::start("home-returning", true).unwrap();
        let imported = [PortableFolder {
            name: "Only in A".into(),
            playlists: vec!["PLone".into()],
        }];
        let plan = plan_import(&mut a, &imported).unwrap().unwrap();
        ensure_loaded(&mut b);
        assert_eq!(apply_import(&mut b, plan), Err(Error::SignedOut));
        assert!(list(&b).is_empty() && !can_undo(&b));
        let plan = plan_import(&mut a, &imported).unwrap().unwrap();
        reset(&mut a);
        ensure_loaded(&mut a);
        assert_eq!(apply_import(&mut a, plan), Err(Error::SignedOut));
        assert!(list(&a).is_empty() && !can_undo(&a));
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
        assert_eq!((plan.plan.added_folders, plan.plan.added_playlists), (1, 2));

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
