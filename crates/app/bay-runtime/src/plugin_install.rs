//! Consent-aware installation. Inert staging, durable host approval, then file activation.
//! Recovery never infers approval from a candidate's presence in the Plugins folder.

use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard},
    time::SystemTime,
};

use bay_plugins::{
    files::{self, Package, Staged},
    grants::{AccessDiff, Approval, Pending, Record},
    manifest::{Manifest, Refusal, valid_id},
};

/// Sibling of Plugins, outside settings and any plugin-owned storage.
pub const APPROVALS_DIR: &str = "PluginApprovals";

fn error(e: impl std::fmt::Display) -> Refusal {
    Refusal(format!("Plugin approval: {e}"))
}

fn location(approvals: &Path, id: &str) -> Result<PathBuf, Refusal> {
    if !valid_id(id) {
        return Err(error("invalid plugin identity"));
    }
    Ok(approvals.join(format!("{id}.json")))
}

const MAX_CACHED_JOURNALS: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
struct JournalFingerprint {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    nlink: u64,
    #[cfg(unix)]
    mode: u32,
    #[cfg(unix)]
    mtime_sec: i64,
    #[cfg(unix)]
    mtime_nsec: i64,
    #[cfg(unix)]
    ctime_sec: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
    #[cfg(not(unix))]
    created: Option<SystemTime>,
}

impl JournalFingerprint {
    fn from_meta(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            len: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            dev: meta.dev(),
            #[cfg(unix)]
            ino: meta.ino(),
            #[cfg(unix)]
            nlink: meta.nlink(),
            #[cfg(unix)]
            mode: meta.mode(),
            #[cfg(unix)]
            mtime_sec: meta.mtime(),
            #[cfg(unix)]
            mtime_nsec: meta.mtime_nsec(),
            #[cfg(unix)]
            ctime_sec: meta.ctime(),
            #[cfg(unix)]
            ctime_nsec: meta.ctime_nsec(),
            #[cfg(not(unix))]
            created: meta.created().ok(),
        }
    }
}

struct CachedJournal {
    fingerprint: JournalFingerprint,
    record: Record,
    /// Last `Package` verified against `record.active` (with `record.pending.is_none()`).
    verified_package: Option<Package>,
}

static JOURNAL_CACHE: OnceLock<RwLock<HashMap<PathBuf, CachedJournal>>> = OnceLock::new();

fn journal_cache() -> &'static RwLock<HashMap<PathBuf, CachedJournal>> {
    JOURNAL_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn cache_read() -> RwLockReadGuard<'static, HashMap<PathBuf, CachedJournal>> {
    journal_cache()
        .read()
        .unwrap_or_else(PoisonError::into_inner)
}

fn cache_write() -> RwLockWriteGuard<'static, HashMap<PathBuf, CachedJournal>> {
    journal_cache()
        .write()
        .unwrap_or_else(PoisonError::into_inner)
}

fn evict_cache(path: &Path) {
    if cache_read().contains_key(path) {
        cache_write().remove(path);
    }
}

fn with_location<T>(
    approvals: &Path,
    id: &str,
    f: impl FnOnce(&Path) -> Result<T, Refusal>,
) -> Result<T, Refusal> {
    if !valid_id(id) {
        return Err(error("invalid plugin identity"));
    }
    thread_local! {
        static SCRATCH: RefCell<PathBuf> = const { RefCell::new(PathBuf::new()) };
    }
    SCRATCH.with(|cell| {
        let mut path = cell.borrow_mut();
        path.clear();
        path.push(approvals);
        path.push(id);
        let mut os = std::mem::take(&mut *path).into_os_string();
        os.push(".json");
        *path = PathBuf::from(os);
        f(path.as_path())
    })
}

fn read_plain_file(path: &Path, id: &str) -> Result<(JournalFingerprint, Record), Refusal> {
    let file = fs::File::open(path).map_err(error)?;
    let meta = file.metadata().map_err(error)?;
    if !meta.is_file() {
        return Err(error("the grant journal must be a plain file"));
    }
    let fingerprint = JournalFingerprint::from_meta(&meta);
    let mut bytes = Vec::new();
    file.take(256 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() > 256 * 1024 {
        return Err(error("the grant journal is too large"));
    }
    let record: Record = serde_json::from_slice(&bytes).map_err(error)?;
    record.validate(id)?;
    Ok((fingerprint, record))
}

fn read(approvals: &Path, id: &str) -> Result<Option<Record>, Refusal> {
    let path = location(approvals, id)?;
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {}
        Ok(_) => {
            evict_cache(&path);
            return Err(error("the grant journal must be a plain file"));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            evict_cache(&path);
            return Ok(None);
        }
        Err(e) => {
            evict_cache(&path);
            return Err(error(e));
        }
    }
    match read_plain_file(&path, id) {
        Ok((_, record)) => Ok(Some(record)),
        Err(e) => {
            evict_cache(&path);
            Err(e)
        }
    }
}

/// Metadata-validated read for hot read-only callers (`still_approved`, `active_grant`,
/// `active_source`). Always stats the journal via `symlink_metadata` so external
/// revocation, modification, deletion, or symlink replacement is detected immediately.
fn read_cached<T>(
    approvals: &Path,
    id: &str,
    on_hit: impl FnOnce(&CachedJournal) -> Result<T, Refusal>,
    on_miss: impl FnOnce(&Record) -> Result<(T, Option<Package>), Refusal>,
) -> Result<Option<T>, Refusal> {
    with_location(approvals, id, |path| {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => meta,
            Ok(_) => {
                evict_cache(path);
                return Err(error("the grant journal must be a plain file"));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                evict_cache(path);
                return Ok(None);
            }
            Err(e) => {
                evict_cache(path);
                return Err(error(e));
            }
        };
        let fp = JournalFingerprint::from_meta(&meta);
        {
            let guard = cache_read();
            if let Some(entry) = guard.get(path)
                && entry.fingerprint == fp
            {
                return on_hit(entry).map(Some);
            }
        }
        let (open_fp, record) = match read_plain_file(path, id) {
            Ok(loaded) => loaded,
            Err(e) => {
                evict_cache(path);
                return Err(e);
            }
        };
        let (out, verified_package) = on_miss(&record)?;
        let mut guard = cache_write();
        if guard.len() >= MAX_CACHED_JOURNALS && !guard.contains_key(path) {
            guard.clear();
        }
        guard.insert(
            path.to_path_buf(),
            CachedJournal {
                fingerprint: open_fp,
                record,
                verified_package,
            },
        );
        Ok(Some(out))
    })
}

/// Holds a plugin's lock. Closing the file isn't enough to let go: a program being started at that moment
/// has a copy of it for an instant.
#[derive(Debug)]
struct Held(fs::File);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// A single host writer per plugin. The OS releases the lock after interruption.
fn lock(approvals: &Path, id: &str) -> Result<Held, Refusal> {
    location(approvals, id)?;
    fs::create_dir_all(approvals).map_err(error)?;
    if !fs::symlink_metadata(approvals).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
        return Err(error("the host approval folder must be a real directory"));
    }
    if let Some(parent) = approvals.parent() {
        files::sync_directory(parent).map_err(error)?;
    }
    let lock_path = approvals.join(format!("{id}.lock"));
    if fs::symlink_metadata(&lock_path).is_ok_and(|m| !m.is_file() || m.file_type().is_symlink()) {
        return Err(error("the host approval lock must be a plain file"));
    }
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
        .map_err(error)?;
    lock.try_lock().map_err(error)?;
    Ok(Held(lock))
}

fn write(approvals: &Path, record: &Record) -> Result<(), Refusal> {
    record.validate(&record.id)?;
    let target = location(approvals, &record.id)?;
    let draft = approvals.join(format!("{}.next", record.id));
    match fs::symlink_metadata(&draft) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
            fs::remove_file(&draft).map_err(error)?
        }
        Ok(_) => return Err(error("the grant draft must be a plain file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(error(e)),
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&draft)
        .map_err(error)?;
    file.write_all(&serde_json::to_vec(record).map_err(error)?)
        .map_err(error)?;
    file.sync_all().map_err(error)?;
    fs::rename(&draft, &target).map_err(error)?;
    evict_cache(&target);
    files::sync_directory(approvals).map_err(error)
}

// A pre-process-trust journal can identify an installed or rollback copy for
// review. It cannot authorize execution. Keep the old grant unchanged until
// the user approves the new process authority.
fn installed_copy(grant: &Approval, package: &Package) -> bool {
    let mut expected = Approval::new(package, grant.source.clone());
    *grant == expected || (expected.access.remove("process.trust.v1") && *grant == expected)
}

/// Recover only an already durably approved candidate. Otherwise restore the previous code.
fn recover_locked(root: &Path, approvals: &Path, id: &str) -> Result<(), Refusal> {
    let Some(mut record) = read(approvals, id)? else {
        return Ok(());
    };
    let Some(pending) = record.pending.clone() else {
        return Ok(());
    };
    let target = root.join(id);
    let backup = root.join(&pending.backup);
    let candidate = files::check_package(&target).ok();
    if candidate
        .as_ref()
        .is_some_and(|p| installed_copy(&pending.approval, p))
    {
        record.active = Some(pending.approval);
    } else if let Some(active) = &record.active {
        if !candidate
            .as_ref()
            .is_some_and(|p| installed_copy(active, p))
        {
            let old = files::check_package(&backup)?;
            if !installed_copy(active, &old) {
                return Err(error("the rollback copy does not match its approval"));
            }
            if target.exists() {
                return Err(error(
                    "the installed copy changed during recovery; retained the approved backup",
                ));
            }
            fs::rename(&backup, &target).map_err(error)?;
            files::sync_directory(root).map_err(error)?;
        }
    } else if target.exists() {
        return Err(error("the candidate does not match its durable approval"));
    }
    record.pending = None;
    write(approvals, &record)?;
    let _ = fs::remove_dir_all(root.join(pending.staging));
    let _ = fs::remove_dir_all(backup);
    Ok(())
}

pub fn recover(root: &Path, approvals: &Path, id: &str) -> Result<(), Refusal> {
    let _guard = lock(approvals, id)?;
    recover_locked(root, approvals, id)
}

/// Revoke before removing the folder. Even an interrupted removal must not restore
/// the active grant on the next launch or qualify a reinstall for retained access.
pub fn uninstall(root: &Path, approvals: &Path, id: &str) -> Result<(), Refusal> {
    let _guard = lock(approvals, id)?;
    recover_locked(root, approvals, id)?;
    write(
        approvals,
        &Record {
            format: 1,
            id: id.to_owned(),
            pending: None,
            active: None,
        },
    )?;
    if !files::remove(root, id) {
        return Err(error("couldn’t remove the plugin folder"));
    }
    files::sync_directory(root).map_err(error)?;
    let target = location(approvals, id)?;
    fs::remove_file(&target).map_err(error)?;
    evict_cache(&target);
    files::sync_directory(approvals).map_err(error)
}

/// Permit pre-ledger v1 installations unchanged; managed copies must match durable approval.
/// This also runs recovery for interrupted replacement before a sandbox may start.
pub fn executable(root: &Path, approvals: &Path, manifest: &Manifest) -> Result<Package, Refusal> {
    let _guard = lock(approvals, &manifest.id)?;
    recover_locked(root, approvals, &manifest.id)?;

    let package = files::check_package(&root.join(&manifest.id))?;
    if package.manifest != *manifest {
        return Err(error("the installed manifest changed before startup"));
    }
    if let Some(record) = read(approvals, &manifest.id)? {
        if record
            .active
            .as_ref()
            .is_some_and(|a| !a.matches(&package) && installed_copy(a, &package))
        {
            return Err(error(
                "Add this plugin again to review trusted program access",
            ));
        }
        if !record.active.as_ref().is_some_and(|a| a.matches(&package)) {
            return Err(error(
                "the installed package has no matching approval; restore the approved copy before retrying",
            ));
        }
    } else {
        // Only v1 predates the ledger. Losing a v2 grant must never restore authority.
        manifest
            .legacy_runtime()
            .map_err(|_| error("v2 requires an explicit approval"))?;
        // Retain existing v1 enable/permission semantics, then bind subsequent starts to these bytes.
        let record = Record {
            format: 1,
            id: manifest.id.clone(),
            pending: None,
            active: Some(Approval::new(
                &package,
                root.join(&manifest.id).to_string_lossy().into_owned(),
            )),
        };
        write(approvals, &record)?;
    }
    Ok(package)
}

/// Match the exact running package on every privileged request, including after revocation.
pub fn still_approved(approvals: &Path, package: &Package) -> bool {
    let mut record_verified_hit = false;
    let approved = read_cached(
        approvals,
        &package.manifest.id,
        |entry| {
            if entry.verified_package.as_ref() == Some(package) {
                return Ok(true);
            }
            if entry.record.pending.is_some() {
                return Ok(false);
            }
            let matched = entry
                .record
                .active
                .as_ref()
                .is_some_and(|grant| grant.matches(package));
            record_verified_hit = matched;
            Ok(matched)
        },
        |record| {
            let matched = record.pending.is_none()
                && record
                    .active
                    .as_ref()
                    .is_some_and(|grant| grant.matches(package));
            Ok((matched, matched.then(|| package.clone())))
        },
    )
    .is_ok_and(|matched| matched.unwrap_or(false));
    if record_verified_hit {
        let _ = with_location(approvals, &package.manifest.id, |path| {
            let mut guard = cache_write();
            if let Some(entry) = guard.get_mut(path)
                && entry.record.pending.is_none()
                && entry
                    .record
                    .active
                    .as_ref()
                    .is_some_and(|grant| grant.matches(package))
            {
                entry.verified_package = Some(package.clone());
            }
            Ok(())
        });
    }
    approved
}

/// The child gets only bytes captured while computing the approved digest.
pub fn portable_entry(
    root: &Path,
    approvals: &Path,
    expected: &Package,
) -> Result<String, Refusal> {
    let (actual, bytes) = files::checked_entry(&root.join(&expected.manifest.id), 1024 * 1024)?;
    if actual != *expected
        || expected.manifest.manifest_version != 2
        || !still_approved(approvals, expected)
    {
        return Err(error("the portable plugin changed or lost approval"));
    }
    String::from_utf8(bytes).map_err(error)
}

/// The host either explicitly approves this review or retains already-approved reduced/unchanged access.
/// Rejecting an update is represented by dropping `Prepared`, never by an activation decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewDecision {
    Approved,
    RetainExisting,
}

/// An immutable consent candidate. Reject by dropping; no installed code or enable state changes.
#[derive(Debug)]
pub struct Prepared {
    staged: Staged,
    approval: Approval,
    baseline: Option<Package>,
    record: Option<Record>,
    diff: AccessDiff,
}

impl Prepared {
    pub fn package_sha256(&self) -> &str {
        &self.approval.package_sha256
    }

    pub fn baseline(&self) -> Option<&Package> {
        self.baseline.as_ref()
    }

    pub(super) fn previous_grant(&self) -> Option<&Approval> {
        self.record.as_ref()?.active.as_ref()
    }

    pub fn manifest(&self) -> &Manifest {
        &self.staged.package().manifest
    }

    pub fn diff(&self) -> &AccessDiff {
        &self.diff
    }

    pub fn source(&self) -> &str {
        &self.approval.source
    }

    /// Unchanged/reduced access may retain grants. New access always needs explicit host approval.
    pub fn activate(
        self,
        root: &Path,
        approvals: &Path,
        decision: ReviewDecision,
    ) -> Result<Manifest, Refusal> {
        let id = &self.approval.id;
        let _guard = lock(approvals, id)?;
        if self.diff.requires_review() && decision != ReviewDecision::Approved {
            return Err(error("access review was declined"));
        }
        if read(approvals, id)? != self.record {
            return Err(error("approval state changed; review the candidate again"));
        }
        let current = if root.join(id).exists() {
            Some(files::check_package(&root.join(id))?)
        } else {
            None
        };
        if current != self.baseline {
            return Err(error(
                "the installed code changed; review the candidate again",
            ));
        }
        self.staged.verify()?;
        let staging = self
            .staged
            .folder()
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| error("invalid staging path"))?
            .to_owned();
        let backup = staging.replacen(".adding-", ".removing-", 1);
        let active = self
            .record
            .as_ref()
            .and_then(|r| r.active.clone())
            .or_else(|| {
                self.baseline
                    .as_ref()
                    .filter(|p| p.manifest.legacy_runtime().is_ok())
                    .map(|p| Approval::new(p, root.join(id).to_string_lossy().into_owned()))
            });
        let mut record = Record {
            format: 1,
            id: id.clone(),
            active,
            pending: Some(Pending {
                approval: self.approval.clone(),
                staging,
                backup: backup.clone(),
            }),
        };
        // No executable path is changed unless this write, including its flush, succeeds.
        write(approvals, &record)?;
        self.staged.activate(root, &root.join(&backup))?;
        record.active = Some(self.approval.clone());
        record.pending = None;
        write(approvals, &record)?;
        let _ = fs::remove_dir_all(root.join(backup));
        Ok(self.manifest().clone())
    }
}

pub(super) fn active_grant(approvals: &Path, id: &str) -> Result<Option<Approval>, Refusal> {
    let grant = read_cached(
        approvals,
        id,
        |entry| {
            if entry.record.pending.is_some() {
                return Err(error("installation recovery pending"));
            }
            Ok(entry.record.active.clone())
        },
        |record| {
            if record.pending.is_some() {
                return Err(error("installation recovery pending"));
            }
            Ok((record.active.clone(), None))
        },
    )?;
    Ok(grant.flatten())
}

pub fn active_source(approvals: &Path, id: &str) -> Result<Option<String>, Refusal> {
    let source = read_cached(
        approvals,
        id,
        |entry| {
            if entry.record.pending.is_some() {
                return Err(error("installation recovery pending"));
            }
            Ok(entry
                .record
                .active
                .as_ref()
                .map(|grant| grant.source.clone()))
        },
        |record| {
            if record.pending.is_some() {
                return Err(error("installation recovery pending"));
            }
            Ok((
                record.active.as_ref().map(|grant| grant.source.clone()),
                None,
            ))
        },
    )?;
    Ok(source.flatten())
}

pub fn prepare(root: &Path, approvals: &Path, source: &Path) -> Result<Prepared, Refusal> {
    prepare_from(root, approvals, source, None)
}

pub(super) const DEVELOPMENT: &str = "development:";

/// The folder is registered only by activating this review. The same journal transaction
/// also removes registration on uninstall or replacement by an ordinary package.
pub fn prepare_development(
    root: &Path,
    approvals: &Path,
    source: &Path,
) -> Result<Prepared, Refusal> {
    if !fs::symlink_metadata(source).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
        return Err(error("select a real development directory"));
    }
    let canonical = source.canonicalize().map_err(error)?;
    for managed in [root, approvals] {
        fs::create_dir_all(managed).map_err(error)?;
        let managed = managed.canonicalize().map_err(error)?;
        if canonical.starts_with(&managed) || managed.starts_with(&canonical) {
            return Err(error(
                "development folders must be separate from installed plugins and approvals",
            ));
        }
    }
    // A plugin can write beneath its own data folder. Never let those writes
    // turn into another plugin's code through an automatic reload.
    if let Some(parent) = root.parent() {
        for sibling in ["PluginData", "PluginPages"] {
            let managed = parent.join(sibling);
            if managed.try_exists().map_err(error)?
                && canonical.starts_with(managed.canonicalize().map_err(error)?)
            {
                return Err(error("development folders can’t be inside plugin storage"));
            }
        }
    }
    let path = canonical
        .to_str()
        .ok_or_else(|| error("the development folder path must be UTF-8"))?;
    let prepared = prepare_from(
        root,
        approvals,
        &canonical,
        Some(format!("{DEVELOPMENT}{path}")),
    )?;
    // A mod shows nothing until its preview is applied, so its folder can't reload by itself.
    if prepared.manifest().is_mod() {
        return Err(error(
            "a mod isn’t watched; add its folder again to preview a change",
        ));
    }
    if (prepared.baseline.is_some() || prepared.previous_grant().is_some())
        && prepared
            .previous_grant()
            .is_none_or(|grant| grant.source != prepared.source())
    {
        return Err(error(
            "use a different plugin id or remove the existing installation first",
        ));
    }
    Ok(prepared)
}

/// Only trusted package verifiers and the explicit development flow can supply provenance.
pub(super) fn prepare_from(
    root: &Path,
    approvals: &Path,
    source: &Path,
    provenance: Option<String>,
) -> Result<Prepared, Refusal> {
    let staged = files::stage(root, source)?;
    let id = &staged.package().manifest.id;
    let _guard = lock(approvals, id)?;
    recover_locked(root, approvals, id)?;
    let record = read(approvals, id)?;
    let baseline = if root.join(id).exists() {
        Some(files::check_package(&root.join(id))?)
    } else {
        None
    };
    // Never adopt changed managed code as the baseline authority.
    if let Some(record) = &record
        && baseline
            .as_ref()
            .is_some_and(|p| !record.active.as_ref().is_some_and(|a| installed_copy(a, p)))
    {
        return Err(error(
            "installed code differs from its grant; restore the approved copy before updating",
        ));
    }
    // An update can't turn a mod into code, or the other way round, under the approval the first one got.
    let is_mod = staged.package().manifest.is_mod();
    if baseline
        .as_ref()
        .is_some_and(|p| p.manifest.is_mod() != is_mod)
        || record
            .as_ref()
            .and_then(|r| r.active.as_ref())
            .is_some_and(|a| a.is_mod() != is_mod)
    {
        return Err(error(if is_mod {
            "a plugin with this id is installed; remove it before adding a mod with the same id"
        } else {
            "a mod with this id is installed; remove it before adding a plugin with the same id"
        }));
    }
    let canonical = source.canonicalize().map_err(error)?;
    let source = canonical
        .to_str()
        .ok_or_else(|| error("the source folder path must be UTF-8"))?
        .to_owned();
    let approval = Approval::new(staged.package(), provenance.unwrap_or(source));
    let diff = AccessDiff::between(record.as_ref().and_then(|r| r.active.as_ref()), &approval);
    Ok(Prepared {
        staged,
        approval,
        baseline,
        record,
        diff,
    })
}

/// Recover journals even when interruption left the installed folder temporarily absent.
pub fn recover_all(root: &Path, approvals: &Path) -> Vec<(String, String)> {
    let entries = match fs::read_dir(approvals) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => return vec![(APPROVALS_DIR.into(), error(e).0)],
    };
    let mut problems = Vec::new();
    for entry in entries {
        let result = entry.map_err(error).and_then(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".json") else {
                return Ok(());
            };
            recover(root, approvals, id)
        });
        if let Err(e) = result {
            problems.push((APPROVALS_DIR.into(), e.0));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_program_started_meanwhile_does_not_keep_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let approvals = dir.path().join("Approvals");
        let held = lock(&approvals, "sample").unwrap();
        let _copy = held.0.try_clone().unwrap();
        assert!(lock(&approvals, "sample").is_err());
        drop(held);
        lock(&approvals, "sample").unwrap();
    }

    struct Fixture {
        dir: tempfile::TempDir,
        root: PathBuf,
        grants: PathBuf,
        source: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("Plugins");
            let grants = dir.path().join(APPROVALS_DIR);
            let source = dir.path().join("source");
            fs::create_dir(&source).unwrap();
            let f = Self {
                dir,
                root,
                grants,
                source,
            };
            f.package(false, "// old");
            f
        }
        fn package(&self, tabs: bool, code: &str) {
            fs::write(self.source.join("manifest.json"), json!({"manifestVersion":1,"id":"hello","name":"Hello","version":"1","permissions":{"tabs":tabs}}).to_string()).unwrap();
            fs::write(self.source.join("main.js"), code).unwrap();
        }
        fn prepare(&self) -> Prepared {
            prepare(&self.root, &self.grants, &self.source).unwrap()
        }
        fn install(&self) {
            self.prepare()
                .activate(&self.root, &self.grants, ReviewDecision::Approved)
                .unwrap();
        }
        fn code(&self) -> String {
            fs::read_to_string(self.root.join("hello/main.js")).unwrap()
        }
        fn executable(&self) -> Result<(), Refusal> {
            executable(
                &self.root,
                &self.grants,
                &files::manifest_in(&self.root.join("hello"))?,
            )
            .map(|_| ())
        }
        fn pending(&self, p: &Prepared) -> Record {
            let staging = p
                .staged
                .folder()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            Record {
                format: 1,
                id: "hello".into(),
                active: read(&self.grants, "hello").unwrap().and_then(|r| r.active),
                pending: Some(Pending {
                    approval: p.approval.clone(),
                    backup: staging.replacen(".adding-", ".removing-", 1),
                    staging,
                }),
            }
        }
    }

    #[test]
    fn rejection_keeps_code_enable_settings_and_grants_untouched() {
        let f = Fixture::new();
        f.install();
        fs::write(
            f.dir.path().join("plugins.json"),
            r#"{"enabled":{"hello":true}}"#,
        )
        .unwrap();
        let old = fs::read(f.grants.join("hello.json")).unwrap();
        f.package(true, "// new");
        let p = f.prepare();
        assert!(p.diff.requires_review());
        drop(p);
        assert_eq!(f.code(), "// old");
        assert_eq!(fs::read(f.grants.join("hello.json")).unwrap(), old);
        assert!(
            fs::read_to_string(f.dir.path().join("plugins.json"))
                .unwrap()
                .contains("true")
        );
        assert!(
            f.prepare()
                .activate(&f.root, &f.grants, ReviewDecision::RetainExisting)
                .is_err()
        );
        assert_eq!(f.code(), "// old");
        assert!(f.executable().is_ok());
    }

    #[test]
    fn grant_write_failure_never_replaces_an_executable_package_and_retry_works() {
        let f = Fixture::new();
        f.install();
        f.package(true, "// new");
        let p = f.prepare();
        // A deterministic write failure, including when tests run as an administrator.
        fs::create_dir(f.grants.join("hello.next")).unwrap();
        assert!(
            p.activate(&f.root, &f.grants, ReviewDecision::Approved)
                .is_err()
        );
        assert_eq!(f.code(), "// old");
        assert!(f.executable().is_ok());
        fs::remove_dir(f.grants.join("hello.next")).unwrap();
        f.install();
        assert_eq!(f.code(), "// new");
        assert!(f.executable().is_ok());
    }

    #[test]
    fn failed_first_grant_write_leaves_no_executable_candidate() {
        let f = Fixture::new();
        let p = f.prepare();
        fs::create_dir(f.grants.join("hello.next")).unwrap();
        assert!(
            p.activate(&f.root, &f.grants, ReviewDecision::Approved)
                .is_err()
        );
        assert!(!f.root.join("hello").exists());
        assert!(files::manifests(&f.root).0.is_empty());
    }

    #[test]
    fn recovery_at_each_durable_transaction_boundary_is_idempotent() {
        // 0 staged; 1 grants durable; 2 old moved aside; 3 candidate moved; 4 final ledger durable.
        for keep_staging in [false, true] {
            for boundary in 0..=4 {
                let f = Fixture::new();
                f.install();
                f.package(true, "// candidate");
                let p = f.prepare();
                let mut r = f.pending(&p);
                let pending = r.pending.clone().unwrap();
                let backup = f.root.join(&pending.backup);
                if boundary >= 1 {
                    write(&f.grants, &r).unwrap();
                }
                if boundary >= 2 {
                    fs::rename(f.root.join("hello"), &backup).unwrap();
                }
                if boundary >= 3 {
                    fs::rename(p.staged.folder(), f.root.join("hello")).unwrap();
                }
                if boundary >= 4 {
                    r.active = Some(pending.approval);
                    r.pending = None;
                    write(&f.grants, &r).unwrap();
                }
                // Dropping imitates cleanup; the durable record must suffice with or without staging.
                if keep_staging {
                    std::mem::forget(p);
                } else {
                    drop(p);
                }
                assert!(
                    recover_all(&f.root, &f.grants).is_empty(),
                    "boundary {boundary}"
                );
                assert!(recover_all(&f.root, &f.grants).is_empty());
                assert_eq!(
                    f.code(),
                    if boundary >= 3 {
                        "// candidate"
                    } else {
                        "// old"
                    },
                    "boundary {boundary}"
                );
                assert!(f.executable().is_ok(), "boundary {boundary}");
                // Every interruption permits another update.
                f.package(false, "// retry");
                f.install();
                assert_eq!(f.code(), "// retry");
            }
        }
    }

    #[test]
    fn first_install_interruption_never_infers_approval_from_presence() {
        let f = Fixture::new();
        let p = f.prepare();
        let r = f.pending(&p);
        write(&f.grants, &r).unwrap();
        drop(p);
        assert!(recover_all(&f.root, &f.grants).is_empty());
        // A manually copied candidate is managed but unapproved, even if enabled in plugins.json.
        files::install(&f.root, &f.source).unwrap();
        assert!(f.executable().is_err());
        assert!(prepare(&f.root, &f.grants, &f.source).is_err());
        fs::remove_dir_all(f.root.join("hello")).unwrap();
        assert!(f.prepare().diff.requires_review());
    }

    #[test]
    fn malformed_journals_and_tampered_packages_fail_closed() {
        let f = Fixture::new();
        f.install();
        let original = fs::read(f.grants.join("hello.json")).unwrap();
        for bytes in [
            b"{".as_slice(),
            br#"{"format":9,"id":"hello","active":null,"pending":null}"#,
        ] {
            fs::write(f.grants.join("hello.json"), bytes).unwrap();
            assert!(f.executable().is_err());
            assert!(prepare(&f.root, &f.grants, &f.source).is_err());
        }
        fs::write(f.grants.join("hello.json"), original).unwrap();
        fs::write(f.root.join("hello/main.js"), "// tampered").unwrap();
        assert!(f.executable().is_err());
        assert!(prepare(&f.root, &f.grants, &f.source).is_err());
    }

    #[test]
    fn v1_transition_rollback_and_scope_reapproval() {
        let f = Fixture::new();
        files::install(&f.root, &f.source).unwrap();
        assert!(f.executable().is_ok()); // existing installs retain v1 semantics
        f.package(true, "// approved");
        f.install();
        f.package(false, "// reduced");
        let p = f.prepare();
        assert!(!p.diff.requires_review());
        p.activate(&f.root, &f.grants, ReviewDecision::RetainExisting)
            .unwrap();
        f.package(true, "// expanded");
        assert!(
            f.prepare()
                .activate(&f.root, &f.grants, ReviewDecision::RetainExisting)
                .is_err()
        );
        assert_eq!(f.code(), "// reduced");
        // An older Bay still parses the installed v1 copy and unchanged plugins.json.
        assert!(
            files::manifest_in(&f.root.join("hello"))
                .unwrap()
                .legacy_runtime()
                .is_ok()
        );
    }

    #[test]
    fn stale_reviews_and_staged_tampering_cannot_activate() {
        let f = Fixture::new();
        f.install();
        f.package(true, "// candidate");
        let first = f.prepare();
        let second = f.prepare();
        first
            .activate(&f.root, &f.grants, ReviewDecision::Approved)
            .unwrap();
        assert!(
            second
                .activate(&f.root, &f.grants, ReviewDecision::Approved)
                .is_err()
        );
        let p = f.prepare();
        fs::write(p.staged.folder().join("main.js"), "// tampered").unwrap();
        assert!(
            p.activate(&f.root, &f.grants, ReviewDecision::Approved)
                .is_err()
        );
        assert_eq!(f.code(), "// candidate");
    }

    #[test]
    fn portable_start_and_calls_require_a_live_matching_grant() {
        let f = Fixture::new();
        fs::write(f.source.join("manifest.json"),r#"{"manifestVersion":2,"apiVersion":1,"id":"hello","name":"Hello","version":"1","capabilities":[]}"#).unwrap();
        f.install();
        let package = files::check_package(&f.root.join("hello")).unwrap();
        f.executable().unwrap();
        assert_eq!(
            portable_entry(&f.root, &f.grants, &package).unwrap(),
            "// old"
        );
        fs::write(f.root.join("hello/main.js"), "// replacement").unwrap();
        assert!(portable_entry(&f.root, &f.grants, &package).is_err());
        fs::write(f.root.join("hello/main.js"), "// old").unwrap();
        fs::remove_file(f.grants.join("hello.json")).unwrap();
        assert!(!still_approved(&f.grants, &package));
        assert!(f.executable().is_err());
        assert!(portable_entry(&f.root, &f.grants, &package).is_err());
    }

    #[test]
    fn removing_a_package_revokes_its_grant_and_reinstall_requires_consent() {
        let f = Fixture::new();
        f.install();
        let p = files::check_package(&f.root.join("hello")).unwrap();
        uninstall(&f.root, &f.grants, "hello").unwrap();
        assert!(!still_approved(&f.grants, &p));
        assert!(!f.root.join("hello").exists());
        assert!(f.prepare().diff().requires_review());
    }

    #[cfg(unix)]
    #[test]
    fn a_removal_that_fails_takes_nothing_and_can_be_asked_for_again() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        f.install();
        let mut saved = crate::plugin_host::Saved::default();
        saved.begin_removal("hello", &Default::default());
        let allow = |folder: &Path, mode| {
            fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap()
        };
        for folder in [&f.grants, &f.root] {
            allow(folder, 0o500);
            assert!(uninstall(&f.root, &f.grants, "hello").is_err());
            assert!(f.root.join("hello").exists());
            assert!(
                saved.half_removed(&f.root).is_empty(),
                "its row is still there"
            );
            allow(folder, 0o700);
        }
        uninstall(&f.root, &f.grants, "hello").unwrap();
        assert!(!f.root.join("hello").exists());
        assert_eq!(saved.half_removed(&f.root), ["hello"]);
        uninstall(&f.root, &f.grants, "hello").unwrap();
    }

    #[test]
    fn dormant_process_grants_require_review_without_reinstalling() {
        let f = Fixture::new();
        fs::write(f.source.join("manifest.json"),json!({
            "manifestVersion":2,"apiVersion":1,"id":"hello","name":"Hello","version":"1",
            "capabilities":[{"kind":"processes","scope":{"type":"executable","path":"/bin/cat","trusted":true}}]
        }).to_string()).unwrap();
        f.install();
        let mut old = read(&f.grants, "hello").unwrap().unwrap();
        assert!(
            old.active
                .as_mut()
                .unwrap()
                .access
                .remove("process.trust.v1")
        );
        write(&f.grants, &old).unwrap();
        assert!(f.executable().is_err());
        let candidate = f.prepare();
        assert!(candidate.diff().added.contains("process.trust.v1"));
        assert!(
            candidate
                .activate(&f.root, &f.grants, ReviewDecision::RetainExisting)
                .is_err()
        );
        assert!(f.executable().is_err());
        f.install();
        f.executable().unwrap();
        fs::write(f.root.join("hello/main.js"), "changed").unwrap();
        assert!(prepare(&f.root, &f.grants, &f.source).is_err());
    }

    #[test]
    fn approval_cache_hits_and_detects_external_revocation_tamper_and_symlink_swap() {
        let f = Fixture::new();
        f.install();
        let package = files::check_package(&f.root.join("hello")).unwrap();
        let journal = f.grants.join("hello.json");

        // Warm cache via still_approved and active_source.
        assert!(still_approved(&f.grants, &package));
        assert!(active_source(&f.grants, "hello").unwrap().is_some());
        {
            let guard = cache_read();
            let entry = guard.get(&journal).expect("journal should be cached");
            assert_eq!(entry.verified_package.as_ref(), Some(&package));
        }

        // Subsequent calls hit the cache and match.
        assert!(still_approved(&f.grants, &package));
        assert!(active_grant(&f.grants, "hello").unwrap().is_some());

        // External atomic revocation (active: null) is detected immediately.
        let original = fs::read(&journal).unwrap();
        let revoked = json!({"format": 1, "id": "hello", "active": null, "pending": null});
        let tmp = f.grants.join("hello.ext");
        fs::write(&tmp, serde_json::to_vec(&revoked).unwrap()).unwrap();
        fs::rename(&tmp, &journal).unwrap();
        assert!(!still_approved(&f.grants, &package));
        assert!(active_source(&f.grants, "hello").unwrap().is_none());

        // External corrupt journal fails closed and evicts cache.
        fs::write(&journal, b"{broken").unwrap();
        assert!(!still_approved(&f.grants, &package));
        assert!(active_source(&f.grants, "hello").is_err());
        assert!(!cache_read().contains_key(&journal));

        // Restore valid journal via atomic rename and re-verify.
        fs::write(&tmp, &original).unwrap();
        fs::rename(&tmp, &journal).unwrap();
        assert!(still_approved(&f.grants, &package));

        // External deletion is detected immediately and evicts cache.
        fs::remove_file(&journal).unwrap();
        assert!(!still_approved(&f.grants, &package));
        assert!(active_source(&f.grants, "hello").unwrap().is_none());
        assert!(!cache_read().contains_key(&journal));

        // External symlink swap to a valid journal elsewhere fails closed immediately.
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let elsewhere = f.dir.path().join("other.json");
            fs::write(&elsewhere, &original).unwrap();
            // First populate cache with a real file at `journal`.
            fs::write(&journal, &original).unwrap();
            assert!(still_approved(&f.grants, &package));
            // Swap `journal` with a symlink to `elsewhere`.
            fs::remove_file(&journal).unwrap();
            symlink(&elsewhere, &journal).unwrap();
            assert!(!still_approved(&f.grants, &package));
            assert!(active_source(&f.grants, "hello").is_err());
            assert!(!cache_read().contains_key(&journal));
        }
    }
}
