//! The installed scripts and the Bay Scripts extension, as `bay scripts` keeps them.
//!
//! Mirrors apps/cli/src/scriptsStore.ts: one folder per script under `<data dir>/Scripts/scripts/<id>`, and the
//! generated extension under `<data dir>/Scripts/extension/`. Changes are staged, swapped into place, and made
//! visible to Bay with a generation number that it reports back.

use std::collections::{BTreeMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::userscript::{self, Build, Meta, check_glob, check_match, manifest_entries};

pub const LOCK_TIMEOUT: u64 = 30;
pub const STATUS_TIMEOUT: u64 = 10;
pub const STATUS_POLL: u64 = 100;
pub const LOCK_POLL: u64 = 50;
pub const MAX_FILE: u64 = 64 * 1024 * 1024;
pub const MAX_MANIFEST: usize = 256 * 1024;
pub const MAX_ENTRIES: usize = 256;
pub const MAX_FILES_PER_ENTRY: usize = 256;
pub const MAX_FILES: usize = 512;

pub const EXTENSION_NAME: &str = "Bay Scripts";
pub const EXTENSION_DESCRIPTION: &str = "Userscripts installed with the bay command.";
pub const EXTENSION: &str = "extension";
pub const GENERATION: &str = "generation";
pub const STATUS: &str = "status.json";
pub const SOURCE_SUFFIXES: [&str; 4] = [".ts", ".mts", ".js", ".mjs"];

const MANIFEST_KEYS: [&str; 5] = [
    "manifest_version",
    "name",
    "version",
    "description",
    "content_scripts",
];
const ENTRY_KEYS: [&str; 8] = [
    "matches",
    "exclude_matches",
    "include_globs",
    "exclude_globs",
    "js",
    "run_at",
    "all_frames",
    "world",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ScriptRecord {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub matches: Vec<String>,
    #[serde(default)]
    pub exclude_matches: Vec<String>,
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default)]
    pub excludes: Vec<String>,
    #[serde(default)]
    pub run_at: String,
    #[serde(default)]
    pub inject_into: String,
    #[serde(default)]
    pub noframes: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub world: String,
    #[serde(default)]
    pub source_file: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub installed_at: f64,
    #[serde(default)]
    pub updated_at: f64,
    #[serde(default)]
    pub updated: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StatusRecord {
    #[serde(default)]
    pub generation: Option<f64>,
    #[serde(default)]
    pub profiles: Option<BTreeMap<String, Value>>,
}

/// A store step's failure, as the person should see it.
#[derive(Debug, Clone)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl StoreError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

pub fn random_hex(bytes: usize) -> String {
    let mut data = vec![0u8; bytes];
    let filled = File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut data))
        .is_ok();

    if !filled {
        use std::hash::{Hash, Hasher};
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};

        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|time| time.as_nanos() as u64)
            .unwrap_or_default();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (
            nanos,
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
        )
            .hash(&mut hasher);
        let mut state = hasher.finish();

        for slot in data.iter_mut() {
            *slot = (state & 0xff) as u8;
            state = state.rotate_right(7) ^ 0x9e37_79b9_7f4a_7c15;
        }
    }

    hex::encode(data)
}

/// Exchanges two folders under the same parent, so a reader sees one or the other, never neither.
pub fn swap(first: &Path, second: &Path) -> Result<(), StoreError> {
    #[cfg(unix)]
    {
        use std::ffi::CString;

        let first = CString::new(first.to_string_lossy().as_bytes())
            .map_err(|_| StoreError::new("a folder name has a null byte"))?;
        let second = CString::new(second.to_string_lossy().as_bytes())
            .map_err(|_| StoreError::new("a folder name has a null byte"))?;

        #[cfg(target_os = "macos")]
        let result = unsafe {
            libc::renameatx_np(
                libc::AT_FDCWD,
                first.as_ptr(),
                libc::AT_FDCWD,
                second.as_ptr(),
                libc::RENAME_SWAP,
            )
        };

        #[cfg(not(target_os = "macos"))]
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                first.as_ptr(),
                libc::AT_FDCWD,
                second.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        };

        if result != 0 {
            return Err(StoreError::new(format!(
                "can't swap {} and {}",
                first.to_string_lossy(),
                second.to_string_lossy()
            )));
        }

        Ok(())
    }

    #[cfg(not(unix))]
    swap_with_journal(first, second, |file, data| file.write_all(data))
}

#[cfg(any(not(unix), test))]
fn swap_with_journal(
    first: &Path,
    second: &Path,
    write: impl FnOnce(&mut File, &[u8]) -> std::io::Result<()>,
) -> Result<(), StoreError> {
    let parent = second
        .parent()
        .ok_or_else(|| StoreError::new("directory exchanges must stay in one folder"))?;

    if first.parent() != Some(parent) {
        return Err(StoreError::new(
            "directory exchanges must stay in one folder",
        ));
    }

    let temporary = parent.join(format!(".swap-{}", random_hex(6)));
    let journal = PathBuf::from(format!("{}.json", temporary.display()));
    let record = json!({
        "first": first.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
        "second": second.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
    });
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&journal)
        .map_err(|error| StoreError::new(error.to_string()))?;
    let written = write(&mut file, record.to_string().as_bytes()).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written {
        remove_tree(&journal);
        return Err(StoreError::new(error.to_string()));
    }

    std::fs::rename(second, &temporary).map_err(|error| StoreError::new(error.to_string()))?;

    if let Err(error) = std::fs::rename(first, second) {
        if std::fs::rename(&temporary, second).is_err() {
            return Err(StoreError::new(format!(
                "can't restore {}; its previous contents remain in {}",
                second.display(),
                temporary.display()
            )));
        }

        remove_tree(&journal);

        return Err(StoreError::new(error.to_string()));
    }

    if let Err(error) = std::fs::rename(&temporary, first) {
        if std::fs::rename(second, first).is_err() || std::fs::rename(&temporary, second).is_err() {
            return Err(StoreError::new(format!(
                "can't restore exchanged folders; preserve {}, {} and {}",
                first.display(),
                second.display(),
                temporary.display()
            )));
        }

        remove_tree(&journal);

        return Err(StoreError::new(error.to_string()));
    }

    remove_tree(&journal);

    Ok(())
}

fn recover_swaps(directory: &Path) -> Result<(), StoreError> {
    if !directory.exists() {
        return Ok(());
    }

    let entries =
        std::fs::read_dir(directory).map_err(|error| StoreError::new(error.to_string()))?;
    let journal_name =
        regex::Regex::new(r"^\.swap-[a-f0-9]{12}\.json$").expect("the journal pattern compiles");

    for entry in entries {
        let entry = entry.map_err(|error| StoreError::new(error.to_string()))?;
        let name = entry.file_name().to_string_lossy().into_owned();

        if !journal_name.is_match(&name) {
            continue;
        }

        let journal = directory.join(&name);
        let metadata = std::fs::symlink_metadata(&journal)
            .map_err(|error| StoreError::new(error.to_string()))?;

        if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 4096 {
            return Err(StoreError::new(format!(
                "can't recover {}: not a plain journal",
                journal.display()
            )));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;

            if metadata.nlink() != 1 {
                return Err(StoreError::new(format!(
                    "can't recover {}: not a plain journal",
                    journal.display()
                )));
            }
        }

        let text = std::fs::read_to_string(&journal)
            .map_err(|error| StoreError::new(error.to_string()))?;
        let record: Value = serde_json::from_str(&text).map_err(|_| {
            StoreError::new(format!(
                "can't recover {}: invalid folder names",
                journal.display()
            ))
        })?;
        let safe_name = |value: Option<&Value>| -> Option<String> {
            let text = value?.as_str()?;
            let valid = !text.is_empty()
                && text != "."
                && text != ".."
                && !text.contains(['\\', '/', '\0', ':']);

            valid.then(|| text.to_owned())
        };

        let (Some(first_name), Some(second_name)) = (
            safe_name(record.get("first")),
            safe_name(record.get("second")),
        ) else {
            return Err(StoreError::new(format!(
                "can't recover {}: invalid folder names",
                journal.display()
            )));
        };

        let temporary_name = name.trim_end_matches(".json").to_owned();

        if first_name == second_name
            || first_name == temporary_name
            || second_name == temporary_name
        {
            return Err(StoreError::new(format!(
                "can't recover {}: overlapping folder names",
                journal.display()
            )));
        }

        let first = directory.join(&first_name);
        let second = directory.join(&second_name);
        let temporary = directory.join(&temporary_name);

        let present = |path: &Path| -> Result<bool, StoreError> {
            if !path.exists() {
                return Ok(false);
            }

            let info = std::fs::symlink_metadata(path)
                .map_err(|error| StoreError::new(error.to_string()))?;

            if !info.is_dir() || info.file_type().is_symlink() {
                return Err(StoreError::new(format!(
                    "can't recover {}: {} isn't a plain folder",
                    journal.display(),
                    path.display()
                )));
            }

            Ok(true)
        };

        let has_first = present(&first)?;
        let has_second = present(&second)?;
        let has_temporary = present(&temporary)?;

        if has_temporary && has_first && !has_second {
            std::fs::rename(&temporary, &second)
                .map_err(|error| StoreError::new(error.to_string()))?;
        } else if has_temporary && !has_first && has_second {
            std::fs::rename(&temporary, &first)
                .map_err(|error| StoreError::new(error.to_string()))?;
        } else if has_temporary || !has_second {
            return Err(StoreError::new(format!(
                "can't recover {}; its folders were preserved",
                journal.display()
            )));
        }

        std::fs::remove_file(&journal).map_err(|error| StoreError::new(error.to_string()))?;
    }

    Ok(())
}

/// The lock a store holds: given back when it is dropped.
struct Lock {
    file: File,
}

impl Drop for Lock {
    fn drop(&mut self) {
        #[cfg(not(unix))]
        let _ = self.file.unlock();
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;

            unsafe {
                libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
            }
        }
    }
}

/// Takes the lock file's lock without waiting: a lock when it was free, nothing when it was not.
fn acquire_lock(path: &Path) -> Result<Option<Lock>, StoreError> {
    let mut options = OpenOptions::new();

    options.read(true).write(true).create(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .mode(0o600);
    }

    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) => {
            #[cfg(unix)]
            if error.raw_os_error() == Some(libc::ELOOP) {
                return Err(StoreError::new(format!(
                    "{} is a symbolic link",
                    path.display()
                )));
            }

            return Err(StoreError::new(error.to_string()));
        }
    };

    let metadata = file
        .metadata()
        .map_err(|error| StoreError::new(error.to_string()))?;

    if !metadata.is_file() {
        return Err(StoreError::new(format!(
            "{} must be a plain file without links",
            path.display()
        )));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        use std::os::unix::io::AsRawFd;

        if metadata.nlink() != 1 {
            return Err(StoreError::new(format!(
                "{} must be a plain file without links",
                path.display()
            )));
        }

        // LOCK_EX | LOCK_NB
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Ok(None);
        }
    }

    #[cfg(not(unix))]
    {
        if file.try_lock().is_err() {
            return Ok(None);
        }
    }

    Ok(Some(Lock { file }))
}

pub fn read_file_safe(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(StoreError::new(error.to_string())),
    };

    if metadata.file_type().is_symlink() {
        return Err(StoreError::new(format!(
            "{} is a symbolic link",
            path.display()
        )));
    }

    if !metadata.is_file() {
        return Err(StoreError::new(format!(
            "{} isn't a regular file",
            path.display()
        )));
    }

    if metadata.len() > MAX_FILE {
        return Err(StoreError::new(format!("{} is too big", path.display())));
    }

    std::fs::read(path)
        .map(Some)
        .map_err(|error| StoreError::new(error.to_string()))
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), StoreError> {
    let directory = path.parent().unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = directory.join(format!(".{name}-{}", random_hex(6)));

    let result = (|| -> Result<(), StoreError> {
        let mut options = OpenOptions::new();

        options.write(true).create(true).truncate(true);

        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;

            options.mode(0o644);
        }

        let mut file = options
            .open(&temporary)
            .map_err(|error| StoreError::new(error.to_string()))?;

        file.write_all(data)
            .map_err(|error| StoreError::new(error.to_string()))?;
        std::fs::rename(&temporary, path).map_err(|error| StoreError::new(error.to_string()))
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }

    result
}

pub fn remove_tree(path: &Path) {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };

    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

pub struct Store {
    pub data_root: PathBuf,
    pub path: PathBuf,
    pub scripts_dir: PathBuf,
    lock: Option<Lock>,
}

impl Store {
    pub fn new(data_root: &Path) -> Self {
        let path = data_root.join("Scripts");

        Self {
            data_root: data_root.to_path_buf(),
            scripts_dir: path.join("scripts"),
            path,
            lock: None,
        }
    }

    pub fn open(&mut self, create: bool) -> Result<bool, StoreError> {
        if !self.data_root.exists() {
            if !create {
                return Ok(false);
            }

            return Err(StoreError::new(format!(
                "{} doesn't exist",
                self.data_root.display()
            )));
        }

        if !create && !self.path.exists() {
            return Ok(false);
        }

        for directory in [&self.path, &self.scripts_dir] {
            if directory.exists() {
                let info = std::fs::symlink_metadata(directory)
                    .map_err(|error| StoreError::new(error.to_string()))?;

                if info.file_type().is_symlink() || !info.is_dir() {
                    return Err(StoreError::new(format!(
                        "{} must be a plain folder",
                        directory.display()
                    )));
                }
            } else if create {
                let mode = if directory == &self.path {
                    0o700
                } else {
                    0o755
                };

                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;

                    std::fs::DirBuilder::new()
                        .recursive(true)
                        .mode(mode)
                        .create(directory)
                        .map_err(|error| StoreError::new(error.to_string()))?;
                }

                #[cfg(not(unix))]
                {
                    let _ = mode;
                    std::fs::create_dir_all(directory)
                        .map_err(|error| StoreError::new(error.to_string()))?;
                }
            }
        }

        Ok(true)
    }

    pub fn lock_path(&self) -> PathBuf {
        self.path.join(".lock")
    }

    /// Takes the store's lock if it is free, and finishes an exchange a crashed run left half-done.
    pub fn try_lock(&mut self) -> Result<bool, StoreError> {
        if self.lock.is_some() {
            return Ok(true);
        }

        let Some(lock) = acquire_lock(&self.lock_path())? else {
            return Ok(false);
        };

        self.lock = Some(lock);
        let result = recover_swaps(&self.path).and_then(|()| recover_swaps(&self.scripts_dir));

        if let Err(error) = result {
            self.unlock();

            return Err(error);
        }

        Ok(true)
    }

    pub fn lock(&mut self) -> Result<(), StoreError> {
        if self.lock.is_some() {
            return Err(StoreError::new("this scripts store is already locked"));
        }

        let deadline = std::time::Instant::now() + Duration::from_secs(LOCK_TIMEOUT);

        while !self.try_lock()? {
            if std::time::Instant::now() >= deadline {
                return Err(StoreError::new(format!(
                    "another bay scripts command or Bay has held {} for {LOCK_TIMEOUT}s",
                    self.lock_path().display()
                )));
            }

            std::thread::sleep(Duration::from_millis(LOCK_POLL));
        }

        Ok(())
    }

    pub fn unlock(&mut self) {
        self.lock = None;
    }

    pub fn read_record(&self, id: &str) -> Result<Option<ScriptRecord>, StoreError> {
        let file = self.scripts_dir.join(id).join("meta.json");
        let Some(data) = self.read_optional(&file)? else {
            return Ok(None);
        };
        let Ok(record) = serde_json::from_slice::<ScriptRecord>(&data) else {
            return Ok(None);
        };

        Ok((record.id == id).then_some(record))
    }

    fn read_optional(&self, path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
        match read_file_safe(path) {
            Ok(data) => Ok(data),
            Err(error) if error.0.contains("No such file") => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn installed(&self) -> Result<Vec<ScriptRecord>, StoreError> {
        if !self.scripts_dir.exists() {
            return Ok(Vec::new());
        }

        let entries = std::fs::read_dir(&self.scripts_dir)
            .map_err(|error| StoreError::new(error.to_string()))?;
        let mut found = Vec::new();

        for entry in entries {
            let entry = entry.map_err(|error| StoreError::new(error.to_string()))?;
            let name = entry.file_name().to_string_lossy().into_owned();

            if name.starts_with('.') {
                continue;
            }

            let full = self.scripts_dir.join(&name);
            let metadata = std::fs::symlink_metadata(&full)
                .map_err(|error| StoreError::new(error.to_string()))?;

            if metadata.file_type().is_symlink() {
                return Err(StoreError::new(format!(
                    "{} is a symbolic link; remove it",
                    full.display()
                )));
            }

            if !metadata.is_dir() {
                continue;
            }

            if let Some(record) = self.read_record(&name)? {
                found.push(record);
            }
        }

        found.sort_by(|left, right| {
            left.installed_at
                .partial_cmp(&right.installed_at)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.id.cmp(&right.id))
        });

        Ok(found)
    }

    pub fn find(&self, name: &str) -> Result<Option<ScriptRecord>, StoreError> {
        let scripts = self.installed()?;

        Ok(scripts
            .iter()
            .find(|record| record.name == name)
            .or_else(|| scripts.iter().find(|record| record.id == name))
            .cloned())
    }

    pub fn status(&self) -> Result<Option<StatusRecord>, StoreError> {
        let Some(data) = self.read_optional(&self.path.join(STATUS))? else {
            return Ok(None);
        };

        Ok(serde_json::from_slice(&data).ok())
    }

    pub fn generation(&self) -> u64 {
        read_number(&self.path.join(GENERATION))
    }

    pub fn extension_generation(&self) -> u64 {
        read_number(&self.path.join(EXTENSION).join(GENERATION))
    }

    pub fn extension_present(&self) -> bool {
        self.path.join(EXTENSION).exists()
    }

    pub fn next_generation(&self) -> u64 {
        let status = self.status().ok().flatten();
        let reported = status
            .and_then(|status| status.generation)
            .map(|generation| generation.max(0.0) as u64)
            .unwrap_or(0);

        self.generation()
            .max(self.extension_generation())
            .max(reported)
            + 1
    }

    pub fn stage_record(&self, build: &Build) -> Result<(String, ScriptRecord), StoreError> {
        let meta = &build.meta;
        let previous = self.read_record(&meta.id)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|time| time.as_secs_f64())
            .unwrap_or_default();
        let suffix = SOURCE_SUFFIXES
            .iter()
            .find(|suffix| build.path.to_string_lossy().ends_with(*suffix))
            .copied()
            .unwrap_or(".js");
        let source_name = format!("source{suffix}");

        let record = ScriptRecord {
            name: meta.name.clone(),
            namespace: meta.namespace.clone(),
            version: meta.version.clone(),
            description: meta.description.clone(),
            matches: meta.matches.clone(),
            exclude_matches: meta.exclude_matches.clone(),
            includes: meta.includes.clone(),
            excludes: meta.excludes.clone(),
            run_at: meta.run_at.clone(),
            inject_into: meta.inject_into.clone(),
            noframes: meta.noframes,
            warnings: meta.warnings.clone(),
            id: meta.id.clone(),
            world: meta.world.clone(),
            source_file: build.path.to_string_lossy().into_owned(),
            source: source_name.clone(),
            installed_at: previous
                .as_ref()
                .map(|record| record.installed_at)
                .unwrap_or(now),
            updated_at: now,
            updated: previous.is_some(),
        };

        let stage_name = format!(".stage-{}-{}", meta.id, random_hex(6));
        let stage_path = self.scripts_dir.join(&stage_name);

        std::fs::create_dir_all(&stage_path).map_err(|error| StoreError::new(error.to_string()))?;

        let result = (|| -> Result<(), StoreError> {
            write_text(&stage_path.join(&source_name), &build.source)?;
            write_text(&stage_path.join("script.js"), &build.js)?;
            write_text(
                &stage_path.join("meta.json"),
                &(serde_json::to_string_pretty(&record).unwrap_or_default() + "\n"),
            )
        })();

        if let Err(error) = result {
            remove_tree(&stage_path);

            return Err(error);
        }

        Ok((stage_name, record))
    }

    pub fn build_extension(
        &self,
        records: &[(ScriptRecord, String)],
        generation: u64,
    ) -> Result<String, StoreError> {
        let stage_name = format!(".extension-{}", random_hex(6));
        let stage_path = self.path.join(&stage_name);

        std::fs::create_dir_all(stage_path.join("js"))
            .map_err(|error| StoreError::new(error.to_string()))?;

        let result = (|| -> Result<(), StoreError> {
            let mut entries: Vec<Value> = Vec::new();
            let mut js_files: HashSet<String> = HashSet::new();

            for (record, folder) in records {
                let id = record.id.clone();
                let script = self
                    .read_optional(&self.scripts_dir.join(folder).join("script.js"))?
                    .ok_or_else(|| {
                        StoreError::new(format!("{id} has no script.js; reinstall it"))
                    })?;

                std::fs::write(stage_path.join("js").join(format!("{id}.js")), &script)
                    .map_err(|error| StoreError::new(error.to_string()))?;
                js_files.insert(format!("js/{id}.js"));
                entries.extend(manifest_entries(
                    &meta_from_record(record),
                    &format!("js/{id}.js"),
                ));
            }

            let manifest = json!({
                "manifest_version": 3,
                "name": EXTENSION_NAME,
                "version": manifest_version(generation),
                "description": EXTENSION_DESCRIPTION,
                "content_scripts": entries,
            });

            validate_manifest(&manifest, &js_files)?;

            let text = serde_json::to_string_pretty(&manifest).unwrap_or_default() + "\n";

            if text.len() > MAX_MANIFEST {
                return Err(StoreError::new(format!(
                    "the generated manifest would be {} bytes, over the {MAX_MANIFEST} limit; uninstall some scripts",
                    text.len()
                )));
            }

            write_text(&stage_path.join("manifest.json"), &text)?;
            write_text(&stage_path.join(GENERATION), &format!("{generation}\n"))
        })();

        if let Err(error) = result {
            remove_tree(&stage_path);

            return Err(error);
        }

        Ok(stage_name)
    }

    pub fn publish_extension(&self, staged: Option<&str>) -> Result<Option<String>, StoreError> {
        let extension = self.path.join(EXTENSION);
        let present = extension.exists();

        if present {
            let metadata = std::fs::symlink_metadata(&extension)
                .map_err(|error| StoreError::new(error.to_string()))?;

            if !metadata.is_dir() {
                return Err(StoreError::new(format!(
                    "{} isn't a folder the bay command made; move it away first",
                    extension.display()
                )));
            }
        }

        let Some(staged) = staged else {
            if !present {
                return Ok(None);
            }

            let old_name = format!(".extension-old-{}", random_hex(6));

            std::fs::rename(&extension, self.path.join(&old_name))
                .map_err(|error| StoreError::new(error.to_string()))?;

            return Ok(Some(old_name));
        };

        let staged_path = self.path.join(staged);

        if present {
            swap(&staged_path, &extension)?;

            return Ok(Some(staged.to_owned()));
        }

        std::fs::rename(&staged_path, &extension)
            .map_err(|error| StoreError::new(error.to_string()))?;

        Ok(None)
    }

    pub fn restore_extension(
        &self,
        staged: Option<&str>,
        old: Option<&str>,
    ) -> Result<(), StoreError> {
        let extension = self.path.join(EXTENSION);

        if let (Some(old), Some(staged)) = (old, staged)
            && old == staged
        {
            swap(&self.path.join(staged), &extension)?;
        } else if let Some(old) = old {
            std::fs::rename(self.path.join(old), &extension)
                .map_err(|error| StoreError::new(error.to_string()))?;
        } else if staged.is_some() && extension.exists() {
            remove_tree(&extension);
        }

        Ok(())
    }

    /// Adds a build, removes an id, or with neither rebuilds what is there.
    pub fn apply(
        &mut self,
        add: Option<&Build>,
        remove: Option<&str>,
    ) -> Result<(ScriptRecord, u64), StoreError> {
        let current = self.installed()?;
        let generation = self.next_generation();
        let mut staged_record: Option<String> = None;
        let mut record: Option<ScriptRecord> = None;

        let plan: Vec<(ScriptRecord, String)> = if let Some(build) = add {
            let (stage_name, staged) = self.stage_record(build)?;
            staged_record = Some(stage_name.clone());
            record = Some(staged.clone());

            let mut plan: Vec<(ScriptRecord, String)> = current
                .into_iter()
                .filter(|existing| existing.id != staged.id)
                .map(|existing| (existing.clone(), existing.id))
                .collect();

            plan.push((staged, stage_name));
            plan.sort_by(|left, right| {
                left.0
                    .installed_at
                    .partial_cmp(&right.0.installed_at)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            plan
        } else if let Some(id) = remove {
            let found = current
                .iter()
                .find(|existing| existing.id == id)
                .cloned()
                .ok_or_else(|| StoreError::new(format!("no installed script has id {id}")))?;
            record = Some(found);

            current
                .into_iter()
                .filter(|existing| existing.id != id)
                .map(|existing| (existing.clone(), existing.id))
                .collect()
        } else {
            current
                .into_iter()
                .map(|existing| (existing.clone(), existing.id))
                .collect()
        };

        let mut staged_extension: Option<String> = None;
        let mut old_extension: Option<String> = None;
        let mut published = false;

        let result = (|| -> Result<(), StoreError> {
            staged_extension = if plan.is_empty() {
                None
            } else {
                Some(self.build_extension(&plan, generation)?)
            };

            if plan.is_empty() && self.extension_present() {
                write_atomic(
                    &self.path.join(GENERATION),
                    format!("{generation}\n").as_bytes(),
                )?;
            }

            old_extension = self.publish_extension(staged_extension.as_deref())?;
            published = true;

            if let Some(record) = &record {
                self.commit_record(staged_record.as_deref(), &record.id, add.is_none())?;
            }

            Ok(())
        })();

        if let Err(error) = result {
            if published
                && let Err(restore) =
                    self.restore_extension(staged_extension.as_deref(), old_extension.as_deref())
            {
                return Err(StoreError::new(format!(
                    "couldn't restore the previous extension; staged folders were preserved: {restore}"
                )));
            }

            if let Some(staged) = &staged_record {
                remove_tree(&self.scripts_dir.join(staged));
            }

            if let Some(staged) = &staged_extension {
                remove_tree(&self.path.join(staged));
            }

            return Err(error);
        }

        for leftover in [old_extension, staged_extension].into_iter().flatten() {
            let path = self.path.join(&leftover);

            if path.exists() {
                remove_tree(&path);
            }
        }

        write_atomic(
            &self.path.join(GENERATION),
            format!("{generation}\n").as_bytes(),
        )?;

        Ok((record.unwrap_or_default(), generation))
    }

    pub fn commit_record(
        &self,
        staged: Option<&str>,
        record_id: &str,
        removing: bool,
    ) -> Result<(), StoreError> {
        let target = self.scripts_dir.join(record_id);

        if removing {
            let trash = self
                .scripts_dir
                .join(format!(".old-{record_id}-{}", random_hex(6)));

            if target.exists() {
                std::fs::rename(&target, &trash)
                    .map_err(|error| StoreError::new(error.to_string()))?;
                remove_tree(&trash);
            }

            return Ok(());
        }

        let staged = staged.ok_or_else(|| StoreError::new("no staged record"))?;
        let staged_path = self.scripts_dir.join(staged);

        if target.exists() {
            let metadata = std::fs::symlink_metadata(&target)
                .map_err(|error| StoreError::new(error.to_string()))?;

            if !metadata.is_dir() {
                return Err(StoreError::new(format!(
                    "{} isn't a folder the bay command made",
                    target.display()
                )));
            }

            swap(&staged_path, &target)?;
            remove_tree(&staged_path);
        } else {
            std::fs::rename(&staged_path, &target)
                .map_err(|error| StoreError::new(error.to_string()))?;
        }

        Ok(())
    }

    pub fn expected_manifest(&self, records: &[ScriptRecord]) -> Vec<Value> {
        let mut entries = Vec::new();

        for record in records {
            entries.extend(manifest_entries(
                &meta_from_record(record),
                &format!("js/{}.js", record.id),
            ));
        }

        entries
    }

    pub fn consistent(&self, records: &[ScriptRecord]) -> bool {
        if records.is_empty() {
            return !self.extension_present();
        }

        if !self.extension_present() {
            return false;
        }

        let extension = self.path.join(EXTENSION);

        let check = (|| -> Result<bool, StoreError> {
            let Some(data) = self.read_optional(&extension.join("manifest.json"))? else {
                return Ok(false);
            };
            let Ok(manifest) = serde_json::from_slice::<Value>(&data) else {
                return Ok(false);
            };
            let expected = Value::Array(self.expected_manifest(records));

            if manifest.get("content_scripts") != Some(&expected) {
                return Ok(false);
            }

            let js_dir = extension.join("js");

            if !js_dir.exists() {
                return Ok(false);
            }

            let mut files: Vec<String> = Vec::new();

            for entry in
                std::fs::read_dir(&js_dir).map_err(|error| StoreError::new(error.to_string()))?
            {
                let entry = entry.map_err(|error| StoreError::new(error.to_string()))?;
                files.push(entry.file_name().to_string_lossy().into_owned());
            }

            files.sort();
            let mut expected_files: Vec<String> = records
                .iter()
                .map(|record| format!("{}.js", record.id))
                .collect();
            expected_files.sort();

            if files != expected_files {
                return Ok(false);
            }

            for record in records {
                let record_js =
                    self.read_optional(&self.scripts_dir.join(&record.id).join("script.js"))?;
                let extension_js = self.read_optional(&js_dir.join(format!("{}.js", record.id)))?;

                if record_js.is_none() || record_js != extension_js {
                    return Ok(false);
                }
            }

            Ok(true)
        })();

        matches!(check, Ok(true))
    }

    /// Finishes a change a stopped run left undone: what it did, or nothing.
    pub fn repair(&mut self) -> Result<Option<String>, StoreError> {
        let records = self.installed()?;

        if !self.consistent(&records) {
            let (_, generation) = self.apply(None, None)?;

            return Ok(Some(format!(
                "the installed scripts and the extension disagreed; rebuilt it as generation {generation}"
            )));
        }

        let current = self.generation();

        if self.extension_present() {
            let published = self.extension_generation();

            if published > current {
                write_atomic(
                    &self.path.join(GENERATION),
                    format!("{published}\n").as_bytes(),
                )?;

                return Ok(Some(format!(
                    "a run stopped before publishing generation {published}; published it"
                )));
            }

            if published < current {
                let (_, generation) = self.apply(None, None)?;

                return Ok(Some(format!(
                    "the extension was older than generation {current}; rebuilt it as generation {generation}"
                )));
            }

            return Ok(None);
        }

        let status = self.status().ok().flatten();
        let reported = status.as_ref().and_then(|status| status.generation);
        let still_loaded = status
            .as_ref()
            .and_then(|status| status.profiles.as_ref())
            .is_some_and(|profiles| {
                profiles
                    .values()
                    .any(|result| result.get("ok").and_then(Value::as_bool).unwrap_or(false))
            });

        if reported.is_some_and(|reported| reported >= current as f64) && still_loaded {
            let (_, generation) = self.apply(None, None)?;

            return Ok(Some(format!(
                "the last uninstall stopped before telling Bay; published generation {generation}"
            )));
        }

        Ok(None)
    }
}

fn read_number(path: &Path) -> u64 {
    let Ok(data) = read_file_safe(path) else {
        return 0;
    };
    let Some(data) = data else {
        return 0;
    };
    let text = String::from_utf8_lossy(&data);
    let text = text.trim();

    if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().unwrap_or(0)
    } else {
        0
    }
}

fn write_text(path: &Path, text: &str) -> Result<(), StoreError> {
    std::fs::write(path, text).map_err(|error| StoreError::new(error.to_string()))
}

pub fn meta_from_record(record: &ScriptRecord) -> Meta {
    let run_at = if userscript::RUN_AT.contains(&record.run_at.as_str()) {
        record.run_at.clone()
    } else {
        "document-end".to_owned()
    };
    let inject_into = if userscript::INJECT_INTO.contains(&record.inject_into.as_str()) {
        record.inject_into.clone()
    } else {
        "page".to_owned()
    };
    let world = if record.world == "ISOLATED" {
        "ISOLATED".to_owned()
    } else {
        "MAIN".to_owned()
    };

    Meta {
        name: record.name.clone(),
        namespace: record.namespace.clone(),
        version: record.version.clone(),
        description: record.description.clone(),
        matches: record.matches.clone(),
        exclude_matches: record.exclude_matches.clone(),
        includes: record.includes.clone(),
        excludes: record.excludes.clone(),
        run_at,
        inject_into,
        noframes: record.noframes,
        warnings: record.warnings.clone(),
        id: record.id.clone(),
        world,
    }
}

pub fn manifest_version(generation: u64) -> String {
    format!("1.{}.{}", (generation / 65536) % 65536, generation % 65536)
}

/// Bay's own reading of the manifest: nothing that could make Chrome refuse the whole extension.
pub fn validate_manifest(manifest: &Value, js_files: &HashSet<String>) -> Result<(), StoreError> {
    let fail = |message: &str| -> StoreError {
        StoreError::new(format!(
            "the generated manifest is invalid ({message}); nothing was changed"
        ))
    };

    let Some(object) = manifest.as_object() else {
        return Err(fail("it isn't an object"));
    };

    for key in object.keys() {
        if !MANIFEST_KEYS.contains(&key.as_str()) {
            return Err(fail("unexpected keys"));
        }
    }

    if object.get("manifest_version").and_then(Value::as_u64) != Some(3) {
        return Err(fail("manifest_version must be 3"));
    }

    for key in ["name", "version", "description"] {
        if object
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .is_none()
        {
            return Err(fail("name, version and description must be text"));
        }
    }

    let Some(entries) = object.get("content_scripts").and_then(Value::as_array) else {
        return Err(fail("no content scripts"));
    };

    if entries.is_empty() {
        return Err(fail("no content scripts"));
    }

    if entries.len() > MAX_ENTRIES {
        return Err(fail(&format!(
            "{} content script entries, over Bay's limit of {MAX_ENTRIES}; uninstall some scripts",
            entries.len()
        )));
    }

    let mut files: HashSet<String> = HashSet::new();

    for entry in entries {
        if let Some(list) = entry.get("js").and_then(Value::as_array) {
            for js in list.iter().filter_map(Value::as_str) {
                files.insert(js.to_owned());
            }
        }
    }

    if files.len() > MAX_FILES {
        return Err(fail(&format!(
            "{} script files, over Bay's limit of {MAX_FILES}; uninstall some scripts",
            files.len()
        )));
    }

    for entry in entries {
        let Some(entry) = entry.as_object() else {
            return Err(fail("a content script has unexpected keys"));
        };

        for key in entry.keys() {
            if !ENTRY_KEYS.contains(&key.as_str()) {
                return Err(fail("a content script has unexpected keys"));
            }
        }

        let matches = entry.get("matches").and_then(Value::as_array);

        if matches.is_none_or(|matches| matches.is_empty()) {
            return Err(fail("a content script has no matches"));
        }

        for key in ["matches", "exclude_matches"] {
            if let Some(list) = entry.get(key) {
                let Some(list) = list.as_array() else {
                    return Err(fail(&format!("{key} isn't a list")));
                };

                for pattern in list.iter().filter_map(Value::as_str) {
                    check_match(pattern, key).map_err(|error| fail(&error.0))?;
                }
            }
        }

        for key in ["include_globs", "exclude_globs"] {
            if let Some(list) = entry.get(key) {
                let Some(list) = list.as_array() else {
                    return Err(fail(&format!("{key} isn't a list")));
                };

                for glob in list.iter().filter_map(Value::as_str) {
                    check_glob(glob, key).map_err(|error| fail(&error.0))?;
                }
            }
        }

        let js = entry.get("js").and_then(Value::as_array);

        if js.is_none_or(|js| {
            js.is_empty()
                || js.len() > MAX_FILES_PER_ENTRY
                || !js
                    .iter()
                    .filter_map(Value::as_str)
                    .all(|file| js_files.contains(file))
        }) {
            return Err(fail("a content script names a file that isn't there"));
        }

        let run_at = entry.get("run_at").and_then(Value::as_str);
        let world = entry.get("world").and_then(Value::as_str);
        let all_frames = entry.get("all_frames").and_then(Value::as_bool);

        if !run_at.is_some_and(|run_at| {
            ["document_start", "document_end", "document_idle"].contains(&run_at)
        }) || !world.is_some_and(|world| ["MAIN", "ISOLATED"].contains(&world))
            || all_frames.is_none()
        {
            return Err(fail("bad run_at, world or all_frames"));
        }
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusOutcome {
    Reported,
    Superseded,
    Quit,
    Timeout,
}

/// Waits for Bay to report `generation`: a newer report supersedes it, and Bay quitting ends the wait.
pub async fn wait_for_status(
    store: &Store,
    generation: u64,
    alive: impl Fn() -> bool,
) -> Result<(StatusOutcome, Option<StatusRecord>), StoreError> {
    let deadline = std::time::Instant::now() + Duration::from_secs(STATUS_TIMEOUT);

    loop {
        let status = store.status()?;
        let reported = status.as_ref().and_then(|status| status.generation);

        if let Some(reported) = reported
            && reported >= generation as f64
        {
            let outcome = if reported > generation as f64 {
                StatusOutcome::Superseded
            } else {
                StatusOutcome::Reported
            };

            return Ok((outcome, status));
        }

        if !alive() {
            return Ok((StatusOutcome::Quit, None));
        }

        if std::time::Instant::now() >= deadline {
            return Ok((StatusOutcome::Timeout, None));
        }

        tokio::time::sleep(Duration::from_millis(STATUS_POLL)).await;
    }
}

/// Repairs an interrupted change, when there is a store to repair. Holds the lock while it does.
pub async fn repair_if_present(data_root: &Path) -> Result<Option<String>, StoreError> {
    let mut store = Store::new(data_root);

    if !store.open(false)? {
        return Ok(None);
    }

    if !store.scripts_dir.exists() && !store.extension_present() && store.generation() == 0 {
        return Ok(None);
    }

    store.lock()?;

    if !store.scripts_dir.exists() {
        std::fs::create_dir_all(&store.scripts_dir)
            .map_err(|error| StoreError::new(error.to_string()))?;
    }

    store.repair()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(_name: &str) -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn record(id: &str, name: &str) -> ScriptRecord {
        ScriptRecord {
            id: id.to_owned(),
            name: name.to_owned(),
            matches: vec!["https://example.com/*".to_owned()],
            run_at: "document-end".to_owned(),
            inject_into: "page".to_owned(),
            world: "MAIN".to_owned(),
            installed_at: 1.0,
            ..Default::default()
        }
    }

    #[test]
    fn a_store_round_trips_a_record() {
        let root = tempdir("record");
        let mut store = Store::new(root.path());

        assert!(store.open(true).unwrap());
        store.lock().unwrap();
        let folder = store.scripts_dir.join("a");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("meta.json"),
            serde_json::to_string(&record("a", "A")).unwrap(),
        )
        .unwrap();

        assert_eq!(store.find("A").unwrap().unwrap().id, "a");
        assert_eq!(store.find("a").unwrap().unwrap().name, "A");
    }

    #[test]
    fn failed_journal_write_keeps_both_directories_and_allows_recovery() {
        let parent = tempfile::tempdir().unwrap();
        let first = parent.path().join("first");
        let second = parent.path().join("second");
        for path in [&first, &second] {
            std::fs::create_dir(path).unwrap();
            std::fs::write(
                path.join("name"),
                path.file_name().unwrap().to_string_lossy().as_bytes(),
            )
            .unwrap();
        }
        let result = swap_with_journal(&first, &second, |file, _| {
            file.write_all(b"{")?;
            Err(std::io::Error::other("disk full"))
        });
        assert!(result.is_err());
        recover_swaps(parent.path()).unwrap();
        assert_eq!(std::fs::read(first.join("name")).unwrap(), b"first");
        assert_eq!(std::fs::read(second.join("name")).unwrap(), b"second");
    }

    #[test]
    fn a_swap_exchanges_folders() {
        let root = tempdir("swap");
        let first = root.path().join("first");
        let second = root.path().join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        std::fs::write(first.join("which"), "first").unwrap();
        std::fs::write(second.join("which"), "second").unwrap();

        swap(&first, &second).unwrap();

        assert_eq!(
            std::fs::read_to_string(first.join("which")).unwrap(),
            "second"
        );
        assert_eq!(
            std::fs::read_to_string(second.join("which")).unwrap(),
            "first"
        );
    }

    #[test]
    fn validates_a_manifest() {
        let meta = meta_from_record(&record("a", "A"));
        let manifest = json!({
            "manifest_version": 3,
            "name": EXTENSION_NAME,
            "version": manifest_version(1),
            "description": EXTENSION_DESCRIPTION,
            "content_scripts": manifest_entries(&meta, "js/a.js"),
        });
        let files: HashSet<String> = ["js/a.js".to_owned()].into_iter().collect();

        validate_manifest(&manifest, &files).expect("it validates");
    }
}
