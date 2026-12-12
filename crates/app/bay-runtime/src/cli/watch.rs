//! Watches the userscripts' folder (UserScripts.swift start and stop): a kernel queue on macOS (or a short-interval
//! signature poll on Windows/Linux), waited on by a thread of its own, and a change told only when the scripts'
//! generation or extension differ.

use super::script_folder::ScriptFolder;

#[cfg(target_os = "macos")]
mod imp {
    use std::fs::OpenOptions;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};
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
            let queue = Self::queue()?;
            let mut last = folder.signature();
            let mut watched = open_folder(&queue, &folder);
            Self::run(queue, "bay.userscripts", move |queue, event| {
                if event.fflags & (libc::NOTE_DELETE | libc::NOTE_RENAME) != 0 {
                    watched = open_folder(queue, &folder);
                }
                if watched.is_some() {
                    let now = folder.signature();
                    if now != last {
                        last = now;
                        changed();
                    }
                }
            })
        }

        /// Watch both in-place writes and atomic replacements. The directory watch
        /// covers the interval before the first request file exists.
        pub fn file(path: PathBuf, changed: impl Fn() + Send + 'static) -> Option<Self> {
            let queue = Self::queue()?;
            let dir = open(&queue, path.parent()?)?;
            let mut file = open(&queue, &path);
            Self::run(queue, "bay.requests", move |queue, event| {
                if event.ident == dir.as_raw_fd() as libc::uintptr_t {
                    let current = std::fs::metadata(&path).ok().map(|m| m.ino());
                    let watched = file
                        .as_ref()
                        .and_then(|f| f.metadata().ok())
                        .map(|m| m.ino());
                    if current == watched {
                        return;
                    }
                    file = open(queue, &path);
                }
                changed();
            })
        }

        fn queue() -> Option<Arc<OwnedFd>> {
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
            )?;
            Some(queue)
        }

        fn run(
            queue: Arc<OwnedFd>,
            name: &str,
            mut changed: impl FnMut(&OwnedFd, libc::kevent) + Send + 'static,
        ) -> Option<Self> {
            let waits = queue.clone();
            std::thread::Builder::new()
                .name(name.to_owned())
                .spawn(move || {
                    while let Some(event) = next(&waits) {
                        if event.filter == libc::EVFILT_USER {
                            break;
                        }
                        changed(&waits, event);
                    }
                })
                .ok()?;
            Some(Self { queue })
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            let _ = register(&self.queue, STOP, libc::EVFILT_USER, 0, libc::NOTE_TRIGGER);
        }
    }

    /// The folder (made if it's missing), its changes in the queue; closing it ends them.
    fn open_folder(queue: &OwnedFd, folder: &ScriptFolder) -> Option<std::fs::File> {
        let _ = std::fs::create_dir_all(folder.path());
        open(queue, folder.path())
    }

    fn open(queue: &OwnedFd, path: &Path) -> Option<std::fs::File> {
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_EVTONLY)
            .open(path)
            .ok()?;
        register(
            queue,
            dir.as_raw_fd() as libc::uintptr_t,
            libc::EVFILT_VNODE,
            libc::EV_ADD | libc::EV_CLEAR,
            libc::NOTE_WRITE | libc::NOTE_DELETE | libc::NOTE_RENAME,
        )?;
        Some(dir)
    }

    fn register(
        queue: &OwnedFd,
        ident: libc::uintptr_t,
        filter: i16,
        flags: u16,
        fflags: u32,
    ) -> Option<()> {
        let change = libc::kevent {
            ident,
            filter,
            flags,
            fflags,
            data: 0,
            udata: ptr::null_mut(),
        };
        // SAFETY: an open queue, and one change read during the call.
        let result = unsafe {
            libc::kevent(
                queue.as_raw_fd(),
                &change,
                1,
                ptr::null_mut(),
                0,
                ptr::null(),
            )
        };
        (result == 0).then_some(())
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

#[cfg(all(test, target_os = "macos"))]
#[test]
fn request_watch_follows_creation_overwrite_and_replacement() {
    use std::{fs, sync::mpsc, time::Duration};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("request");
    let (tx, rx) = mpsc::channel();
    let read = path.clone();
    let _watch = Watch::file(path.clone(), move || {
        let _ = tx.send(fs::read_to_string(&read).ok());
    })
    .unwrap();
    let wait_for = |expected: &str| {
        loop {
            if rx.recv_timeout(Duration::from_secs(3)).unwrap().as_deref() == Some(expected) {
                break;
            }
        }
    };
    fs::write(&path, "one").unwrap();
    wait_for("one");
    fs::write(&path, "two").unwrap();
    wait_for("two");
    let replacement = dir.path().join("temp");
    fs::write(&replacement, "three").unwrap();
    fs::rename(replacement, &path).unwrap();
    wait_for("three");
    fs::write(&path, "four").unwrap();
    wait_for("four");
}
