//! Watches the userscripts' folder (UserScripts.swift start and stop): a kernel queue on macOS (or a short-interval
//! signature poll on Windows/Linux), waited on by a thread of its own, and a change told only when the scripts'
//! generation or extension differ.

use super::script_folder::ScriptFolder;

#[cfg(target_os = "macos")]
mod imp {
    use std::fs::OpenOptions;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::fs::OpenOptionsExt;
    use std::ptr;
    use std::sync::Arc;

    use super::ScriptFolder;

    /// Wakes the thread to stop it.
    const STOP: libc::uintptr_t = 1;

    /// The folder watched until this is dropped.
    pub struct Watch {
        queue: Arc<OwnedFd>,
    }

    impl Watch {
        /// `changed` is told of each change, on the watch's own thread. None when the kernel gives no queue.
        pub fn start(folder: ScriptFolder, changed: impl Fn() + Send + 'static) -> Option<Self> {
            // SAFETY: a new descriptor, checked before it's owned.
            let queue = unsafe {
                let fd = libc::kqueue();
                if fd < 0 {
                    return None;
                }
                Arc::new(OwnedFd::from_raw_fd(fd))
            };
            register(
                &queue,
                STOP,
                libc::EVFILT_USER,
                libc::EV_ADD | libc::EV_CLEAR,
                0,
            );
            let mut last = folder.signature();
            let mut watched = open(&queue, &folder);
            let waits = queue.clone();
            std::thread::Builder::new()
                .name("bay.userscripts".to_owned())
                .spawn(move || {
                    while let Some(event) = next(&waits) {
                        if event.filter == libc::EVFILT_USER {
                            break;
                        }
                        // Moved or deleted: the folder now at the path is the one to watch.
                        if event.fflags & (libc::NOTE_DELETE | libc::NOTE_RENAME) != 0 {
                            drop(watched.take());
                            watched = open(&waits, &folder);
                        }
                        let now = folder.signature();
                        if now != last {
                            last = now;
                            changed();
                        }
                    }
                })
                .ok()?;
            Some(Self { queue })
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            register(&self.queue, STOP, libc::EVFILT_USER, 0, libc::NOTE_TRIGGER);
        }
    }

    /// The folder (made if it's missing), its changes in the queue; closing it ends them.
    fn open(queue: &OwnedFd, folder: &ScriptFolder) -> Option<std::fs::File> {
        let _ = std::fs::create_dir_all(folder.path());
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_EVTONLY)
            .open(folder.path())
            .ok()?;
        register(
            queue,
            dir.as_raw_fd() as libc::uintptr_t,
            libc::EVFILT_VNODE,
            libc::EV_ADD | libc::EV_CLEAR,
            libc::NOTE_WRITE | libc::NOTE_DELETE | libc::NOTE_RENAME,
        );
        Some(dir)
    }

    fn register(queue: &OwnedFd, ident: libc::uintptr_t, filter: i16, flags: u16, fflags: u32) {
        let change = libc::kevent {
            ident,
            filter,
            flags,
            fflags,
            data: 0,
            udata: ptr::null_mut(),
        };
        // SAFETY: an open queue, and one change read during the call.
        unsafe {
            libc::kevent(
                queue.as_raw_fd(),
                &change,
                1,
                ptr::null_mut(),
                0,
                ptr::null(),
            )
        };
    }

    /// The queue's next event, waited for; None when it fails.
    fn next(queue: &OwnedFd) -> Option<libc::kevent> {
        loop {
            let mut event = libc::kevent {
                ident: 0,
                filter: 0,
                flags: 0,
                fflags: 0,
                data: 0,
                udata: ptr::null_mut(),
            };
            // SAFETY: an open queue, and room for the one event asked for.
            let count = unsafe {
                libc::kevent(
                    queue.as_raw_fd(),
                    ptr::null(),
                    0,
                    &mut event,
                    1,
                    ptr::null(),
                )
            };
            if count == 1 {
                return Some(event);
            }
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                return None;
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    use super::ScriptFolder;

    const POLL_INTERVAL: Duration = Duration::from_millis(100);

    /// The folder watched until this is dropped.
    pub struct Watch {
        stop: Arc<(Mutex<bool>, Condvar)>,
    }

    impl Watch {
        /// `changed` is told of each change, on the watch's own thread.
        pub fn start(folder: ScriptFolder, changed: impl Fn() + Send + 'static) -> Option<Self> {
            let _ = std::fs::create_dir_all(folder.path());
            let mut last = folder.signature();
            let stop = Arc::new((Mutex::new(false), Condvar::new()));
            let signal = stop.clone();
            std::thread::Builder::new()
                .name("bay.userscripts".to_owned())
                .spawn(move || {
                    let (lock, cv) = &*signal;
                    let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                    while !*stopped {
                        let (guard, _) = cv
                            .wait_timeout(stopped, POLL_INTERVAL)
                            .unwrap_or_else(|e| e.into_inner());
                        stopped = guard;
                        if *stopped {
                            break;
                        }
                        drop(stopped);
                        if !folder.path().exists() {
                            let _ = std::fs::create_dir_all(folder.path());
                        }
                        let now = folder.signature();
                        if now != last {
                            last = now;
                            changed();
                        }
                        stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                    }
                })
                .ok()?;
            Some(Self { stop })
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            let (lock, cv) = &*self.stop;
            *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
            cv.notify_all();
        }
    }
}

pub use imp::Watch;

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_new_generation_is_told_and_the_status_isnt() {
        let data = tempfile::tempdir().unwrap();
        let folder = ScriptFolder::new(data.path());
        let (to, changes) = channel();
        let soon = Duration::from_secs(5);
        let watch = Watch::start(folder.clone(), move || {
            let _ = to.send(());
        })
        .unwrap();
        folder.write_status(r#"{"generation":1}"#).unwrap();
        assert_eq!(
            changes.recv_timeout(Duration::from_millis(200)),
            Err(RecvTimeoutError::Timeout)
        );
        let publish = |generation: &str| {
            fs::write(folder.path().join(".next"), generation).unwrap();
            fs::rename(
                folder.path().join(".next"),
                folder.path().join("generation"),
            )
            .unwrap();
        };
        publish("2\n");
        assert_eq!(changes.recv_timeout(soon), Ok(()));
        // The folder replaced: the new one is watched.
        fs::rename(folder.path(), data.path().join("old")).unwrap();
        assert_eq!(changes.recv_timeout(soon), Ok(()), "its scripts are gone");
        publish("3\n");
        assert_eq!(changes.recv_timeout(soon), Ok(()));
        // Stopped, its thread ends and lets go of the sender.
        drop(watch);
        assert_eq!(
            changes.recv_timeout(soon),
            Err(RecvTimeoutError::Disconnected)
        );
    }
}
