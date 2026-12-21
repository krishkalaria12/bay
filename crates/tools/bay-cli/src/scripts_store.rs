//! The installed scripts and the Bay Scripts extension, as `bay scripts` keeps them.

use std::collections::{BTreeMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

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

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ScriptRecord {
    pub name: String,
    pub namespace: String,
    pub version: String,
    pub description: String,
    pub matches: Vec<String>,
    pub exclude_matches: Vec<String>,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
    pub run_at: String,
    pub inject_into: String,
    pub noframes: bool,
    pub warnings: Vec<String>,
    pub id: String,
    pub world: String,
    pub source_file: String,
    pub source: String,
    pub installed_at: f64,
    pub updated_at: f64,
    pub updated: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusRecord {
    pub generation: Option<f64>,
    pub profiles: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, Error)]
#[error("{0}")]
pub struct StoreError(pub String);

impl StoreError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl From<std::io::Error> for StoreError {
    fn from(error: std::io::Error) -> Self {
        Self(error.to_string())
    }
}

pub fn random_hex(bytes: usize) -> String {
    let mut data = vec![0u8; bytes];
    let _ = getrandom::fill(&mut data);
    hex::encode(data)
}

/// Exchanges two folders under the same parent, so a reader sees one or the other, never neither.
pub fn swap(first: &Path, second: &Path) -> Result<(), StoreError> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        let first_c = CString::new(first.to_string_lossy().as_bytes())
            .map_err(|_| StoreError::new("a folder name has a null byte"))?;
        let second_c = CString::new(second.to_string_lossy().as_bytes())
            .map_err(|_| StoreError::new("a folder name has a null byte"))?;
        #[cfg(target_os = "macos")]
        let res = unsafe {
            libc::renameatx_np(
                libc::AT_FDCWD,
                first_c.as_ptr(),
                libc::AT_FDCWD,
                second_c.as_ptr(),
                libc::RENAME_SWAP,
            )
        };
        #[cfg(not(target_os = "macos"))]
        let res = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                first_c.as_ptr(),
                libc::AT_FDCWD,
                second_c.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        };
        if res != 0 {
            return Err(StoreError::new(format!(
                "can't swap {} and {}",
                first.display(),
                second.display()
            )));
        }
        Ok(())
    }

    #[cfg(not(unix))]
    {
        let parent = second
            .parent()
            .filter(|p| first.parent() == Some(*p))
            .ok_or_else(|| StoreError::new("directory exchanges must stay in one folder"))?;
        let temporary = parent.join(format!(".swap-{}", random_hex(6)));
        let journal = PathBuf::from(format!("{}.json", temporary.display()));
        let record = json!({
            "first": first.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            "second": second.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        });
        let _ = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&journal)?
            .write_all(record.to_string().as_bytes());
        std::fs::rename(second, &temporary)?;
        if let Err(error) = std::fs::rename(first, second) {
            if std::fs::rename(&temporary, second).is_err() {
                return Err(StoreError::new(format!(
                    "can't restore {}; its previous contents remain in {}",
                    second.display(),
                    temporary.display()
                )));
            }
            remove_tree(&journal);
            return Err(error.into());
        }
        if let Err(error) = std::fs::rename(&temporary, first) {
            if std::fs::rename(second, first).is_err()
                || std::fs::rename(&temporary, second).is_err()
            {
                return Err(StoreError::new(format!(
                    "can't restore exchanged folders; preserve {}, {} and {}",
                    first.display(),
                    second.display(),
                    temporary.display()
                )));
            }
            remove_tree(&journal);
            return Err(error.into());
        }
        remove_tree(&journal);
        Ok(())
    }
}

#[derive(Deserialize)]
struct SwapJournal {
    first: String,
    second: String,
}

fn is_safe_folder_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['\\', '/', '\0', ':'])
}

fn is_swap_journal(name: &str) -> bool {
    name.strip_prefix(".swap-")
        .and_then(|s| s.strip_suffix(".json"))
        .is_some_and(|hex| {
            hex.len() == 12 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

fn recover_swaps(directory: &Path) -> Result<(), StoreError> {
    if !directory.exists() {
        return Ok(());
    }
    for entry in std::fs::read_dir(directory)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if !is_swap_journal(&name) {
            continue;
        }
        let journal = directory.join(&name);
        let meta = std::fs::symlink_metadata(&journal)?;
        #[cfg(unix)]
        let linked = {
            use std::os::unix::fs::MetadataExt;
            meta.nlink() != 1
        };
        #[cfg(not(unix))]
        let linked = false;
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 4096 || linked {
            return Err(StoreError::new(format!(
                "can't recover {}: not a plain journal",
                journal.display()
            )));
        }
        let record: SwapJournal =
            serde_json::from_str::<SwapJournal>(&std::fs::read_to_string(&journal)?)
                .ok()
                .filter(|r| is_safe_folder_name(&r.first) && is_safe_folder_name(&r.second))
                .ok_or_else(|| {
                    StoreError::new(format!(
                        "can't recover {}: invalid folder names",
                        journal.display()
                    ))
                })?;
        let temp_name = name.trim_end_matches(".json");
        if record.first == record.second || record.first == temp_name || record.second == temp_name
        {
            return Err(StoreError::new(format!(
                "can't recover {}: overlapping folder names",
                journal.display()
            )));
        }
        let (first, second, temporary) = (
            directory.join(&record.first),
            directory.join(&record.second),
            directory.join(temp_name),
        );
        let present = |path: &Path| -> Result<bool, StoreError> {
            if !path.exists() {
                return Ok(false);
            }
            let info = std::fs::symlink_metadata(path)?;
            if !info.is_dir() || info.file_type().is_symlink() {
                return Err(StoreError::new(format!(
                    "can't recover {}: {} isn't a plain folder",
                    journal.display(),
                    path.display()
                )));
            }
            Ok(true)
        };
        match (present(&temporary)?, present(&first)?, present(&second)?) {
            (true, true, false) => std::fs::rename(&temporary, &second)?,
            (true, false, true) => std::fs::rename(&temporary, &first)?,
            (false, _, true) => {}
            _ => {
                return Err(StoreError::new(format!(
                    "can't recover {}; its folders were preserved",
                    journal.display()
                )));
            }
        }
        std::fs::remove_file(&journal)?;
    }
    Ok(())
}

struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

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
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            return Err(StoreError::new(format!(
                "{} is a symbolic link",
                path.display()
            )));
        }
        Err(error) => return Err(error.into()),
    };
    let meta = file.metadata()?;
    #[cfg(unix)]
    let bad_link = {
        use std::os::unix::fs::MetadataExt;
        meta.nlink() != 1
    };
    #[cfg(not(unix))]
    let bad_link = false;
    if !meta.is_file() || bad_link {
        return Err(StoreError::new(format!(
            "{} must be a plain file without links",
            path.display()
        )));
    }
    if file.try_lock().is_err() {
        return Ok(None);
    }
    Ok(Some(Lock(file)))
}

pub fn read_file_safe(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() {
        return Err(StoreError::new(format!(
            "{} is a symbolic link",
            path.display()
        )));
    }
    if !meta.is_file() {
        return Err(StoreError::new(format!(
            "{} isn't a regular file",
            path.display()
        )));
    }
    if meta.len() > MAX_FILE {
        return Err(StoreError::new(format!("{} is too big", path.display())));
    }
    Ok(Some(std::fs::read(path)?))
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), StoreError> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut temp = tempfile::Builder::new().prefix(".tmp-").tempfile_in(dir)?;
    temp.write_all(data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o644))?;
    }
    temp.persist(path).map_err(|e| StoreError::from(e.error))?;
    Ok(())
}

pub fn remove_tree(path: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() && !meta.file_type().is_symlink() {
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
            return if create {
                Err(StoreError::new(format!(
                    "{} doesn't exist",
                    self.data_root.display()
                )))
            } else {
                Ok(false)
            };
        }
        if !create && !self.path.exists() {
            return Ok(false);
        }
        for directory in [&self.path, &self.scripts_dir] {
            if directory.exists() {
                let info = std::fs::symlink_metadata(directory)?;
                if info.file_type().is_symlink() || !info.is_dir() {
                    return Err(StoreError::new(format!(
                        "{} must be a plain folder",
                        directory.display()
                    )));
                }
            } else if create {
                let mut builder = std::fs::DirBuilder::new();
                builder.recursive(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    builder.mode(if directory == &self.path {
                        0o700
                    } else {
                        0o755
                    });
                }
                builder.create(directory)?;
            }
        }
        Ok(true)
    }

    pub fn lock_path(&self) -> PathBuf {
        self.path.join(".lock")
    }

    pub fn try_lock(&mut self) -> Result<bool, StoreError> {
        if self.lock.is_some() {
            return Ok(true);
        }
        let Some(lock) = acquire_lock(&self.lock_path())? else {
            return Ok(false);
        };
        self.lock = Some(lock);
        if let Err(error) =
            recover_swaps(&self.path).and_then(|()| recover_swaps(&self.scripts_dir))
        {
            self.unlock();
            return Err(error);
        }
        Ok(true)
    }

    pub fn lock(&mut self) -> Result<(), StoreError> {
        if self.lock.is_some() {
            return Err(StoreError::new("this scripts store is already locked"));
        }
        let deadline = Instant::now() + Duration::from_secs(LOCK_TIMEOUT);
        while !self.try_lock()? {
            if Instant::now() >= deadline {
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
        let Some(data) = read_file_safe(&self.scripts_dir.join(id).join("meta.json"))? else {
            return Ok(None);
        };
        Ok(serde_json::from_slice::<ScriptRecord>(&data)
            .ok()
            .filter(|r| r.id == id))
    }

    pub fn installed(&self) -> Result<Vec<ScriptRecord>, StoreError> {
        if !self.scripts_dir.exists() {
            return Ok(Vec::new());
        }
        let mut found = Vec::new();
        for entry in std::fs::read_dir(&self.scripts_dir)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let full = self.scripts_dir.join(&name);
            let meta = std::fs::symlink_metadata(&full)?;
            if meta.file_type().is_symlink() {
                return Err(StoreError::new(format!(
                    "{} is a symbolic link; remove it",
                    full.display()
                )));
            }
            if meta.is_dir()
                && let Some(record) = self.read_record(&name)?
            {
                found.push(record);
            }
        }
        found.sort_by(|a, b| {
            a.installed_at
                .total_cmp(&b.installed_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(found)
    }

    pub fn find(&self, name: &str) -> Result<Option<ScriptRecord>, StoreError> {
        let scripts = self.installed()?;
        Ok(scripts
            .iter()
            .find(|r| r.name == name)
            .or_else(|| scripts.iter().find(|r| r.id == name))
            .cloned())
    }

    pub fn status(&self) -> Result<Option<StatusRecord>, StoreError> {
        Ok(read_file_safe(&self.path.join(STATUS))?
            .and_then(|data| serde_json::from_slice(&data).ok()))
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
        let reported = self
            .status()
            .ok()
            .flatten()
            .and_then(|s| s.generation)
            .map(|g| g.max(0.0) as u64)
            .unwrap_or(0);
        self.generation()
            .max(self.extension_generation())
            .max(reported)
            + 1
    }

    pub fn stage_record(&self, build: &Build) -> Result<(String, ScriptRecord), StoreError> {
        let meta = &build.meta;
        let previous = self.read_record(&meta.id)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|t| t.as_secs_f64())
            .unwrap_or_default();
        let suffix = SOURCE_SUFFIXES
            .iter()
            .find(|s| build.path.to_string_lossy().ends_with(*s))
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
            installed_at: previous.as_ref().map(|r| r.installed_at).unwrap_or(now),
            updated_at: now,
            updated: previous.is_some(),
        };
        let stage_name = format!(".stage-{}-{}", meta.id, random_hex(6));
        let stage_path = self.scripts_dir.join(&stage_name);
        std::fs::create_dir_all(&stage_path)?;
        let result = (|| -> Result<(), StoreError> {
            std::fs::write(stage_path.join(&source_name), &build.source)?;
            std::fs::write(stage_path.join("script.js"), &build.js)?;
            std::fs::write(
                stage_path.join("meta.json"),
                serde_json::to_string_pretty(&record).unwrap_or_default() + "\n",
            )?;
            Ok(())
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
        std::fs::create_dir_all(stage_path.join("js"))?;
        let result = (|| -> Result<(), StoreError> {
            let mut entries = Vec::new();
            let mut js_files = HashSet::new();
            for (record, folder) in records {
                let script = read_file_safe(&self.scripts_dir.join(folder).join("script.js"))?
                    .ok_or_else(|| {
                        StoreError::new(format!("{} has no script.js; reinstall it", record.id))
                    })?;
                let rel = format!("js/{}.js", record.id);
                std::fs::write(stage_path.join(&rel), &script)?;
                js_files.insert(rel.clone());
                entries.extend(manifest_entries(&meta_from_record(record), &rel));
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
            std::fs::write(stage_path.join("manifest.json"), &text)?;
            std::fs::write(stage_path.join(GENERATION), format!("{generation}\n"))?;
            Ok(())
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
        if present && !std::fs::symlink_metadata(&extension)?.is_dir() {
            return Err(StoreError::new(format!(
                "{} isn't a folder the bay command made; move it away first",
                extension.display()
            )));
        }
        let Some(staged) = staged else {
            if !present {
                return Ok(None);
            }
            let old_name = format!(".extension-old-{}", random_hex(6));
            std::fs::rename(&extension, self.path.join(&old_name))?;
            return Ok(Some(old_name));
        };
        let staged_path = self.path.join(staged);
        if present {
            swap(&staged_path, &extension)?;
            return Ok(Some(staged.to_owned()));
        }
        std::fs::rename(&staged_path, &extension)?;
        Ok(None)
    }

    pub fn restore_extension(
        &self,
        staged: Option<&str>,
        old: Option<&str>,
    ) -> Result<(), StoreError> {
        let extension = self.path.join(EXTENSION);
        match (old, staged) {
            (Some(old), Some(staged)) if old == staged => {
                swap(&self.path.join(staged), &extension)?
            }
            (Some(old), _) => std::fs::rename(self.path.join(old), &extension)?,
            (None, Some(_)) if extension.exists() => remove_tree(&extension),
            _ => {}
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
        let (mut staged_record, mut record) = (None, None);
        let plan: Vec<(ScriptRecord, String)> = if let Some(build) = add {
            let (stage_name, staged) = self.stage_record(build)?;
            staged_record = Some(stage_name.clone());
            record = Some(staged.clone());
            let mut plan: Vec<_> = current
                .into_iter()
                .filter(|r| r.id != staged.id)
                .map(|r| {
                    let id = r.id.clone();
                    (r, id)
                })
                .collect();
            plan.push((staged, stage_name));
            plan.sort_by(|a, b| a.0.installed_at.total_cmp(&b.0.installed_at));
            plan
        } else if let Some(id) = remove {
            let found = current
                .iter()
                .find(|r| r.id == id)
                .cloned()
                .ok_or_else(|| StoreError::new(format!("no installed script has id {id}")))?;
            record = Some(found);
            current
                .into_iter()
                .filter(|r| r.id != id)
                .map(|r| {
                    let id = r.id.clone();
                    (r, id)
                })
                .collect()
        } else {
            current
                .into_iter()
                .map(|r| {
                    let id = r.id.clone();
                    (r, id)
                })
                .collect()
        };

        let (mut staged_ext, mut old_ext, mut published) = (None, None, false);
        let result = (|| -> Result<(), StoreError> {
            staged_ext = (!plan.is_empty())
                .then(|| self.build_extension(&plan, generation))
                .transpose()?;
            if plan.is_empty() && self.extension_present() {
                write_atomic(
                    &self.path.join(GENERATION),
                    format!("{generation}\n").as_bytes(),
                )?;
            }
            old_ext = self.publish_extension(staged_ext.as_deref())?;
            published = true;
            if let Some(record) = &record {
                self.commit_record(staged_record.as_deref(), &record.id, add.is_none())?;
            }
            Ok(())
        })();

        if let Err(error) = result {
            if published
                && let Err(restore) =
                    self.restore_extension(staged_ext.as_deref(), old_ext.as_deref())
            {
                return Err(StoreError::new(format!(
                    "couldn't restore the previous extension; staged folders were preserved: {restore}"
                )));
            }
            if let Some(staged) = &staged_record {
                remove_tree(&self.scripts_dir.join(staged));
            }
            if let Some(staged) = &staged_ext {
                remove_tree(&self.path.join(staged));
            }
            return Err(error);
        }

        for leftover in [old_ext, staged_ext].into_iter().flatten() {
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
            if target.exists() {
                let trash = self
                    .scripts_dir
                    .join(format!(".old-{record_id}-{}", random_hex(6)));
                std::fs::rename(&target, &trash)?;
                remove_tree(&trash);
            }
            return Ok(());
        }
        let staged = staged.ok_or_else(|| StoreError::new("no staged record"))?;
        let staged_path = self.scripts_dir.join(staged);
        if target.exists() {
            if !std::fs::symlink_metadata(&target)?.is_dir() {
                return Err(StoreError::new(format!(
                    "{} isn't a folder the bay command made",
                    target.display()
                )));
            }
            swap(&staged_path, &target)?;
            remove_tree(&staged_path);
        } else {
            std::fs::rename(&staged_path, &target)?;
        }
        Ok(())
    }

    pub fn expected_manifest(&self, records: &[ScriptRecord]) -> Vec<Value> {
        records
            .iter()
            .flat_map(|r| manifest_entries(&meta_from_record(r), &format!("js/{}.js", r.id)))
            .collect()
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
            let Some(data) = read_file_safe(&extension.join("manifest.json"))? else {
                return Ok(false);
            };
            let Ok(manifest) = serde_json::from_slice::<Value>(&data) else {
                return Ok(false);
            };
            if manifest.get("content_scripts")
                != Some(&Value::Array(self.expected_manifest(records)))
            {
                return Ok(false);
            }
            let js_dir = extension.join("js");
            if !js_dir.exists() {
                return Ok(false);
            }
            let mut files: Vec<String> = std::fs::read_dir(&js_dir)?
                .map(|e| Ok(e?.file_name().to_string_lossy().into_owned()))
                .collect::<Result<_, std::io::Error>>()?;
            files.sort();
            let mut expected: Vec<String> =
                records.iter().map(|r| format!("{}.js", r.id)).collect();
            expected.sort();
            if files != expected {
                return Ok(false);
            }
            for r in records {
                let src = read_file_safe(&self.scripts_dir.join(&r.id).join("script.js"))?;
                let ext = read_file_safe(&js_dir.join(format!("{}.js", r.id)))?;
                if src.is_none() || src != ext {
                    return Ok(false);
                }
            }
            Ok(true)
        })();
        matches!(check, Ok(true))
    }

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
        let reported = status.as_ref().and_then(|s| s.generation);
        let still_loaded = status
            .as_ref()
            .and_then(|s| s.profiles.as_ref())
            .is_some_and(|p| {
                p.values()
                    .any(|r| r.get("ok").and_then(Value::as_bool).unwrap_or(false))
            });
        if reported.is_some_and(|r| r >= current as f64) && still_loaded {
            let (_, generation) = self.apply(None, None)?;
            return Ok(Some(format!(
                "the last uninstall stopped before telling Bay; published generation {generation}"
            )));
        }
        Ok(None)
    }
}

fn read_number(path: &Path) -> u64 {
    let Ok(Some(data)) = read_file_safe(path) else {
        return 0;
    };
    let text = String::from_utf8_lossy(&data);
    let text = text.trim();
    if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        text.parse().unwrap_or(0)
    } else {
        0
    }
}

pub fn meta_from_record(record: &ScriptRecord) -> Meta {
    Meta {
        name: record.name.clone(),
        namespace: record.namespace.clone(),
        version: record.version.clone(),
        description: record.description.clone(),
        matches: record.matches.clone(),
        exclude_matches: record.exclude_matches.clone(),
        includes: record.includes.clone(),
        excludes: record.excludes.clone(),
        run_at: if userscript::RUN_AT.contains(&record.run_at.as_str()) {
            record.run_at.clone()
        } else {
            "document-end".to_owned()
        },
        inject_into: if userscript::INJECT_INTO.contains(&record.inject_into.as_str()) {
            record.inject_into.clone()
        } else {
            "page".to_owned()
        },
        noframes: record.noframes,
        warnings: record.warnings.clone(),
        id: record.id.clone(),
        world: if record.world == "ISOLATED" {
            "ISOLATED"
        } else {
            "MAIN"
        }
        .to_owned(),
    }
}

pub fn manifest_version(generation: u64) -> String {
    format!("1.{}.{}", (generation / 65536) % 65536, generation % 65536)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtensionManifest {
    manifest_version: u64,
    name: String,
    version: String,
    description: String,
    content_scripts: Vec<ContentScriptEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContentScriptEntry {
    matches: Vec<String>,
    #[serde(default)]
    exclude_matches: Vec<String>,
    #[serde(default)]
    include_globs: Vec<String>,
    #[serde(default)]
    exclude_globs: Vec<String>,
    js: Vec<String>,
    run_at: String,
    all_frames: bool,
    world: String,
}

/// Bay's own reading of the manifest: nothing that could make Chrome refuse the whole extension.
pub fn validate_manifest(manifest: &Value, js_files: &HashSet<String>) -> Result<(), StoreError> {
    let fail = |msg: &str| {
        StoreError::new(format!(
            "the generated manifest is invalid ({msg}); nothing was changed"
        ))
    };
    let parsed: ExtensionManifest =
        serde_json::from_value(manifest.clone()).map_err(|e| fail(&e.to_string()))?;
    if parsed.manifest_version != 3 {
        return Err(fail("manifest_version must be 3"));
    }
    if parsed.name.is_empty() || parsed.version.is_empty() || parsed.description.is_empty() {
        return Err(fail("name, version and description must be text"));
    }
    if parsed.content_scripts.is_empty() {
        return Err(fail("no content scripts"));
    }
    if parsed.content_scripts.len() > MAX_ENTRIES {
        return Err(fail(&format!(
            "{} content script entries, over Bay's limit of {MAX_ENTRIES}; uninstall some scripts",
            parsed.content_scripts.len()
        )));
    }
    let files: HashSet<&str> = parsed
        .content_scripts
        .iter()
        .flat_map(|e| e.js.iter().map(String::as_str))
        .collect();
    if files.len() > MAX_FILES {
        return Err(fail(&format!(
            "{} script files, over Bay's limit of {MAX_FILES}; uninstall some scripts",
            files.len()
        )));
    }
    for entry in &parsed.content_scripts {
        let _ = entry.all_frames;
        if entry.matches.is_empty() {
            return Err(fail("a content script has no matches"));
        }
        for p in &entry.matches {
            check_match(p, "matches").map_err(|e| fail(&e.0))?;
        }
        for p in &entry.exclude_matches {
            check_match(p, "exclude_matches").map_err(|e| fail(&e.0))?;
        }
        for g in &entry.include_globs {
            check_glob(g, "include_globs").map_err(|e| fail(&e.0))?;
        }
        for g in &entry.exclude_globs {
            check_glob(g, "exclude_globs").map_err(|e| fail(&e.0))?;
        }
        if entry.js.is_empty()
            || entry.js.len() > MAX_FILES_PER_ENTRY
            || !entry.js.iter().all(|f| js_files.contains(f))
        {
            return Err(fail("a content script names a file that isn't there"));
        }
        if !matches!(
            entry.run_at.as_str(),
            "document_start" | "document_end" | "document_idle"
        ) || !matches!(entry.world.as_str(), "MAIN" | "ISOLATED")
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
    let deadline = Instant::now() + Duration::from_secs(STATUS_TIMEOUT);
    loop {
        let status = store.status()?;
        if let Some(reported) = status.as_ref().and_then(|s| s.generation)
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
        if Instant::now() >= deadline {
            return Ok((StatusOutcome::Timeout, None));
        }
        tokio::time::sleep(Duration::from_millis(STATUS_POLL)).await;
    }
}

/// Repairs an interrupted change, when there is a store to repair. Holds the lock while it does.
pub async fn repair_if_present(data_root: &Path) -> Result<Option<String>, StoreError> {
    let mut store = Store::new(data_root);
    if !store.open(false)?
        || (!store.scripts_dir.exists() && !store.extension_present() && store.generation() == 0)
    {
        return Ok(None);
    }
    store.lock()?;
    if !store.scripts_dir.exists() {
        std::fs::create_dir_all(&store.scripts_dir)?;
    }
    store.repair()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let root = tempfile::tempdir().unwrap();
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
    fn a_swap_exchanges_folders() {
        let root = tempfile::tempdir().unwrap();
        let (first, second) = (root.path().join("first"), root.path().join("second"));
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
