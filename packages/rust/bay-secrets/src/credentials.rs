//! Generic credentials in Windows Credential Manager, written as the engine's WebUI (webui/keychain_win.cc) and sync
//! service (packages/sync/portable/SyncCryptoWindows.cpp) write them: the raw bytes, persisted on the local machine,
//! no user name, targets from [`names::windows_target`].

use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
use windows_sys::Win32::Security::Credentials::{
    CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_MAX_GENERIC_TARGET_NAME_LENGTH, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
};

use crate::names::{self, Kind};
use crate::{SecretError, wipe};

/// The NUL-terminated UTF-16 target, or None for one Windows or keychain_win.cc refuses: too long, or a connected
/// account that's empty or has a NUL (the sync service hashes any device id).
fn target(item: Kind, account: &str) -> Option<Vec<u16>> {
    if item == Kind::ConnectedAccount && (account.is_empty() || account.contains('\0')) {
        return None;
    }
    let target: Vec<u16> = names::windows_target(item, account)
        .encode_utf16()
        .collect();
    (target.len() <= CRED_MAX_GENERIC_TARGET_NAME_LENGTH as usize)
        .then(|| target.into_iter().chain([0]).collect())
}

pub fn get(item: Kind, account: &str) -> Result<Option<Vec<u8>>, SecretError> {
    let target = target(item, account).ok_or(SecretError::Invalid)?;
    let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: a NUL-terminated target; Windows allocates the credential, freed below.
    if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) } == 0 {
        // SAFETY: reads this thread's last error, straight after the call.
        return match unsafe { GetLastError() } {
            ERROR_NOT_FOUND => Ok(None),
            // ERROR_NO_SUCH_LOGON_SESSION and the rest: no store for this logon to answer.
            _ => Err(SecretError::Unavailable),
        };
    }
    // SAFETY: CredReadW succeeded, so the credential and its blob are Windows' until CredFree.
    let value = unsafe {
        let blob = std::slice::from_raw_parts_mut(
            (*credential).CredentialBlob,
            (*credential).CredentialBlobSize as usize,
        );
        let value = blob.to_vec();
        wipe(blob);
        CredFree(credential.cast());
        value
    };
    Ok(Some(value))
}

pub fn set(item: Kind, account: &str, secret: &[u8]) -> bool {
    let Some(mut target) = target(item, account) else {
        return false;
    };
    if secret.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
        return false;
    }
    // SAFETY: a plain C struct, all-zero is its empty value.
    let mut credential: CREDENTIALW = unsafe { std::mem::zeroed() };
    credential.Type = CRED_TYPE_GENERIC;
    credential.TargetName = target.as_mut_ptr();
    credential.CredentialBlobSize = secret.len() as u32;
    credential.CredentialBlob = secret.as_ptr().cast_mut();
    credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
    // SAFETY: the credential points at the target and secret, which outlive the call; Windows only reads them.
    unsafe { CredWriteW(&credential, 0) != 0 }
}

pub fn delete(item: Kind, account: &str) -> bool {
    let Some(target) = target(item, account) else {
        return false;
    };
    // SAFETY: a NUL-terminated target; the error is read straight after the call.
    unsafe {
        CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) != 0 || GetLastError() == ERROR_NOT_FOUND
    }
}
