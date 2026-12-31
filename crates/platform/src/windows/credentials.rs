//! The Credential Manager store behind `keyring-core`, and its size limits.
//!
//! Credential Manager encrypts each entry with the user's DPAPI key, so other Windows
//! users can't read it, but any program running as this user can. Entries are written
//! with `Local` persistence (this computer only) rather than the Windows store's default,
//! `Enterprise`, which copies them to other computers along with a roaming profile.

use std::sync::Arc;

use keyring_core::{CredentialStore, Error};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredEnumerateW, CredFree};
use windows::core::HSTRING;

/// The modifiers every entry is made with: the Windows store's `persistence` set to
/// `Local` (`CRED_PERSIST_LOCAL_MACHINE`).
pub const MODIFIERS: &[(&str, &str)] = &[("persistence", "Local")];

/// The most bytes one entry's secret holds: `CRED_MAX_CREDENTIAL_BLOB_SIZE`.
pub const MAX_SECRET_BYTES: usize = 2560;

/// The OS's credential store, Credential Manager, to make `keyring-core`'s default.
pub fn store() -> Result<Arc<CredentialStore>, Error> {
    Ok(windows_native_keyring_store::Store::new()?)
}

/// Credential Manager is always present on Windows.
pub async fn wait_for_service() -> Result<(), crate::Unsupported> {
    Err(crate::Unsupported(crate::Feature::SecretStorage))
}

/// Older writers could go past the current limit. Ask only for targets
/// starting with this key's chunk prefix. Never inspect a credential blob.
pub fn chunks(name: &str, service: &str) -> Result<Vec<usize>, Error> {
    let filter = HSTRING::from(format!("{name}#*"));
    let mut count = 0;
    let mut records = std::ptr::null_mut();
    // SAFETY: the string and both output slots live through the call.
    if let Err(e) = unsafe { CredEnumerateW(&filter, None, &mut count, &mut records) } {
        return if e.code() == ERROR_NOT_FOUND.to_hresult() {
            Ok(Vec::new())
        } else {
            Err(Error::NoStorageAccess(e.to_string().into()))
        };
    }
    let mut found = Vec::new();
    // SAFETY: one allocation contains count pointers, the records, and
    // their NUL-terminated target names. Nothing borrowed escapes this block.
    unsafe {
        for &record in std::slice::from_raw_parts(records, count as usize) {
            if (*record).Type == CRED_TYPE_GENERIC
                && let Ok(target) = (*record).TargetName.to_string()
                && let Some(i) = chunk_number(&target, name, service)
            {
                found.push(i);
            }
        }
        CredFree(records.cast());
    }
    found.sort_unstable();
    Ok(found)
}

fn chunk_number(target: &str, name: &str, service: &str) -> Option<usize> {
    let number = target
        .strip_prefix(name)?
        .strip_prefix('#')?
        .strip_suffix(service)?
        .strip_suffix('.')?;
    let i = number.parse::<usize>().ok()?;
    (i > 0 && number == i.to_string()).then_some(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_chunk_names_belong_to_the_store() {
        for n in [1, 63, 64, 1031, usize::MAX] {
            assert_eq!(
                chunk_number(&format!("song#{n}.test"), "song", "test"),
                Some(n)
            );
        }
        for target in [
            "song#0.test",
            "song#01.test",
            "song#+1.test",
            "song#64.test2",
            "song#64.other.test",
            "songbook#64.test",
            "song#1.test\n",
            "song#18446744073709551616.test",
        ] {
            assert_eq!(chunk_number(target, "song", "test"), None);
        }
    }
}
