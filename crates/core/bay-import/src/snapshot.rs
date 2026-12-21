//! A database another browser may have open, read without touching it: copy file + WAL/journal into a private temp
//! directory, verify unchanged, back up into memory, and delete the temp copy.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::backup::{Backup, StepResult};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, Row};

use crate::failure::{Failure, Result};

pub struct Snapshot {
    db: Connection,
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self> {
        let err = || Failure::new("unreadable", "Could not create database snapshot");
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|_| err())?;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("bay-import-{hex}"));
        #[cfg(unix)]
        let created =
            std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                .create(&path);
        #[cfg(not(unix))]
        let created = std::fs::create_dir(&path);
        created.map_err(|_| err())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SIDECARS: [&str; 2] = ["-wal", "-journal"];

fn copy_stable(path: &Path, copy: &Path) -> Result<bool> {
    let before =
        stamp(path).ok_or_else(|| Failure::new("notFound", "Source database is unavailable"))?;
    let sidecars = SIDECARS.map(|s| stamp(&with_suffix(path, s)));
    let copied = (|| -> std::io::Result<()> {
        std::fs::copy(path, copy)?;
        #[cfg(unix)]
        std::fs::set_permissions(copy, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        #[cfg(not(unix))]
        {
            let mut perms = std::fs::metadata(copy)?.permissions();
            #[allow(
                clippy::permissions_set_readonly_false,
                reason = "Windows has no world-writable bit"
            )]
            perms.set_readonly(false);
            std::fs::set_permissions(copy, perms)?;
        }
        for (suffix, present) in SIDECARS.iter().zip(&sidecars) {
            let dest = with_suffix(copy, suffix);
            let _ = std::fs::remove_file(&dest);
            if present.is_some() {
                std::fs::copy(with_suffix(path, suffix), &dest)?;
            }
        }
        Ok(())
    })();
    Ok(copied.is_ok()
        && stamp(path) == Some(before)
        && SIDECARS
            .iter()
            .zip(&sidecars)
            .all(|(s, prev)| stamp(&with_suffix(path, s)) == *prev))
}

impl Snapshot {
    pub fn open(path: &Path) -> Result<Self> {
        let scratch = Scratch::new()?;
        let copy = scratch.0.join("snapshot.sqlite");
        if !(0..3).any(|_| copy_stable(path, &copy).unwrap_or(false)) {
            // Re-run once if missing so the exact `notFound` error propagates.
            copy_stable(path, &copy)?;
            return Err(Failure::new(
                "unreadable",
                "The source database changed while copying. Close the browser and try again",
            ));
        }
        let source = Connection::open_with_flags(
            &copy,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|_| Failure::new("unreadable", "Close the source browser and try again"))?;
        let mut db = Connection::open_in_memory()
            .map_err(|_| Failure::new("unreadable", "Could not create database snapshot"))?;
        let backed_up = Backup::new(&source, &mut db).is_ok_and(|b| {
            (0..40).any(|_| match b.step(-1) {
                Ok(StepResult::Done) => true,
                Ok(StepResult::Busy | StepResult::Locked) => {
                    std::thread::sleep(Duration::from_millis(25));
                    false
                }
                _ => false,
            })
        });
        if !backed_up {
            return Err(Failure::new(
                "unreadable",
                "The source database is busy. Close the browser and try again",
            ));
        }
        drop(source);
        Ok(Self { db })
    }

    pub fn query(&self, sql: &str, mut f: impl FnMut(&Row<'_>) -> Result<bool>) -> Result<()> {
        let mut stmt = self
            .db
            .prepare(sql)
            .map_err(|_| Failure::new("unreadable", "Source database has an unsupported layout"))?;
        let mut rows = stmt
            .query([])
            .map_err(|_| Failure::new("unreadable", "Could not read the source database"))?;
        while let Some(row) = rows
            .next()
            .map_err(|_| Failure::new("unreadable", "Could not read the source database"))?
        {
            if !f(row)? {
                break;
            }
        }
        Ok(())
    }

    pub fn table(&self, name: &str) -> Result<bool> {
        let mut found = false;
        self.query("SELECT name FROM sqlite_master WHERE type='table'", |row| {
            found = row.get::<_, String>(0).is_ok_and(|t| t == name);
            Ok(!found)
        })?;
        Ok(found)
    }
}

pub fn text(row: &Row<'_>, col: usize) -> String {
    match row.get_ref(col) {
        Ok(ValueRef::Text(b) | ValueRef::Blob(b)) => String::from_utf8_lossy(b).into_owned(),
        Ok(ValueRef::Integer(v)) => v.to_string(),
        Ok(ValueRef::Real(v)) => v.to_string(),
        _ => String::new(),
    }
}

pub fn integer(row: &Row<'_>, col: usize) -> i64 {
    match row.get_ref(col) {
        Ok(ValueRef::Integer(v)) => v,
        Ok(ValueRef::Real(v)) => v as i64,
        Ok(ValueRef::Text(b)) => String::from_utf8_lossy(b).trim().parse().unwrap_or(0),
        _ => 0,
    }
}

pub fn blob(row: &Row<'_>, col: usize) -> Option<Vec<u8>> {
    match row.get_ref(col).ok()? {
        ValueRef::Blob(b) | ValueRef::Text(b) => Some(b.to_vec()),
        _ => None,
    }
}

pub fn is_null(row: &Row<'_>, col: usize) -> bool {
    matches!(row.get_ref(col), Ok(ValueRef::Null) | Err(_))
}

pub fn column(row: &Row<'_>, name: &str) -> Option<usize> {
    row.as_ref().column_index(name).ok()
}

pub fn named_text(row: &Row<'_>, name: &str) -> String {
    column(row, name).map_or_else(String::new, |at| text(row, at))
}

pub fn named_integer(row: &Row<'_>, name: &str) -> i64 {
    column(row, name).map_or(0, |at| integer(row, at))
}

pub fn named_blob(row: &Row<'_>, name: &str) -> Vec<u8> {
    column(row, name)
        .and_then(|at| blob(row, at))
        .unwrap_or_default()
}
