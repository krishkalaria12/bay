//! The plugin receives data only through its inherited protocol pipes. No
//! filesystem paths, Mach services or network destinations need exceptions.
use std::ffi::{CStr, c_char, c_int};
use std::io;

#[link(name = "sandbox")]
unsafe extern "C" {
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
    fn sandbox_free_error(error: *mut c_char);
}

/// # Safety
/// This dedicated child must own all non-stdio descriptors exclusively, before
/// starting threads or acquiring any handles of its own.
pub(super) unsafe fn enter() -> io::Result<()> {
    // Seatbelt does not revoke open descriptors. Close inherited handles
    // other than the protocol pipes and null stderr. Drop the directory
    // iterator before checking so its own descriptor is no longer open.
    let descriptors = std::fs::read_dir("/dev/fd")?
        .map(|entry| {
            entry?
                .file_name()
                .to_string_lossy()
                .parse::<c_int>()
                .map_err(io::Error::other)
        })
        .collect::<io::Result<Vec<_>>>()?;
    for fd in descriptors.into_iter().filter(|&fd| fd > 2) {
        // SAFETY: the startup contract transfers all inherited descriptors to
        // this child. EBADF is expected for the directory iterator itself.
        if unsafe { libc::close(fd) } != 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EBADF) {
                return Err(error);
            }
        }
    }
    apply(c"(version 1) (deny default)")
}

fn apply(profile: &CStr) -> io::Result<()> {
    let mut error = std::ptr::null_mut();
    // SAFETY: zero selects an inline, NUL-terminated profile. The diagnostic
    // out-pointer is writable and any allocation belongs to libsandbox.
    let status = unsafe { sandbox_init(profile.as_ptr(), 0, &mut error) };
    if !error.is_null() {
        // SAFETY: release the diagnostic exactly once, without logging it.
        unsafe { sandbox_free_error(error) };
    }
    if status != 0 {
        return Err(io::Error::other("could not sandbox plugin host"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::process::{Command, Stdio};

    #[test]
    fn isolated_host() {
        if std::env::var_os("BAY_SANDBOX_FIXTURE").is_none() {
            return;
        }
        let address = std::env::var("BAY_SANDBOX_FIXTURE").unwrap();
        if address == "invalid" {
            assert!(apply(c"(invalid-profile)").is_err());
            return;
        }
        use std::os::fd::IntoRawFd;
        let fd = std::fs::File::open("secret").unwrap().into_raw_fd();
        // SAFETY: only this fixture runs in the child. The file above ceded ownership.
        unsafe {
            if std::env::var_os("SCRATCH").is_some() {
                super::super::serve_scratch().unwrap();
            } else {
                super::super::serve().unwrap();
            }
            assert_eq!(libc::fcntl(fd, libc::F_GETFD), -1);
        }
        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EBADF));
        for error in [
            std::fs::read("secret").unwrap_err(),
            std::fs::write("created", "x").unwrap_err(),
            TcpStream::connect(address).unwrap_err(),
            TcpListener::bind("127.0.0.1:0").unwrap_err(),
            Command::new("/usr/bin/true").status().unwrap_err(),
        ] {
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        }
    }

    fn fixture_command() -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "host::sandbox::tests::isolated_host",
                "--nocapture",
            ])
            .env_clear();
        command
    }

    #[test]
    fn rejects_invalid_sandbox_profile() {
        let output = fixture_command()
            .env("BAY_SANDBOX_FIXTURE", "invalid")
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    }

    #[test]
    fn denies_ambient_authority_and_preserves_bridge() {
        for scratch in [false, true] {
            let fixture = tempfile::tempdir().unwrap();
            let dir = fixture.path();
            std::fs::write(dir.join("secret"), "fixture").unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let mut child = fixture_command()
                .env(
                    "BAY_SANDBOX_FIXTURE",
                    listener.local_addr().unwrap().to_string(),
                )
                .envs(scratch.then_some(("SCRATCH", "1")))
                .current_dir(dir)
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(
                    br#"{"kind":"start","source":"console.log((await bay.settings.get()).marker)"}
{"ok":{"marker":"approved"}}
"#,
                )
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(!dir.join("created").exists());

            let stdout = String::from_utf8(output.stdout).unwrap();
            assert!(
                output.status.success(),
                "{stdout} {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(stdout.contains(r#""call":"settings.get""#), "{stdout}");
            assert!(stdout.contains(r#""logs":["approved"]"#), "{stdout}");
        }
    }
}
