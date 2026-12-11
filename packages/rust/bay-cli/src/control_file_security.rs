//! The control file is a bearer token, so it may only be read from a plain file the current user owns and nobody else
//! can read. Windows checks the DACL; Unix checks the inode, owner and mode.
//!
//! Mirrors apps/cli/src/controlFileSecurity.ts.

use std::fs::Metadata;
use std::path::Path;

#[cfg(unix)]
pub fn check_control_file(
    path: &Path,
    opened: &Metadata,
    _file: &std::fs::File,
) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let named = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;

    if !opened.is_file()
        || !named.is_file()
        || named.file_type().is_symlink()
        || opened.ino() != named.ino()
        || opened.dev() != named.dev()
    {
        return Err("isn't the same regular file that was opened".to_owned());
    }

    if opened.uid() != unsafe { libc::getuid() } {
        return Err("belongs to another user".to_owned());
    }

    if opened.mode() & 0o777 != 0o600 {
        return Err("must be mode 0600".to_owned());
    }

    Ok(())
}

#[cfg(windows)]
pub fn check_control_file(
    path: &Path,
    opened: &Metadata,
    file: &std::fs::File,
) -> Result<(), String> {
    let named = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;

    if !opened.is_file() || !named.is_file() || named.file_type().is_symlink() {
        return Err("isn't the same regular file that was opened".to_owned());
    }

    check_windows_acl(file)
}

#[cfg(windows)]
fn check_windows_acl(file: &std::fs::File) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetTokenInformation,
        OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::System::SystemServices::{
        ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct HandleGuard(HANDLE);

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    struct LocalAllocGuard(PSECURITY_DESCRIPTOR);

    impl Drop for LocalAllocGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { LocalFree(self.0) };
            }
        }
    }

    let mut raw_token: HANDLE = std::ptr::null_mut();

    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token) } == 0 {
        return Err("couldn't read the current user's token".to_owned());
    }

    let token = HandleGuard(raw_token);
    let mut size: u32 = 0;
    unsafe { GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut size) };

    if size == 0 || size > 64 * 1024 {
        return Err("couldn't read the current user's SID".to_owned());
    }

    let mut user = vec![0u8; size as usize];

    if unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            user.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return Err("couldn't read the current user's SID".to_owned());
    }

    let sid: PSID = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut owner: PSID = std::ptr::null_mut();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut raw_descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle() as HANDLE,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut raw_descriptor,
        )
    };
    let _descriptor = LocalAllocGuard(raw_descriptor);

    if status != ERROR_SUCCESS
        || owner.is_null()
        || dacl.is_null()
        || sid.is_null()
        || unsafe { EqualSid(owner, sid) } == 0
    {
        return Err("doesn't have a private owner and DACL".to_owned());
    }

    let count = unsafe { (*dacl).AceCount };

    if count == 0 || count > 1024 {
        return Err("doesn't have a private DACL".to_owned());
    }

    for index in 0..u32::from(count) {
        let mut ace_ptr: *mut core::ffi::c_void = std::ptr::null_mut();

        if unsafe { GetAce(dacl, index, &mut ace_ptr) } == 0 || ace_ptr.is_null() {
            return Err("couldn't read its DACL".to_owned());
        }

        let ace = unsafe { &*(ace_ptr.cast::<ACCESS_ALLOWED_ACE>()) };

        if usize::from(ace.Header.AceSize) < std::mem::size_of::<ACCESS_ALLOWED_ACE>() {
            return Err("has an invalid DACL entry".to_owned());
        }

        let ace_type = u32::from(ace.Header.AceType);

        if ace_type == ACCESS_DENIED_ACE_TYPE {
            continue;
        }

        let ace_sid = (&raw const ace.SidStart) as PSID;

        if ace_type != ACCESS_ALLOWED_ACE_TYPE || unsafe { EqualSid(ace_sid, sid) } == 0 {
            return Err("grants access to another principal".to_owned());
        }
    }

    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs::{File, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};

    use tempfile::tempdir;

    use super::check_control_file;

    #[test]
    fn accepts_owner_only_regular_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cli-control.json");
        std::fs::write(&path, r#"{"url":"ws://127.0.0.1:1","token":"secret"}"#).unwrap();
        std::fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
        let file = File::open(&path).unwrap();
        let meta = file.metadata().unwrap();
        assert_eq!(check_control_file(&path, &meta, &file), Ok(()));
    }

    #[test]
    fn rejects_world_or_group_readable_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cli-control.json");
        std::fs::write(&path, r#"{"url":"ws://127.0.0.1:1","token":"secret"}"#).unwrap();
        std::fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
        let file = File::open(&path).unwrap();
        let meta = file.metadata().unwrap();
        assert!(check_control_file(&path, &meta, &file).is_err());
    }

    #[test]
    fn rejects_symlink_and_replaced_file() {
        let dir = tempdir().unwrap();
        let real = dir.path().join("real.json");
        let link = dir.path().join("link.json");
        std::fs::write(&real, "{}").unwrap();
        std::fs::set_permissions(&real, Permissions::from_mode(0o600)).unwrap();
        symlink(&real, &link).unwrap();
        let file = File::open(&link).unwrap();
        let meta = file.metadata().unwrap();
        assert!(check_control_file(&link, &meta, &file).is_err());

        // Replacing the file between open and stat must fail the inode check.
        let opened = File::open(&real).unwrap();
        let opened_meta = opened.metadata().unwrap();
        let replacement = dir.path().join("replacement.json");
        std::fs::write(&replacement, "{}").unwrap();
        std::fs::set_permissions(&replacement, Permissions::from_mode(0o600)).unwrap();
        std::fs::rename(&replacement, &real).unwrap();
        assert!(check_control_file(&real, &opened_meta, &opened).is_err());
    }
}
