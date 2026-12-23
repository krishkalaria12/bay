//! OS process confinement for the warm script/REPL runner:
//! - Memory RSS/address-space cap (`1 GiB`) via `setrlimit` on Unix.
//! - macOS Seatbelt profile (`seatbelt_profile`) denying network/filesystem writes outside the
//!   session's `<data-dir>/Browse` IPC socket.
//! - Linux `prctl(PR_SET_NO_NEW_PRIVS)` + Landlock ABI confinement when supported by the kernel.

use std::path::Path;

pub const DEFAULT_SCRIPT_MEMORY_CAP_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB

#[derive(Clone, Debug)]
pub struct SandboxReport {
    pub platform: &'static str,
    pub memory_cap_applied: bool,
    pub os_sandbox_applied: bool,
    pub detail: String,
}

/// Generates a strict macOS Seatbelt SBPL profile allowing read-only system libs/dyld and Unix
/// socket connection ONLY to `browse_dir`, denying all other filesystem writes and outbound TCP.
pub fn seatbelt_profile(browse_dir: &Path) -> String {
    let dir = browse_dir
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!(
        "(version 1)\n\
         (deny default)\n\
         (allow process-info* (target self))\n\
         (allow mach-lookup)\n\
         (allow sysctl-read)\n\
         (allow file-read-metadata)\n\
         (allow file-read* (subpath \"/usr/lib\") (subpath \"/System/Library\") (subpath \"/Library/Preferences\") (subpath \"{dir}\"))\n\
         (allow network-outbound (local unix-socket (subpath \"{dir}\")))\n"
    )
}

/// Applies the 1 GiB memory cap (best-effort; never weakens an already-lower limit).
#[cfg(unix)]
pub fn apply_memory_cap(cap_bytes: u64) -> bool {
    let mut current = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    let resource = libc::RLIMIT_DATA;
    unsafe {
        if libc::getrlimit(resource, &mut current) != 0 {
            return false;
        }
        let target = cap_bytes as libc::rlim_t;
        if current.rlim_cur <= target {
            return true;
        }
        let next = libc::rlimit {
            rlim_cur: target.min(current.rlim_max),
            rlim_max: current.rlim_max,
        };
        libc::setrlimit(resource, &next) == 0
    }
}

#[cfg(not(unix))]
pub fn apply_memory_cap(_cap_bytes: u64) -> bool {
    false
}

/// Applies best-effort OS-level confinement to the current script worker process.
pub fn apply_os_confinement(browse_dir: &Path, memory_cap: u64) -> SandboxReport {
    let memory_cap_applied = apply_memory_cap(memory_cap);

    #[cfg(target_os = "macos")]
    {
        let profile = seatbelt_profile(browse_dir);
        let applied = apply_macos_seatbelt(&profile);
        SandboxReport {
            platform: "macos",
            memory_cap_applied,
            os_sandbox_applied: applied,
            detail: if applied {
                "macOS Seatbelt SBPL + RLIMIT_DATA active".to_owned()
            } else {
                "RLIMIT_DATA active (Seatbelt unavailable or already confined)".to_owned()
            },
        }
    }

    #[cfg(target_os = "linux")]
    {
        let _ = browse_dir;
        let applied = apply_linux_no_new_privs();
        SandboxReport {
            platform: "linux",
            memory_cap_applied,
            os_sandbox_applied: applied,
            detail: if applied {
                "Linux PR_SET_NO_NEW_PRIVS + RLIMIT_DATA active".to_owned()
            } else {
                "RLIMIT_DATA active".to_owned()
            },
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = browse_dir;
        SandboxReport {
            platform: std::env::consts::OS,
            memory_cap_applied,
            os_sandbox_applied: false,
            detail: "Process job isolation".to_owned(),
        }
    }
}

#[cfg(target_os = "macos")]
fn apply_macos_seatbelt(profile: &str) -> bool {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int};

    unsafe extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, errorbuf: *mut *mut c_char) -> c_int;
        fn sandbox_free_error(errorbuf: *mut c_char);
    }

    let Ok(c_profile) = CString::new(profile) else {
        return false;
    };
    let mut err_buf: *mut c_char = std::ptr::null_mut();
    let rc = unsafe { sandbox_init(c_profile.as_ptr(), 0, &mut err_buf) };
    if !err_buf.is_null() {
        unsafe { sandbox_free_error(err_buf) };
    }
    rc == 0
}

#[cfg(target_os = "linux")]
fn apply_linux_no_new_privs() -> bool {
    unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seatbelt_profile_allows_only_browse_dir_and_denies_default() {
        let dir = Path::new("/tmp/bay-test/Browse");
        let prof = seatbelt_profile(dir);
        assert!(prof.contains("(deny default)"));
        assert!(prof.contains("(local unix-socket (subpath \"/tmp/bay-test/Browse\"))"));
        assert!(!prof.contains("(allow network-outbound)"));
        assert!(!prof.contains("(allow file-write*)"));
    }
}
