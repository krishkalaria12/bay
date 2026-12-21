//! Watches the userscripts' folder or a single request file using `notify`.

use std::path::PathBuf;

use notify::{Event, RecommendedWatcher, RecursiveMode, Result as NotifyResult, Watcher};

use super::script_folder::ScriptFolder;

/// The folder or file watched until this is dropped.
pub struct Watch {
    _watcher: RecommendedWatcher,
}

impl Watch {
    /// `changed` is told of each change, on the watcher's thread. None when watching fails.
    pub fn start(folder: ScriptFolder, changed: impl Fn() + Send + 'static) -> Option<Self> {
        let _ = std::fs::create_dir_all(folder.path());
        let mut last = folder.signature();
        let watch_dir = folder.path().to_path_buf();
        let mut watcher = notify::recommended_watcher(move |res: NotifyResult<Event>| {
            if res.is_err() {
                return;
            }
            if !folder.path().exists() {
                let _ = std::fs::create_dir_all(folder.path());
            }
            let now = folder.signature();
            if now != last {
                last = now;
                changed();
            }
        })
        .ok()?;
        watcher
            .watch(&watch_dir, RecursiveMode::NonRecursive)
            .ok()?;
        Some(Self { _watcher: watcher })
    }

    /// Watch both in-place writes and atomic replacements. Watching the parent directory
    /// covers the interval before the first request file exists.
    pub fn file(path: PathBuf, changed: impl Fn() + Send + 'static) -> Option<Self> {
        let parent = path.parent()?.to_path_buf();
        let name = path.file_name()?.to_os_string();
        let mut watcher = notify::recommended_watcher(move |res: NotifyResult<Event>| {
            if let Ok(event) = res
                && (event.paths.is_empty()
                    || event.paths.iter().any(|p| p.file_name() == Some(&name)))
            {
                changed();
            }
        })
        .ok()?;
        watcher.watch(&parent, RecursiveMode::NonRecursive).ok()?;
        Some(Self { _watcher: watcher })
    }
}

#[cfg(test)]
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
            if rx.recv_timeout(Duration::from_secs(5)).unwrap().as_deref() == Some(expected) {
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
