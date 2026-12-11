//! C ABI (`include/bay_import.h`), linked into the Windows and Linux engine through `bay-desktop`: Bay's own saved
//! passwords, which phone sync reads there. Import itself runs in the app (bay-app import::native).

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use serde_json::Value;
use zeroize::Zeroizing;

use crate::readers::Cancel;
use crate::secrets::{Opener, Unlock};
use crate::wipe;

/// Takes the plain bytes an opener gives.
pub type BayImportPut = unsafe extern "C" fn(sink: *mut c_void, plain: *const u8, length: usize);

/// Opens a sealed value (the engine's OSCrypt): gives the plain bytes to `put` with `sink` and answers true, or
/// answers false. On the reading thread.
pub type BayImportOpener = Option<
    unsafe extern "C" fn(
        context: *mut c_void,
        sealed: *const u8,
        length: usize,
        sink: *mut c_void,
        put: BayImportPut,
    ) -> bool,
>;

fn text(raw: *const c_char) -> Option<PathBuf> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: as the caller's: null or a valid string.
    unsafe { CStr::from_ptr(raw) }
        .to_str()
        .ok()
        .map(PathBuf::from)
}

/// Bay's own saved passwords in the engine profile folder `profile`, as JSON: `[{origin, url, username, password,
/// created}]`, `[]` with none, `null` when one won't open. On Windows `root` holds Bay's Local State, and elsewhere
/// `opener` (with `context`) opens them. Free the answer with `bay_import_string_free`.
///
/// # Safety
/// `profile` and `root` must be null or valid strings, and `opener` take `context` for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_import_engine_passwords(
    profile: *const c_char,
    root: *const c_char,
    opener: BayImportOpener,
    context: *mut c_void,
) -> *mut c_char {
    let mut answer = text(profile).map_or(Value::Null, |profile| {
        #[cfg(windows)]
        let Some(Ok(key)) = text(root).map(|root| crate::desktop::windows_key(&root)) else {
            return Value::Null;
        };
        #[cfg(windows)]
        let (_, _, mut open) = (opener, context, |sealed: &[u8]| {
            crate::desktop::open_windows(sealed, Some(&key))
        });
        #[cfg(not(windows))]
        let Some(opener) = opener else {
            return Value::Null;
        };
        #[cfg(not(windows))]
        let (_, mut open) = (root, |sealed: &[u8]| hook(opener, context, sealed));
        let mut unlock = Unlock {
            key: None,
            unsealed_is_plain: false,
            opener: Some(&mut open as Opener<'_>),
        };
        let never = AtomicBool::new(false);
        crate::desktop::engine_passwords(&profile, &mut unlock, Cancel(&never))
            .unwrap_or(Value::Null)
    });
    let text = Zeroizing::new(answer.to_string());
    wipe(&mut answer);
    CString::new(text.as_bytes()).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// What the host's opener gives for `sealed`.
#[cfg(not(windows))]
fn hook(
    opener: unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut c_void, BayImportPut) -> bool,
    context: *mut c_void,
    sealed: &[u8],
) -> Option<crate::secrets::Plain> {
    unsafe extern "C" fn put(sink: *mut c_void, bytes: *const u8, length: usize) {
        if !bytes.is_null() {
            // SAFETY: the opener gives `length` readable bytes, and `sink` is the vector below for this call.
            unsafe {
                (*sink.cast::<Vec<u8>>())
                    .extend_from_slice(std::slice::from_raw_parts(bytes, length))
            };
        }
    }
    let mut plain = Zeroizing::new(Vec::new());
    let sink: *mut Vec<u8> = &mut *plain;
    // SAFETY: as the caller's: the opener takes its own context and these bytes for this call.
    let opened = unsafe { opener(context, sealed.as_ptr(), sealed.len(), sink.cast(), put) };
    opened.then_some(plain)
}

/// Frees an answer from `bay_import_engine_passwords`, wiping it first (it holds passwords).
///
/// # Safety
/// `text` must be null or come from this library, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_import_string_free(text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: as the caller's.
        let mut bytes = unsafe { CString::from_raw(text) }.into_bytes_with_nul();
        for byte in &mut bytes {
            // SAFETY: a byte of the vector, written in place.
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    unsafe extern "C" fn refuse(
        _: *mut c_void,
        _: *const u8,
        _: usize,
        _: *mut c_void,
        _: BayImportPut,
    ) -> bool {
        false
    }

    fn passwords(profile: &std::path::Path, opener: BayImportOpener) -> Value {
        let profile = CString::new(profile.to_string_lossy().as_bytes()).unwrap();
        // SAFETY: valid strings and an opener that ignores its context.
        let answer = unsafe {
            bay_import_engine_passwords(
                profile.as_ptr(),
                std::ptr::null(),
                opener,
                std::ptr::null_mut(),
            )
        };
        // SAFETY: an answer this library gave, freed once.
        let value =
            serde_json::from_str(&unsafe { CStr::from_ptr(answer) }.to_string_lossy()).unwrap();
        unsafe { bay_import_string_free(answer) };
        value
    }

    #[test]
    fn a_profile_without_passwords_answers_none_and_no_opener_answers_null() {
        let profile = tempfile::tempdir().unwrap();
        assert_eq!(
            passwords(profile.path(), Some(refuse)),
            serde_json::json!([])
        );
        assert_eq!(passwords(profile.path(), None), Value::Null);
    }

    #[test]
    fn an_invalid_utf8_profile_is_unreadable_instead_of_an_empty_snapshot() {
        let profile = CString::new(b"/invalid-profile-\xff".as_slice()).unwrap();
        // SAFETY: a valid C string and an opener that ignores its context.
        let answer = unsafe {
            bay_import_engine_passwords(
                profile.as_ptr(),
                std::ptr::null(),
                Some(refuse),
                std::ptr::null_mut(),
            )
        };
        // SAFETY: an answer this library gave, freed once.
        assert_eq!(unsafe { CStr::from_ptr(answer) }.to_bytes(), b"null");
        unsafe { bay_import_string_free(answer) };
    }
}
