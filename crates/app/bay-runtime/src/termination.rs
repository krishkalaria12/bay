//! SIGTERM (`kill`, and logging out or shutting down on many systems). Chromium answers it by ending the process
//! without asking the app to quit, so the app hears it first, saves, and then lets Chromium have it.

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, IntoRawFd, OwnedFd};
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

/// How long the app has to save. The system may soon force it to stop.
pub const DEADLINE: Duration = Duration::from_secs(4);

/// Held while the app saves. The process ends once it's dropped.
pub struct Saving(#[allow(dead_code)] Sender<()>);

/// What the signal handler needs, set before it's installed.
struct Heard {
    /// The process that installed it: a child between fork and exec has the handler too, and must not end this one.
    pid: libc::pid_t,
    pipe: libc::c_int,
    /// Chromium's own handler.
    previous: libc::sigaction,
}

static HEARD: OnceLock<Heard> = OnceLock::new();

/// Calls `save` on a thread of its own at the first SIGTERM. Chromium gets the signal when `save`'s `Saving` is
/// dropped, or after `deadline`. Call once, after Chromium has installed its handler.
pub fn watch(deadline: Duration, save: impl FnOnce(Saving) + Send + 'static) -> io::Result<()> {
    let (mut reader, writer) = pipe()?;
    let mut previous = unsafe { std::mem::zeroed::<libc::sigaction>() };
    // SAFETY: only reads the current handler.
    check(unsafe { libc::sigaction(libc::SIGTERM, std::ptr::null(), &mut previous) })?;
    std::thread::Builder::new()
        .name("bay-termination".into())
        .spawn(move || {
            if reader.read_exact(&mut [0]).is_err() {
                return;
            }
            let (saving, saved) = channel();
            save(Saving(saving));
            let _ = saved.recv_timeout(deadline);
            hand_on();
        })?;
    let heard = Heard {
        pid: unsafe { libc::getpid() },
        // Open for the life of the process, as the handler is.
        pipe: writer.into_raw_fd(),
        previous,
    };
    if HEARD.set(heard).is_err() {
        return Err(io::Error::other("already watching for SIGTERM"));
    }
    let mut action = unsafe { std::mem::zeroed::<libc::sigaction>() };
    action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    action.sa_flags = libc::SA_RESTART;
    // SAFETY: `on_signal` only makes async-signal-safe calls, and what it reads is set.
    check(unsafe { libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut()) })
}

/// Puts Chromium's handler back, so a second SIGTERM goes straight to it, then wakes the thread.
extern "C" fn on_signal(signal: libc::c_int) {
    let Some(heard) = HEARD.get() else { return };
    // SAFETY: sigaction, getpid, raise and write are async-signal-safe, and `heard` is never freed.
    unsafe {
        if libc::getpid() != heard.pid {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
            return;
        }
        libc::sigaction(signal, &heard.previous, std::ptr::null_mut());
        libc::write(heard.pipe, [1u8].as_ptr().cast(), 1);
    }
}

/// Sends the signal again, for Chromium.
fn hand_on() {
    let Some(heard) = HEARD.get() else { return };
    // SAFETY: plain system calls.
    unsafe {
        let mut now = std::mem::zeroed::<libc::sigaction>();
        libc::sigaction(libc::SIGTERM, std::ptr::null(), &mut now);
        // Chromium drops its handler at its first SIGTERM. If a second one has already reached it, another would kill
        // the process while Chromium saves.
        if now.sa_sigaction == heard.previous.sa_sigaction {
            libc::kill(heard.pid, libc::SIGTERM);
        }
    }
}

/// A pipe that programs the app starts don't inherit.
fn pipe() -> io::Result<(File, OwnedFd)> {
    let (reader, writer) = io::pipe()?;
    // The handler must never wait for room.
    // SAFETY: the descriptor is open.
    check(unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) })?;
    Ok((File::from(OwnedFd::from(reader)), writer.into()))
}

fn check(result: libc::c_int) -> io::Result<()> {
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitStatus};
    use std::time::Instant;

    /// Names the file a child process saves to.
    const CHILD: &str = "BAY_TERMINATION_TEST";
    const CHROMIUM_EXIT: libc::c_int = 7;

    /// Runs `test` again in a process of its own, which gets the signal.
    fn in_child(test: &str, saved: &Path) -> ExitStatus {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("termination::tests::{test}")])
            .env(CHILD, saved)
            .output()
            .unwrap()
            .status
    }

    fn child() -> Option<PathBuf> {
        std::env::var_os(CHILD).map(PathBuf::from)
    }

    fn terminate_and_wait() {
        unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
        std::thread::sleep(Duration::from_secs(20));
    }

    extern "C" fn chromium(_: libc::c_int) {
        unsafe { libc::_exit(CHROMIUM_EXIT) };
    }

    #[test]
    fn saves_before_chromium_hears_the_signal() {
        if let Some(file) = child() {
            let handler = chromium as extern "C" fn(libc::c_int) as libc::sighandler_t;
            unsafe { libc::signal(libc::SIGTERM, handler) };
            watch(DEADLINE, move |saving| {
                std::thread::sleep(Duration::from_millis(100));
                std::fs::write(file, "saved").unwrap();
                drop(saving);
            })
            .unwrap();
            return terminate_and_wait();
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("session");
        let status = in_child("saves_before_chromium_hears_the_signal", &file);
        assert_eq!(status.code(), Some(CHROMIUM_EXIT));
        assert_eq!(std::fs::read_to_string(file).unwrap(), "saved");
    }

    #[test]
    fn a_save_that_never_ends_does_not_keep_the_process() {
        if child().is_some() {
            watch(Duration::from_millis(200), std::mem::forget).unwrap();
            return terminate_and_wait();
        }
        let dir = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let status = in_child(
            "a_save_that_never_ends_does_not_keep_the_process",
            &dir.path().join("session"),
        );
        assert_eq!(status.signal(), Some(libc::SIGTERM));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_second_signal_does_not_wait_for_the_save() {
        if child().is_some() {
            watch(Duration::from_secs(20), |saving| {
                unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
                std::mem::forget(saving);
            })
            .unwrap();
            return terminate_and_wait();
        }
        let dir = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let status = in_child(
            "a_second_signal_does_not_wait_for_the_save",
            &dir.path().join("session"),
        );
        assert_eq!(status.signal(), Some(libc::SIGTERM));
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
