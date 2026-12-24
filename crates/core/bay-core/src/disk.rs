//! Writing a file whole, for every document the apps save.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

/// Writes `bytes` to a file of its own beside `path`, flushes it, then moves it over `path`: a reader never sees half
/// a document, and a crash leaves the last whole one. Two writers of one path never share a draft.
pub fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static DRAFTS: AtomicU64 = AtomicU64::new(0);
    // Windows refuses a move while another one replaces the same file.
    static MOVING: Mutex<()> = Mutex::new(());

    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut draft = std::ffi::OsString::from(".");
    draft.push(name);
    draft.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        DRAFTS.fetch_add(1, Ordering::Relaxed)
    ));
    let draft = path.with_file_name(draft);
    let written = File::create(&draft).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    let moved = written.and_then(|()| {
        let _moving = MOVING.lock().unwrap_or_else(PoisonError::into_inner);
        fs::rename(&draft, path)
    });
    if moved.is_err() {
        let _ = fs::remove_file(&draft);
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writers_of_one_file_never_break_it_or_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let texts = ["a".repeat(20_000), "b".repeat(9_000)];
        std::thread::scope(|scope| {
            for text in &texts {
                scope.spawn(|| {
                    for _ in 0..200 {
                        replace_file(&path, text.as_bytes()).unwrap();
                        let read = fs::read_to_string(&path).unwrap();
                        assert!(texts.contains(&read), "a whole document, one or the other");
                    }
                });
            }
        });
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            1,
            "no draft is left"
        );
    }

    #[test]
    fn a_failed_move_leaves_no_draft() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        fs::create_dir_all(path.join("inside")).unwrap();
        assert!(replace_file(&path, b"{}").is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
