//! Makes a playlist with any number of songs, in their order, the same song more than once
//! too. The service makes one with up to `CREATE` songs and drops a double there without a
//! word; what is added after that keeps its doubles. A song that leads nowhere is dropped
//! without a word in both, so in the end the playlist is counted. Only matching IDs can
//! confirm individual songs, even when the playlist has the expected number of rows.
//!
//! Only a person can resume an interrupted write. An unanswered create has no known ID.
use std::collections::HashMap;
use std::time::Duration;

use crate::playlist_import::{Delivery, Item, Status, Wish};
use featherplay_core::model::{PlaylistId, TrackId};
use featherplay_ytm::{ApiError, PlaylistPrivacy};

/// The most songs of a create, and of an add.
pub(crate) const CREATE: usize = 1000;
pub(crate) const ADD: usize = 500;
/// The most songs of a playlist.
pub const MOST: usize = 5000;
/// The waits before the reads that look for what was written.
const SETTLES: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(3),
    Duration::from_secs(5),
];
/// The most letters of a name.
pub const NAME: usize = 150;

/// Where the playlist is made.
pub trait Account: Sync {
    /// Still the account it was begun for. Asked before every write.
    fn may(&self) -> bool;
    fn create(&self, new: &New) -> impl Future<Output = Result<PlaylistId, ApiError>> + Send;
    /// Returns how many came.
    fn append(
        &self,
        list: &PlaylistId,
        songs: &[TrackId],
    ) -> impl Future<Output = Result<usize, ApiError>> + Send;
    fn songs(&self, list: &PlaylistId) -> impl Future<Output = Result<Listed, ApiError>> + Send;
    /// Save delivery state before each request and after its answer. A failed save stops the write.
    fn keep(&self, _: &Wish) -> impl Future<Output = bool> + Send {
        async { true }
    }
    /// What was written takes a while to show.
    fn pause(&self, time: Duration) -> impl Future<Output = ()> + Send {
        tokio::time::sleep(time)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct New {
    pub name: String,
    pub privacy: PlaylistPrivacy,
    pub songs: Vec<TrackId>,
}

/// What a playlist lists. One that doesn't play is None: it is there, without saying which.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed(pub Vec<Option<TrackId>>, pub Option<PlaylistPrivacy>);

impl Listed {
    /// Reserve one occurrence for each earlier confirmation, even when a song
    /// moved. A missing ID cannot tell us whether the service substituted a video.
    fn confirm(&self, wish: &mut Wish) {
        let mut left = HashMap::new();
        for id in self.0.iter().flatten() {
            *left.entry(id).or_insert(0usize) += 1;
        }
        let mut take = |item: &Item| {
            let Some(n) = item.track().and_then(|track| left.get_mut(&track.id)) else {
                return false;
            };
            let found = *n > 0;
            *n = n.saturating_sub(1);
            found
        };
        for item in wish.songs.iter().filter(|item| item.added()) {
            take(item);
        }
        for item in wish.songs.iter_mut().filter(|item| item.unconfirmed()) {
            if take(item) {
                item.delivery = Delivery::Sent { confirmed: true };
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Unmade {
    Failed(ApiError),
    Unsure,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Halt {
    Unmade(Unmade),
    Failed(ApiError),
    Unanswered,
    Unkept,
    Visibility(PlaylistPrivacy),
    Read(ApiError),
}

pub async fn create_once(account: &impl Account, new: &New) -> Result<PlaylistId, Unmade> {
    if !account.may() {
        return Err(Unmade::Failed(ApiError::SignInRequired));
    }
    match account.create(new).await {
        Ok(id) if !id.0.trim().is_empty() => Ok(id),
        Err(e) if e.refused() => Err(Unmade::Failed(e)),
        _ => Err(Unmade::Unsure),
    }
}

/// Reads it once it had time to settle, again while it has fewer than `wanted`.
async fn settled(
    account: &impl Account,
    list: &PlaylistId,
    wanted: usize,
) -> Result<Listed, ApiError> {
    let mut last = Err(ApiError::NotFound);
    for wait in SETTLES {
        account.pause(wait).await;
        last = account.songs(list).await;
        if last.as_ref().is_ok_and(|now| now.0.len() >= wanted) {
            break;
        }
    }
    last
}

fn ready(wish: &mut Wish, create: bool) -> Vec<TrackId> {
    let mut seen = std::collections::HashSet::new();
    let limit = wish.room().min(if create { CREATE } else { ADD });
    let mut songs = Vec::new();
    for item in &mut wish.songs {
        if songs.len() == limit {
            break;
        }
        if item.delivery != Delivery::Unsent {
            continue;
        }
        let Some(track) = item.track() else { continue };
        // Creation drops duplicates. An append keeps them.
        if create && !seen.insert(track.id.clone()) {
            break;
        }
        songs.push(track.id.clone());
        item.delivery = Delivery::Pending;
    }
    songs
}

fn finish_part(wish: &mut Wish, sent: bool) {
    for item in &mut wish.songs {
        if item.delivery == Delivery::Pending {
            item.delivery = if sent {
                Delivery::Sent { confirmed: false }
            } else {
                Delivery::Unsent
            };
        }
    }
}

async fn keep(account: &impl Account, wish: &Wish) -> Result<(), Halt> {
    if account.keep(wish).await {
        Ok(())
    } else {
        Err(Halt::Unkept)
    }
}

/// Begins a new playlist. A saved create without an ID can never be resumed.
async fn create(account: &impl Account, wish: &mut Wish) -> Result<(), Halt> {
    if !account.may() {
        return Err(Halt::Unmade(Unmade::Failed(ApiError::SignInRequired)));
    }
    let new = New {
        name: wish.name.clone(),
        privacy: wish.writing.as_ref().unwrap().privacy,
        songs: ready(wish, true),
    };
    keep(account, wish).await?;
    let id = create_once(account, &new).await.map_err(Halt::Unmade)?;
    wish.writing.as_mut().unwrap().id = Some(id);
    finish_part(wish, true);
    keep(account, wish).await
}

/// A person's press, also after a restart. No change until the playlist and its
/// visibility are known. A second press accepts a change in visibility.
async fn resume(account: &impl Account, wish: &mut Wish) -> Result<(), Halt> {
    let id = wish.playlist().ok_or(Halt::Unmade(Unmade::Unsure))?;
    let wanted = wish
        .songs
        .iter()
        .filter(|i| i.delivery != Delivery::Unsent)
        .count();
    let now = settled(account, id, wanted).await.map_err(Halt::Read)?;
    let Some(privacy) = now.1 else {
        return Err(Halt::Read(ApiError::Parse(
            "missing playlist visibility".into(),
        )));
    };
    let writing = wish.writing.as_mut().unwrap();
    if privacy != writing.privacy {
        writing.privacy = privacy;
        writing.status = Status::VisibilityChanged;
        keep(account, wish).await?;
        return Err(Halt::Visibility(privacy));
    }
    writing.status = Status::Adding;
    if wish.pending() {
        // Even an empty read can't rule out a late write. Only a refusal
        // releases a batch for another request without choosing its rows.
        finish_part(wish, true);
        keep(account, wish).await?;
    }
    Ok(())
}

/// Only a fresh request can create. A saved request without an ID stays unknown.
pub async fn write(
    account: &impl Account,
    wish: &mut Wish,
    mut each: impl FnMut(usize) + Send,
) -> Result<(), Halt> {
    if wish.playlist().is_some() {
        resume(account, wish).await?;
    } else if wish.pending() || wish.writing.is_none() {
        return Err(Halt::Unmade(Unmade::Unsure));
    } else {
        create(account, wish).await?;
    }
    let id = wish.playlist().ok_or(Halt::Unmade(Unmade::Unsure))?.clone();
    loop {
        each(wish.sent());
        if !account.may() {
            return Err(Halt::Failed(ApiError::SignInRequired));
        }
        let part = ready(wish, false);
        if part.is_empty() {
            wish.writing.as_mut().unwrap().status = Status::Checking;
            return keep(account, wish).await;
        }
        if !account.keep(wish).await {
            finish_part(wish, false);
            return Err(Halt::Unkept);
        }
        let result = if account.may() {
            account.append(&id, &part).await
        } else {
            Err(ApiError::SignInRequired)
        };
        match result {
            Ok(_) => finish_part(wish, true),
            Err(e) if e.refused() => {
                let mut stopped = wish.clone();
                finish_part(&mut stopped, false);
                stopped.writing.as_mut().unwrap().status = Status::Refused;
                keep(account, &stopped).await?;
                *wish = stopped;
                return Err(Halt::Failed(e));
            }
            Err(_) => return Err(Halt::Unanswered),
        }
        keep(account, wish).await?;
    }
}

/// Read-only on the account. Only a choice on an unconfirmed row can release it.
pub async fn check(account: &impl Account, wish: &mut Wish) -> Result<usize, Halt> {
    let id = wish.playlist().ok_or(Halt::Unmade(Unmade::Unsure))?;
    if wish.pending() {
        return Err(Halt::Unanswered);
    }
    let now = settled(account, id, wish.sent())
        .await
        .map_err(Halt::Read)?;
    now.confirm(wish);
    let short = wish.songs.iter().any(Item::unconfirmed);
    let writing = wish.writing.as_mut().unwrap();
    writing.measured = Some(now.0.len());
    writing.status = if short {
        Status::Short
    } else {
        Status::Checked
    };
    Ok(now.0.len())
}

/// What the service refuses in a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadName {
    /// More than `NAME` letters.
    Long,
    /// A `<` and a `>` after it.
    Brackets,
}

pub fn bad_name(name: &str) -> Option<BadName> {
    let name = name.trim();
    if name.chars().count() > NAME {
        return Some(BadName::Long);
    }
    let after = name.split_once('<').map(|(_, after)| after);
    after
        .is_some_and(|after| after.contains('>'))
        .then_some(BadName::Brackets)
}

/// The name of another list, made so that the service takes it.
pub fn fitting_name(name: &str) -> String {
    // A long name can also contain a forbidden pair. Check what will be sent.
    let kept: String = name.trim().chars().take(NAME).collect();
    if bad_name(&kept) == Some(BadName::Brackets) {
        let plain = kept.replace(['<', '>'], "");
        if plain.trim().is_empty() {
            // Keep a name made entirely of brackets recognizable.
            return kept.trim_end().replace('<', "‹").replace('>', "›");
        }
        return plain.trim().to_owned();
    }
    kept.trim_end().to_owned()
}
