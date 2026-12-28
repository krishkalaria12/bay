//! A database another browser may have open, read without touching it: the file and its WAL or journal are copied
//! into a private temporary directory before SQLite opens anything (even a read-only connection may create `-shm`
//! beside the original), the copy is checked against the original, and SQLite reads the private copy directly with
//! memory-mapped read pragmas instead of duplicating the whole database into `:memory:`.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::{Connection, OpenFlags};

use crate::failure::{Failure, Result};

pub struct Snapshot {
    // Field drop order matters: `db` closes the SQLite handle before `_scratch` deletes the temp folder.
    db: Connection,
    _scratch: Scratch,
}

/// A file's modification time and size, or `None` when it's missing.
fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// A new private folder in the temporary directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|_| Failure::new("unreadable", "Couldn’t create database snapshot"))?;
        let name = hex::encode(bytes);
        let path = std::env::temp_dir().join(format!("bay-import-{name}"));
        #[cfg(unix)]
        let created =
            std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                .create(&path);
        #[cfg(not(unix))]
        let created = std::fs::create_dir(&path);
        created.map_err(|_| Failure::new("unreadable", "Couldn’t create database snapshot"))?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SIDECARS: [&str; 2] = ["-wal", "-journal"];

/// Why a file that stayed as it was couldn't be copied.
fn copy_failure(error: &std::io::Error) -> Failure {
    if matches!(
        error.kind(),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded
    ) {
        Failure::new(
            "diskFull",
            "There isn’t enough disk space to read the other browser’s data",
        )
    } else {
        Failure::new(
            "unreadable",
            "Couldn’t copy the source database. Close the browser and try again",
        )
    }
}

/// Copies `path` and its sidecars to `copy`. It fails when they changed meanwhile, or couldn't be copied.
fn copy_stable(path: &Path, copy: &Path) -> Result<()> {
    let before =
        stamp(path).ok_or_else(|| Failure::new("notFound", "Source database is unavailable"))?;
    let sidecars: Vec<_> = SIDECARS
        .iter()
        .map(|suffix| stamp(&with_suffix(path, suffix)))
        .collect();
    let copied = (|| -> std::io::Result<()> {
        std::fs::copy(path, copy)?;
        // Owner read and write only, whatever the original allowed.
        #[cfg(unix)]
        std::fs::set_permissions(copy, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        #[cfg(not(unix))]
        {
            let mut permissions = std::fs::metadata(copy)?.permissions();
            #[allow(
                clippy::permissions_set_readonly_false,
                reason = "Windows has no world-writable bit"
            )]
            permissions.set_readonly(false);
            std::fs::set_permissions(copy, permissions)?;
        }
        for (suffix, sidecar) in SIDECARS.iter().zip(&sidecars) {
            let destination = with_suffix(copy, suffix);
            let _ = std::fs::remove_file(&destination);
            if sidecar.is_some() {
                std::fs::copy(with_suffix(path, suffix), &destination)?;
            }
        }
        Ok(())
    })();
    let unchanged = stamp(path) == Some(before)
        && SIDECARS
            .iter()
            .zip(&sidecars)
            .all(|(suffix, sidecar)| stamp(&with_suffix(path, suffix)) == *sidecar);
    if !unchanged {
        return Err(Failure::new(
            "unreadable",
            "The source database changed while copying. Close the browser and try again",
        ));
    }
    copied.map_err(|error| copy_failure(&error))
}

impl Snapshot {
    pub fn open(path: &Path) -> Result<Self> {
        let scratch = Scratch::new()?;
        let copy = scratch.0.join("snapshot.sqlite");
        copy_stable(path, &copy)
            .or_else(|_| copy_stable(path, &copy))
            .or_else(|_| copy_stable(path, &copy))?;
        let db = Connection::open_with_flags(
            &copy,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|_| Failure::new("unreadable", "Close the source browser and try again"))?;
        let _ = db.busy_timeout(Duration::from_secs(1));
        // Validate the snapshot (also recovers any copied WAL/journal cleanly) before switching to query_only.
        db.query_row("SELECT count(*) FROM sqlite_master", [], |row| {
            row.get::<_, i64>(0)
        })
        .map_err(|_| {
            Failure::new(
                "unreadable",
                "The source database is busy. Close the browser and try again",
            )
        })?;
        let _ = db.execute_batch(
            "PRAGMA query_only = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA mmap_size = 268435456;
             PRAGMA cache_size = -65536;",
        );
        Ok(Self {
            db,
            _scratch: scratch,
        })
    }

    /// Runs `sql`, giving each row to `row` until it returns `Ok(false)`.
    pub fn query(
        &self,
        sql: &str,
        mut row: impl FnMut(&rusqlite::Row<'_>) -> Result<bool>,
    ) -> Result<()> {
        let mut statement = self
            .db
            .prepare(sql)
            .map_err(|_| Failure::new("unreadable", "Source database has an unsupported layout"))?;
        let mut rows = statement
            .query([])
            .map_err(|_| Failure::new("unreadable", "Couldn’t read the source database"))?;
        loop {
            match rows.next() {
                Ok(Some(current)) => {
                    if !row(current)? {
                        return Ok(());
                    }
                }
                Ok(None) => return Ok(()),
                Err(_) => {
                    return Err(Failure::new(
                        "unreadable",
                        "Couldn’t read the source database",
                    ));
                }
            }
        }
    }

    /// Whether the database has a table named `name`.
    pub fn table(&self, name: &str) -> Result<bool> {
        let mut found = false;
        self.query("SELECT name FROM sqlite_master WHERE type='table'", |row| {
            found = row.get::<_, String>(0).is_ok_and(|table| table == name);
            Ok(!found)
        })?;
        Ok(found)
    }
}

/// A text column as the C++ readers read it: empty when null.
pub fn text(row: &rusqlite::Row<'_>, column: usize) -> String {
    match row.get_ref(column) {
        Ok(rusqlite::types::ValueRef::Text(bytes)) | Ok(rusqlite::types::ValueRef::Blob(bytes)) => {
            String::from_utf8_lossy(bytes).into_owned()
        }
        Ok(rusqlite::types::ValueRef::Integer(value)) => value.to_string(),
        Ok(rusqlite::types::ValueRef::Real(value)) => value.to_string(),
        _ => String::new(),
    }
}

/// An integer column, 0 when null or not a number.
pub fn integer(row: &rusqlite::Row<'_>, column: usize) -> i64 {
    match row.get_ref(column) {
        Ok(rusqlite::types::ValueRef::Integer(value)) => value,
        Ok(rusqlite::types::ValueRef::Real(value)) => value as i64,
        Ok(rusqlite::types::ValueRef::Text(bytes)) => String::from_utf8_lossy(bytes)
            .trim()
            .parse::<i64>()
            .unwrap_or(0),
        _ => 0,
    }
}

pub fn is_null(row: &rusqlite::Row<'_>, column: usize) -> bool {
    matches!(
        row.get_ref(column),
        Ok(rusqlite::types::ValueRef::Null) | Err(_)
    )
}

/// The index of the column named `name` in the row's statement, if it has one (older and newer browsers differ).
pub fn column(row: &rusqlite::Row<'_>, name: &str) -> Option<usize> {
    row.as_ref().column_index(name).ok()
}

/// A named column's text, empty when the column is missing or null.
pub fn named_text(row: &rusqlite::Row<'_>, name: &str) -> String {
    column(row, name).map_or_else(String::new, |at| text(row, at))
}

/// A named column's integer, 0 when the column is missing or null.
pub fn named_integer(row: &rusqlite::Row<'_>, name: &str) -> i64 {
    column(row, name).map_or(0, |at| integer(row, at))
}

/// A named column's bytes, empty when the column is missing or null.
pub fn named_blob(row: &rusqlite::Row<'_>, name: &str) -> Vec<u8> {
    match column(row, name).and_then(|at| row.get_ref(at).ok()) {
        Some(rusqlite::types::ValueRef::Blob(bytes))
        | Some(rusqlite::types::ValueRef::Text(bytes)) => bytes.to_vec(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_that_fails_doesnt_blame_the_browser() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("History");
        std::fs::write(&source, "data").unwrap();
        copy_stable(&source, &dir.path().join("copy")).unwrap();
        let failure = copy_stable(&source, &dir.path().join("missing/copy")).unwrap_err();
        assert!(!failure.message.contains("changed"), "{failure}");
        assert_eq!(
            copy_failure(&ErrorKind::StorageFull.into()).code,
            "diskFull"
        );
        let missing = copy_stable(&dir.path().join("none"), &dir.path().join("copy"));
        assert_eq!(missing.unwrap_err().code, "notFound");
    }
}
