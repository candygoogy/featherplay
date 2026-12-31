//! Secrets in the OS credential store (Windows Credential Manager; on Linux the Secret
//! Service, GNOME Keyring or KWallet; through `featherplay_platform::credentials`), service
//! `featherplay`.
//!
//! A Windows credential holds at most 2560 bytes, and a YouTube Music cookie header is
//! often longer. So a value is stored as UTF-8 bytes split into chunks: the first chunk
//! under the entry `<key>`, later ones under `<key>#1`, `<key>#2`, and so on. A value that
//! fits in one chunk is a single entry named `<key>`. Linux splits the same way.
//!
//! Without a store, reads and writes fail and retry on later calls. `get_secret` treats a
//! failed read as missing; callers that decide whether to overwrite or sign out use
//! [`read_secret`] instead. The app keeps a sign-in for the run only, and says so.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, OnceLock};

use featherplay_platform::credentials;
use keyring_core::{Entry, Error};

/// Makes the OS's store the default once it opens: what the `keyring` crate's
/// `Entry::store_status` does on Windows. A failure is never kept so a keyring that starts
/// late is picked up on the next call.
fn ensure_store() -> Result<(), Error> {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    if INSTALLED.get().is_some() {
        return Ok(());
    }
    static INIT: Mutex<()> = Mutex::new(());
    let _guard = INIT.lock().unwrap_or_else(|e| e.into_inner());
    if INSTALLED.get().is_some() {
        return Ok(());
    }
    keyring_core::set_default_store(credentials::store()?);
    let _ = INSTALLED.set(());
    Ok(())
}

const SERVICE: &str = "featherplay";
const CHUNK: usize = credentials::MAX_SECRET_BYTES;
const MAX_CHUNKS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretKey {
    YtCookies,
    LastfmSession,
    /// Whose `LastfmSession` is.
    LastfmUser,
    /// The user's own Last.fm API account, which replaces the build's.
    LastfmApiKey,
    LastfmApiSecret,
    ListenbrainzToken,
    /// Whose `ListenbrainzToken` is.
    ListenbrainzUser,
    /// The local API's bearer token.
    LocalApiToken,
    /// Authenticated proxy URL. Older entries contain only percent-encoded userinfo.
    ProxyAuth,
}

impl SecretKey {
    fn name(self) -> &'static str {
        match self {
            SecretKey::YtCookies => "yt-cookies",
            SecretKey::LastfmSession => "lastfm-session",
            SecretKey::LastfmUser => "lastfm-user",
            SecretKey::LastfmApiKey => "lastfm-api-key",
            SecretKey::LastfmApiSecret => "lastfm-api-secret",
            SecretKey::ListenbrainzToken => "listenbrainz-token",
            SecretKey::ListenbrainzUser => "listenbrainz-user",
            SecretKey::LocalApiToken => "local-api-token",
            SecretKey::ProxyAuth => "proxy-auth",
        }
    }
}

/// A credential store failure. Neither `Display` nor `Debug` shows secret values.
pub struct StoreError(Error);

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            // These variants hold the raw secret bytes; don't format them.
            Error::BadEncoding(_) | Error::BadDataFormat(..) => {
                f.write_str("credential store: badly encoded secret")
            }
            e => write!(f, "credential store: {e}"),
        }
    }
}

/// The derived `Debug` would print `keyring_core::Error`'s, which shows the secret bytes of
/// `BadEncoding` and `BadDataFormat`. This one shows the `Display` text.
impl fmt::Debug for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "StoreError({self})")
    }
}

impl std::error::Error for StoreError {}

impl From<Error> for StoreError {
    fn from(e: Error) -> Self {
        StoreError(e)
    }
}

/// The secret, or `None` if it isn't set or the store can't be read.
pub fn get_secret(k: SecretKey) -> Option<String> {
    read_secret(k).ok().flatten()
}

/// The secret; `None` only when it isn't set.
pub fn read_secret(k: SecretKey) -> Result<Option<String>, StoreError> {
    read(k.name())
}

pub fn set_secret(k: SecretKey, v: &str) -> Result<(), StoreError> {
    write(k.name(), v)
}

/// Deletes the secret. Deleting a secret that isn't set is not an error.
pub fn delete_secret(k: SecretKey) -> Result<(), StoreError> {
    if k == SecretKey::YtCookies {
        #[cfg(windows)]
        let chunks = credentials::chunks(k.name(), SERVICE)?;
        #[cfg(not(windows))]
        let chunks = Vec::new();
        return remove_login(chunks, |i| entry(k.name(), i)?.delete_credential());
    }
    remove_from(k.name(), 0)
}

/// The installed cleanup program signs out only after removing files and registration.
#[cfg(windows)]
pub fn uninstall_cleanup() -> Result<(), featherplay_platform::installer::UninstallError> {
    featherplay_platform::installer::uninstall(|| {
        remove_all(
            |key| credentials::chunks(key.name(), SERVICE),
            |key, i| entry(key.name(), i)?.delete_credential(),
        )
        .map_err(|e| e.to_string())
    })
}

#[cfg(any(windows, test))]
fn remove_all(
    chunks: impl Fn(SecretKey) -> Result<Vec<usize>, Error>,
    mut delete: impl FnMut(SecretKey, usize) -> Result<(), Error>,
) -> Result<(), StoreError> {
    for key in [
        SecretKey::LastfmSession,
        SecretKey::LastfmUser,
        SecretKey::LastfmApiKey,
        SecretKey::LastfmApiSecret,
        SecretKey::ListenbrainzToken,
        SecretKey::ListenbrainzUser,
        SecretKey::LocalApiToken,
        SecretKey::ProxyAuth,
        SecretKey::YtCookies,
    ] {
        remove_login(chunks(key)?, |i| delete(key, i))?;
    }
    Ok(())
}

/// Remove older, oversized tails first. A gap must not hide a later entry.
/// Stop on a refusal so the head stays until the entire tail is gone.
fn remove_login(
    chunks: Vec<usize>,
    mut delete: impl FnMut(usize) -> Result<(), Error>,
) -> Result<(), StoreError> {
    let legacy = chunks.into_iter().rev().filter(|&i| i >= MAX_CHUNKS);
    for i in legacy.chain((0..MAX_CHUNKS).rev()) {
        match delete(i) {
            Ok(()) | Err(Error::NoEntry) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn entry(name: &str, chunk: usize) -> Result<Entry, Error> {
    ensure_store()?;
    let modifiers: HashMap<&str, &str> = credentials::MODIFIERS.iter().copied().collect();
    if chunk == 0 {
        Entry::new_with_modifiers(SERVICE, name, &modifiers)
    } else {
        Entry::new_with_modifiers(SERVICE, &format!("{name}#{chunk}"), &modifiers)
    }
}

fn read(name: &str) -> Result<Option<String>, StoreError> {
    let mut bytes = Vec::new();
    for chunk in 0.. {
        match entry(name, chunk)?.get_secret() {
            Ok(part) => bytes.extend_from_slice(&part),
            Err(Error::NoEntry) if chunk > 0 => break,
            Err(Error::NoEntry) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
    let secret = String::from_utf8(bytes);
    Ok(Some(
        secret.map_err(|e| Error::BadEncoding(e.into_bytes()))?,
    ))
}

fn write(name: &str, v: &str) -> Result<(), StoreError> {
    #[cfg(windows)]
    check_length(v.len())?;
    let bytes = v.as_bytes();
    let chunks: Vec<&[u8]> = if bytes.is_empty() {
        vec![bytes]
    } else {
        bytes.chunks(CHUNK).collect()
    };
    for (i, part) in chunks.iter().enumerate() {
        entry(name, i)?.set_secret(part)?;
    }
    // Drop chunks left over from a longer previous value.
    remove_from(name, chunks.len())
}

#[cfg(any(windows, test))]
fn check_length(bytes: usize) -> Result<(), StoreError> {
    let limit = CHUNK * MAX_CHUNKS;
    if bytes > limit {
        return Err(Error::TooLong("secret".to_owned(), limit as u32).into());
    }
    Ok(())
}

/// Deletes chunk `first` and every chunk after it, stopping at the first missing one.
fn remove_from(name: &str, first: usize) -> Result<(), StoreError> {
    for chunk in first.. {
        let part = entry(name, chunk)?;
        let result = trim_part(name, part.delete_credential(), || {
            part.get_secret()?;
            part.set_secret(&[])
        });
        match result {
            Ok(()) => {}
            Err(Error::NoEntry) => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// A shorter replacement can still overwrite a tail the store won't delete.
/// Only blank an existing part. Never create an empty entry beyond the end.
fn trim_part(
    name: &str,
    removed: Result<(), Error>,
    blank: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    match removed {
        Ok(()) | Err(Error::NoEntry) => removed,
        Err(_) if name == SecretKey::YtCookies.name() => blank(),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_is_removed_tail_first_even_across_a_gap() {
        let mut parts = [true, true, false, true];
        let remove = |refused: Option<usize>, parts: &mut [bool]| {
            remove_login(Vec::new(), |i| {
                if Some(i) == refused {
                    Err(Error::NoStorageAccess("locked".into()))
                } else if parts.get_mut(i).is_some_and(std::mem::take) {
                    Ok(())
                } else {
                    Err(Error::NoEntry)
                }
            })
        };
        assert!(remove(Some(1), &mut parts).is_err());
        assert_eq!(parts, [true, true, false, false]);
        remove(None, &mut parts).unwrap();
        assert_eq!(parts, [false; 4]);
    }

    #[test]
    fn a_shorter_login_overwrites_an_undeletable_tail() {
        let mut tail = b"old cookies".to_vec();
        let refused = Err(Error::NoStorageAccess("locked".into()));
        trim_part(SecretKey::YtCookies.name(), refused, || {
            tail.clear();
            Ok(())
        })
        .unwrap();
        assert!(tail.is_empty());
    }

    #[test]
    fn store_errors_never_show_the_secret() {
        let secret = b"SAPISID=secret-value".to_vec();
        let errors = [
            StoreError(Error::BadEncoding(secret.clone())),
            StoreError(Error::BadDataFormat(secret, "bad".into())),
        ];
        for e in &errors {
            assert!(!format!("{e}").contains("secret-value"));
            assert!(!format!("{e:?}").contains("secret-value"));
            assert!(
                !format!("{e:?}").contains("83, 65, 80"),
                "raw bytes in {e:?}"
            );
        }
    }

    #[test]
    fn old_login_tails_outside_the_write_limit_are_removed_first() {
        let mut removed = Vec::new();
        remove_login(vec![2, 64, 1031], |i| {
            removed.push(i);
            Err(Error::NoEntry)
        })
        .unwrap();
        assert_eq!(
            removed,
            [1031, 64]
                .into_iter()
                .chain((0..64).rev())
                .collect::<Vec<_>>()
        );
        assert!(check_length(CHUNK * 64).is_ok());
        assert!(check_length(CHUNK * 64 + 1).is_err());
    }

    #[test]
    fn the_uninstaller_deletes_every_secret() {
        let mut removed = Vec::new();
        remove_all(
            |_| Ok(vec![63, 64, 1031]),
            |key, i| {
                removed.push((key, i));
                Err(Error::NoEntry)
            },
        )
        .unwrap();
        // Keep the exhaustive match so a new secret needs a test here.
        for key in [
            SecretKey::YtCookies,
            SecretKey::LastfmSession,
            SecretKey::LastfmUser,
            SecretKey::LastfmApiKey,
            SecretKey::LastfmApiSecret,
            SecretKey::ListenbrainzToken,
            SecretKey::ListenbrainzUser,
            SecretKey::LocalApiToken,
            SecretKey::ProxyAuth,
        ] {
            match key {
                SecretKey::YtCookies
                | SecretKey::LastfmSession
                | SecretKey::LastfmUser
                | SecretKey::LastfmApiKey
                | SecretKey::LastfmApiSecret
                | SecretKey::ListenbrainzToken
                | SecretKey::ListenbrainzUser
                | SecretKey::LocalApiToken
                | SecretKey::ProxyAuth => {}
            }
            for i in (0..=64).chain([1031]) {
                assert!(removed.contains(&(key, i)));
            }
        }
        assert_eq!(removed.len(), 9 * 66);
        assert!(
            remove_all(
                |_| Ok(vec![]),
                |_, _| Err(Error::NoStorageAccess("locked".into()))
            )
            .is_err()
        );
        assert!(check_length(CHUNK * 64).is_ok());
        assert!(check_length(CHUNK * 64 + 1).is_err());
    }

    /// Touches the real store (Credential Manager; the Secret Service on Linux), under a
    /// test-only name. Run with `--ignored`.
    #[test]
    #[ignore = "writes to the OS credential store"]
    fn live_set_get_delete() {
        const NAME: &str = "store-live-test";
        let long: String = "k=v; ".repeat(1100) + "é";
        assert!(long.len() > 2 * CHUNK);

        write(NAME, &long).unwrap();
        assert_eq!(read(NAME).unwrap().as_deref(), Some(long.as_str()));
        for chunk in 0..3 {
            let attrs = entry(NAME, chunk).unwrap().get_attributes().unwrap();
            for &(name, value) in credentials::MODIFIERS {
                assert_eq!(attrs[name], value, "chunk {chunk}");
            }
        }

        write(NAME, "short").unwrap();
        assert_eq!(read(NAME).unwrap().as_deref(), Some("short"));
        assert!(matches!(
            entry(NAME, 1).unwrap().get_secret(),
            Err(Error::NoEntry)
        ));

        remove_from(NAME, 0).unwrap();
        assert_eq!(read(NAME).unwrap(), None);
        remove_from(NAME, 0).unwrap();
    }
}
