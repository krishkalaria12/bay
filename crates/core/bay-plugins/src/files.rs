//! Plugins on disk: one folder each under the host's plugins folder, named by the plugin's id. A plugin comes in as a
//! copy of a folder the person picked, so changing or deleting the original changes nothing; its sandbox reads only
//! from its own folder ([`read`]), and only plain files: no links out of it, nothing hidden.

use cap_fs_ext::DirExt as _;
use cap_tempfile::{
    ambient_authority,
    cap_std::fs::{Dir, Metadata, OpenOptions},
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::manifest::{self, Manifest, Refusal, valid_id, valid_path};
use crate::{disk, lock};

/// A plugin's limits: what its folder may hold.
pub const MAX_FILES: usize = 500;
pub const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 25 * 1024 * 1024;
pub(crate) const MAX_DEPTH: usize = 8;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

/// The runtime every sandbox loads before the plugin's own script.
pub const RUNTIME: &str = include_str!("runtime.js");

/// The sandbox's content security policy: the plugin's own files and nothing else. It reaches the web only through
/// Bay (`bay.fetch`, checked against its manifest's hosts), and runs in a unique origin of its own, so no two plugins
/// share storage or can reach each other's pages.
pub const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
                       font-src 'self'; connect-src 'none'; frame-src 'none'; worker-src 'none'; object-src 'none'; \
                       base-uri 'none'; form-action 'none'; sandbox allow-scripts";

fn refuse<T>(message: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal(message.into()))
}

// The host chooses the parent. Open the package itself without following a link.
// A working directory or volume root has no final name to resolve.
fn package_dir(folder: &Path) -> Result<Dir, Refusal> {
    let opened = match (folder.parent(), folder.file_name()) {
        (Some(parent), Some(name)) => {
            let parent = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            Dir::open_ambient_dir(parent, ambient_authority())
                .and_then(|dir| dir.open_dir_nofollow(name))
        }
        _ => Dir::open_ambient_dir(folder, ambient_authority()),
    };
    opened.map_err(|_| Refusal("The plugin folder must be a real directory, not a link".into()))
}

// The digest visits sorted paths. Keep at most one nested directory open between
// adjacent files and release it at the end of this operation.
struct Reader<'a> {
    root: &'a Dir,
    last: Option<(String, Dir)>,
}

impl<'a> Reader<'a> {
    fn new(root: &'a Dir) -> Self {
        Self { root, last: None }
    }

    fn open(&mut self, path: &str) -> Option<fs::File> {
        if !valid_path(path) {
            return None;
        }
        let (parent, name) = match path.rsplit_once('/') {
            None => (self.root, path),
            Some((prefix, name)) => {
                if self.last.as_ref().is_none_or(|(p, _)| p != prefix) {
                    let mut parts = prefix.split('/');
                    let mut dir = self.root.open_dir_nofollow(parts.next()?).ok()?;
                    for part in parts {
                        dir = dir.open_dir_nofollow(part).ok()?;
                    }
                    self.last = Some((prefix.to_owned(), dir));
                }
                (&self.last.as_ref()?.1, name)
            }
        };
        // The same handle checks as private storage, including the link count.
        disk::plain(parent, name).ok()?.map(|file| file.into_std())
    }
}

fn read_limited(file: fs::File, max: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

/// The manifest in the given folder, checked.
pub fn manifest_in(folder: &Path) -> Result<Manifest, Refusal> {
    read_manifest(&package_dir(folder)?)
}

fn read_manifest(folder: &Dir) -> Result<Manifest, Refusal> {
    let file = Reader::new(folder)
        .open("manifest.json")
        .ok_or_else(|| Refusal("The folder has no manifest.json".into()))?;
    let bytes = read_limited(file, MAX_MANIFEST_BYTES)
        .ok_or_else(|| Refusal("manifest.json is too big to read".into()))?;
    let text = String::from_utf8(bytes).map_err(|_| Refusal("manifest.json isn’t UTF-8".into()))?;
    manifest::check(&text)
}

/// Every plugin in `root`, checked, and the folders there that aren't plugins Bay reads, with why.
pub fn manifests(root: &Path) -> (Vec<Manifest>, Vec<(String, String)>) {
    let mut plugins = Vec::new();
    let mut problems = Vec::new();
    let Ok(root) = Dir::open_ambient_dir(root, ambient_authority()) else {
        return (plugins, problems);
    };
    let mut entries: Vec<_> = root
        .entries()
        .map(|dir| dir.filter_map(Result::ok).collect())
        .unwrap_or_default();
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let checked = root
            .open_dir_nofollow(entry.file_name())
            .map_err(|e| Refusal(e.to_string()))
            .and_then(|dir| {
                let m = read_manifest(&dir)?;
                if m.id != name {
                    return refuse(format!(
                        "The folder is named “{name}”, but its plugin’s id is “{}”",
                        m.id
                    ));
                }
                match &m.main {
                    Some(main) if Reader::new(&dir).open(main).is_none() => {
                        return Err(missing_script(main));
                    }
                    Some(_) => {}
                    None => only_manifest(&files_in(&dir)?)?,
                }
                Ok(m)
            });
        match checked {
            Ok(m) => plugins.push(m),
            Err(error) => problems.push((name, error.0)),
        }
    }

    (plugins, problems)
}

fn missing_script(main: &str) -> Refusal {
    Refusal(format!("The plugin’s script {main} is missing"))
}

/// A mod is its manifest and nothing else, so there is no script or picture for anything to load later.
fn only_manifest(files: &BTreeMap<String, Metadata>) -> Result<(), Refusal> {
    match files.keys().find(|path| *path != "manifest.json") {
        Some(extra) => refuse(format!(
            "A mod’s folder only holds manifest.json; take out {extra}"
        )),
        None => Ok(()),
    }
}

/// Sorted relative names determine the digest order. Only development polling
/// uses the cached metadata after the walk.
fn files_in(source: &Dir) -> Result<BTreeMap<String, Metadata>, Refusal> {
    fn visit(
        dir: &Dir,
        prefix: &str,
        depth: usize,
        out: &mut BTreeMap<String, Metadata>,
        total: &mut u64,
    ) -> Result<(), Refusal> {
        let entries = dir
            .entries()
            .map_err(|e| Refusal(format!("Couldn’t read the folder: {e}")))?;
        for entry in entries {
            let entry =
                entry.map_err(|e| Refusal(format!("Couldn’t list the plugin’s files: {e}")))?;
            let name = entry.file_name();
            // Hidden files (.git, .DS_Store) stay behind.
            if name.as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let name = name
                .to_str()
                .ok_or_else(|| Refusal("A plugin filename isn’t UTF-8".into()))?;
            let relative = format!("{prefix}{name}");
            let meta = entry
                .metadata()
                .map_err(|e| Refusal(format!("Couldn’t read {relative}: {e}")))?;

            if meta.file_type().is_symlink() {
                return refuse(format!(
                    "{relative} is a link; a plugin’s files must be in its folder"
                ));
            }
            if !valid_path(&relative) {
                return refuse(format!("{relative} has a name a plugin’s files can’t have"));
            }
            if meta.is_dir() {
                if depth + 1 >= MAX_DEPTH {
                    return refuse("The plugin’s folders are nested too deeply");
                }
                let child = dir
                    .open_dir_nofollow(name)
                    .map_err(|e| Refusal(format!("Couldn’t open {relative}: {e}")))?;
                visit(&child, &format!("{relative}/"), depth + 1, out, total)?;
            } else if meta.is_file() {
                if meta.len() > MAX_FILE_BYTES {
                    return refuse(format!(
                        "{relative} is bigger than {} MB",
                        MAX_FILE_BYTES / 1024 / 1024
                    ));
                }
                *total += meta.len();
                out.insert(relative, meta);
                if out.len() > MAX_FILES || *total > MAX_TOTAL_BYTES {
                    return refuse(format!(
                        "The plugin has more than {MAX_FILES} files or {} MB",
                        MAX_TOTAL_BYTES / 1024 / 1024
                    ));
                }
            } else {
                return refuse(format!("{relative} is not a plain file or directory"));
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    let mut total = 0;
    visit(source, "", 0, &mut out, &mut total)?;
    Ok(out)
}

/// A cheap hint for development polling. Never use this for authorization:
/// timestamps can be preserved across edits, so callers periodically rehash the package.
pub fn package_stamp(source: &Path) -> Result<u64, Refusal> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut stamp = DefaultHasher::new();
    for (path, metadata) in files_in(&package_dir(source)?)? {
        path.hash(&mut stamp);
        metadata.len().hash(&mut stamp);
        metadata
            .modified()
            .ok()
            .map(|time| time.into_std())
            .hash(&mut stamp);
    }
    Ok(stamp.finish())
}

/// What tells one staged or removed copy of a plugin from another: digits, as its approval record requires.
fn copy_number() -> u64 {
    getrandom::u64().expect("the system has randomness")
}

/// Static package validation and a SHA-256 provenance digest of the sorted, length-prefixed file contents.
/// Hidden development files are excluded, exactly as they are during installation.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub manifest: Manifest,
    pub digest: String,
}

pub fn check_package(source: &Path) -> Result<Package, Refusal> {
    inspect_package(source, |_, _| {})
}

/// Capture the exact entry bytes included in the digest, without reopening a mutable path.
pub fn checked_entry(source: &Path, limit: usize) -> Result<(Package, Vec<u8>), Refusal> {
    let source = Source::open(source)?;
    let Some(main) = &source.manifest.main else {
        return refuse("A mod has no script to run");
    };
    let mut entry = None;
    let package = source.inspect(|path, bytes| {
        if path == main && bytes.len() <= limit {
            entry = Some(bytes.to_vec());
        }
    })?;
    let entry = entry.ok_or_else(|| Refusal(format!("Plugin entry exceeds {limit} bytes")))?;
    Ok((package, entry))
}

/// Capture only the requested assets from the same reads as the approved digest.
pub fn checked_assets(
    source: &Path,
    expected: &Package,
    paths: &std::collections::BTreeSet<String>,
) -> Result<BTreeMap<String, Vec<u8>>, Refusal> {
    let mut assets = BTreeMap::new();
    let actual = inspect_package(source, |path, bytes| {
        if paths.contains(path) {
            assets.insert(path.to_owned(), bytes.to_vec());
        }
    })?;
    if &actual != expected || assets.len() != paths.len() {
        return refuse("The approved package changed or a declared asset is missing");
    }
    Ok(assets)
}

pub(crate) fn inspect_package(
    source: &Path,
    inspect: impl FnMut(&str, &[u8]),
) -> Result<Package, Refusal> {
    Source::open(source)?.inspect(inspect)
}

fn file_limit(path: &str) -> u64 {
    if path == "manifest.json" {
        MAX_MANIFEST_BYTES
    } else {
        MAX_FILE_BYTES
    }
}

struct Source {
    dir: Dir,
    manifest: Manifest,
    files: BTreeMap<String, Metadata>,
}

impl Source {
    fn open(source: &Path) -> Result<Self, Refusal> {
        let dir = package_dir(source)?;
        let manifest = read_manifest(&dir)?;
        let files = files_in(&dir)?;
        if !files.contains_key("manifest.json") {
            return refuse("manifest.json changed during validation; check the package again");
        }
        match &manifest.main {
            Some(main) if !files.contains_key(main) => return Err(missing_script(main)),
            Some(_) => {}
            None => only_manifest(&files)?,
        }
        Ok(Self {
            dir,
            manifest,
            files,
        })
    }

    fn copy_to(&self, destination: &Dir) -> Result<(), Refusal> {
        let mut remaining = MAX_TOTAL_BYTES;
        let mut reader = Reader::new(&self.dir);
        for path in self.files.keys() {
            let input = reader
                .open(path)
                .ok_or_else(|| Refusal(format!("Couldn’t open {path}")))?;
            let copied = copy_file(destination, path, input, file_limit(path).min(remaining))
                .map_err(|e| Refusal(format!("Couldn’t copy the plugin: {e}")))?;
            remaining -= copied;
        }
        Ok(())
    }

    fn inspect(&self, mut inspect: impl FnMut(&str, &[u8])) -> Result<Package, Refusal> {
        let mut digest = Sha256::new();
        let mut remaining = MAX_TOTAL_BYTES;
        let mut reader = Reader::new(&self.dir);
        for file in self.files.keys() {
            let bytes = reader
                .open(file)
                .and_then(|input| read_limited(input, file_limit(file).min(remaining)))
                .ok_or_else(|| {
                    Refusal(format!(
                        "Couldn’t read {file} as a plain file within the package limits"
                    ))
                })?;
            remaining -= bytes.len() as u64;
            if file == "manifest.json" {
                let text = std::str::from_utf8(&bytes)
                    .map_err(|_| Refusal("manifest.json isn’t UTF-8".into()))?;
                if manifest::check(text)? != self.manifest {
                    return refuse(
                        "manifest.json changed during validation; check the package again",
                    );
                }
            }
            digest.update((file.len() as u64).to_le_bytes());
            digest.update(file.as_bytes());
            digest.update((bytes.len() as u64).to_le_bytes());
            digest.update(&bytes);
            inspect(file, &bytes);
        }
        Ok(Package {
            manifest: self.manifest.clone(),
            digest: hex::encode(digest.finalize()),
        })
    }
}

struct ApprovedFiles {
    manifest: Manifest,
    hashes: BTreeMap<String, [u8; 32]>,
}

// Native scheme handlers may request files on a different thread from startup. Keep only
// hashes, rather than a full copy of each plugin's assets, and check the exact returned bytes.
type FileApprovals = BTreeMap<(PathBuf, String), Option<Arc<ApprovedFiles>>>;
static FILE_APPROVALS: OnceLock<Mutex<FileApprovals>> = OnceLock::new();

fn file_approvals() -> &'static Mutex<FileApprovals> {
    FILE_APPROVALS.get_or_init(Mutex::default)
}

/// Bind native file requests to this verified package until it stops or restarts.
pub fn approve_files(root: &Path, expected: &Package) -> Result<(), Refusal> {
    expected.manifest.legacy_runtime().map_err(Refusal)?;
    let root = root.canonicalize().map_err(|e| Refusal(e.to_string()))?;
    let mut hashes = BTreeMap::new();
    let package = inspect_package(&root.join(&expected.manifest.id), |path, bytes| {
        hashes.insert(path.to_owned(), Sha256::digest(bytes).into());
    })?;
    if package != *expected {
        return refuse("The plugin changed before native loading; review the package again");
    }
    let key = (root, expected.manifest.id.clone());
    lock(file_approvals()).insert(
        key,
        Some(Arc::new(ApprovedFiles {
            manifest: package.manifest,
            hashes,
        })),
    );
    Ok(())
}

/// Release file hashes while continuing to deny late requests from a stopped native host.
pub fn stop_files(root: &Path, id: &str) {
    if let Ok(root) = root.canonicalize() {
        lock(file_approvals()).insert((root, id.to_owned()), None);
    }
}

/// An inert copy retained while the host reviews access. Dropping it rejects the candidate.
#[derive(Debug)]
pub struct Staged {
    folder: PathBuf,
    package: Package,
}

impl Staged {
    pub fn folder(&self) -> &Path {
        &self.folder
    }
    pub fn package(&self) -> &Package {
        &self.package
    }

    /// Recheck the exact staged bytes immediately before recording approval or activating.
    pub fn verify(&self) -> Result<(), Refusal> {
        if check_package(&self.folder)? != self.package {
            return refuse("The staged plugin changed; choose its folder and review it again");
        }
        Ok(())
    }

    /// Keep the previous copy in `backup` until the host durably finishes its transaction.
    pub fn activate(&self, root: &Path, backup: &Path) -> Result<(), Refusal> {
        self.verify()?;
        let target = root.join(&self.package.manifest.id);
        if backup.exists() {
            return refuse("An earlier plugin replacement needs recovery");
        }
        let had_old = target.exists();
        if had_old {
            fs::rename(&target, backup)
                .map_err(|e| Refusal(format!("Couldn’t replace the plugin: {e}")))?;
        }
        if let Err(error) = fs::rename(&self.folder, &target) {
            if had_old {
                let _ = fs::rename(backup, &target);
            }
            return refuse(format!("Couldn’t add the plugin: {error}"));
        }
        sync_directory(root)
            .map_err(|e| Refusal(format!("Couldn’t save the plugin replacement: {e}")))?;
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Flush directory entries on platforms that support opening directories.
pub fn sync_directory(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        fs::File::open(path)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

// Each folder is opened relative to the last, even when it already existed.
fn copy_file(destination: &Dir, path: &str, input: fs::File, max: u64) -> std::io::Result<u64> {
    let mut parts = path.split('/');
    let name = parts.next_back().expect("validated relative path");
    let mut parent = destination;
    let mut opened;
    for part in parts {
        match parent.create_dir(part) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        opened = parent.open_dir_nofollow(part)?;
        parent = &opened;
    }
    let permissions = input.metadata()?.permissions();
    // Keep the writable creation handle for FlushFileBuffers on Windows, including
    // when the source's read-only permissions are restored on the staged copy.
    let mut output = parent
        .open_with(name, OpenOptions::new().write(true).create_new(true))?
        .into_std();
    let copied = std::io::copy(&mut input.take(max + 1), &mut output)?;
    if copied > max {
        return Err(std::io::Error::other(
            "A plugin file grew beyond its size limit during staging",
        ));
    }
    output.set_permissions(permissions)?;
    output.sync_all()?;
    Ok(copied)
}

// Flush children before their parent. On Linux a directory handle can be
// O_PATH, so open the directory for reading before syncing it.
#[cfg(unix)]
fn sync_staged(dir: &Dir, depth: usize) -> std::io::Result<()> {
    for entry in dir.entries()? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            if depth + 1 >= MAX_DEPTH {
                return Err(std::io::Error::other(
                    "The plugin’s folders are nested too deeply",
                ));
            }
            sync_staged(&dir.open_dir_nofollow(entry.file_name())?, depth + 1)?;
        }
    }
    dir.open(".")?.sync_all()
}

/// Copy and validate before exposing any executable candidate at its installed path.
pub fn stage(root: &Path, source: &Path) -> Result<Staged, Refusal> {
    let source = Source::open(source)?;
    let package = source.inspect(|_, _| {})?;
    fs::create_dir_all(root)
        .map_err(|e| Refusal(format!("Couldn’t make the plugins folder: {e}")))?;
    let staging = root.join(format!(".adding-{}-{}", package.manifest.id, copy_number()));
    fs::create_dir(&staging).map_err(|e| Refusal(format!("Couldn’t stage the plugin: {e}")))?;
    let staged = Staged {
        folder: staging,
        package,
    };
    let destination = package_dir(&staged.folder)?;
    source.copy_to(&destination)?;
    staged.verify()?;
    #[cfg(unix)]
    sync_staged(&destination, 0).map_err(|e| Refusal(e.to_string()))?;
    sync_directory(root).map_err(|e| Refusal(e.to_string()))?;
    if let Some(parent) = root.parent() {
        sync_directory(parent).map_err(|e| Refusal(e.to_string()))?;
    }
    Ok(staged)
}

/// Compatibility install API for existing hosts. Consent-aware hosts use `stage` first.
pub fn install(root: &Path, source: &Path) -> Result<Manifest, Refusal> {
    let manifest = check_package(source)?.manifest;
    let target = root.join(&manifest.id);
    if source
        .canonicalize()
        .ok()
        .zip(target.canonicalize().ok())
        .is_some_and(|(a, b)| a == b)
    {
        return Ok(manifest);
    }
    let staged = stage(root, source)?;
    let manifest = staged.package().manifest.clone();
    let old = root.join(format!(".removing-{}-{}", manifest.id, copy_number()));
    staged.activate(root, &old)?;
    let _ = fs::remove_dir_all(old);
    Ok(manifest)
}

/// Deletes the plugin `id` from `root`; true once it's gone.
pub fn remove(root: &Path, id: &str) -> bool {
    if !valid_id(id) {
        return false;
    }
    let target = root.join(id);
    if !target.exists() {
        return true;
    }
    let gone = root.join(format!(".removing-{id}-{}", copy_number()));
    fs::rename(&target, &gone).is_ok() && {
        let _ = fs::remove_dir_all(&gone);
        true
    }
}

/// A file's type, by its extension.
pub fn mime_type(path: &str) -> &'static str {
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "js" | "mjs" => "text/javascript",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "txt" | "md" => "text/plain",
        _ => "application/octet-stream",
    }
}

/// The page a sandbox opens: the runtime, then the plugin's script.
pub fn host_page(manifest: &Manifest) -> String {
    let (Ok(()), Some(main)) = (manifest.legacy_runtime(), &manifest.main) else {
        return "<!doctype html><title>Unsupported plugin API</title>".into();
    };
    format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"><title>{}</title>\n<script src=\"runtime.js\"></script>\n<script src=\"../{}\"></script>\n</head><body></body></html>\n",
        manifest.id,
        bay_url::encode_path(main)
    )
}

/// A file of plugin `id` for its sandbox, and its type: `__bay/host.html` and `__bay/runtime.js` are Bay's, anything
/// else a plain file in the plugin's own folder. None for anything else.
pub fn read(root: &Path, id: &str, path: &str) -> Option<(Vec<u8>, &'static str)> {
    if !valid_id(id) {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let path_on_disk = root.join(id);
    let approval = lock(file_approvals()).get(&(root, id.to_owned())).cloned();
    let approved = match approval {
        Some(None) => return None,
        Some(Some(approved)) => Some(approved),
        None => None, // Legacy native hosts retain their existing file API.
    };
    let folder = package_dir(&path_on_disk).ok()?;
    // Defense in depth for native/FFI consumers that bypass the GPUI start gate.
    let manifest = match &approved {
        Some(approved) => approved.manifest.clone(),
        None => read_manifest(&folder).ok()?,
    };
    manifest.legacy_runtime().ok()?;
    let path = path.split(['?', '#']).next().unwrap_or_default();

    match path {
        "__bay/host.html" => {
            return Some((host_page(&manifest).into_bytes(), "text/html"));
        }
        "__bay/runtime.js" => return Some((RUNTIME.as_bytes().to_vec(), "text/javascript")),
        _ => {}
    }
    let bytes = read_limited(Reader::new(&folder).open(path)?, MAX_FILE_BYTES)?;
    if let Some(approved) = approved
        && approved.hashes.get(path)? != &<[u8; 32]>::from(Sha256::digest(&bytes))
    {
        return None;
    }
    Some((bytes, mime_type(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, path: &str, text: &str) {
        let file = dir.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn plugin(dir: &Path, id: &str) {
        write(
            dir,
            "manifest.json",
            &format!(r#"{{"manifestVersion":1,"id":"{id}","name":"Hi","version":"1"}}"#),
        );
        write(dir, "main.js", "bay.commands.on('hi', () => {});");
        write(dir, "lib/util.js", "export {};");
        write(dir, ".git/config", "secret");
    }

    #[test]
    fn hard_links_are_refused_even_when_the_approved_bytes_match() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("hello");
        plugin(&folder, "hello");
        let package = check_package(&folder).unwrap();
        approve_files(root.path(), &package).unwrap();
        let alias = root.path().join("other.js");
        fs::hard_link(folder.join("lib/util.js"), &alias).unwrap();
        assert!(check_package(&folder).is_err());
        assert!(read(root.path(), "hello", "lib/util.js").is_none());
        assert!(stage(root.path(), &folder).is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
        fs::remove_file(alias).unwrap();
        assert_eq!(check_package(&folder).unwrap(), package);

        fs::hard_link(folder.join("manifest.json"), root.path().join("other.json")).unwrap();
        assert!(manifest_in(&folder).is_err());
        assert!(manifests(root.path()).0.is_empty());
    }

    #[test]
    fn relative_package_roots_and_nested_entries_keep_their_digest() {
        let folder = tempfile::tempdir_in(".").unwrap();
        plugin(folder.path(), "hello");
        let relative = Path::new(folder.path().file_name().unwrap());
        let expected = check_package(folder.path()).unwrap();
        assert_eq!(check_package(relative).unwrap(), expected);
        let (checked, entry) = checked_entry(&relative.join("."), 1024).unwrap();
        assert_eq!(checked, expected);
        assert_eq!(entry, fs::read(folder.path().join("main.js")).unwrap());
        assert!(checked_entry(relative, 1).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn inspection_keeps_the_open_package_when_the_folder_is_renamed() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("hello");
        plugin(&folder, "hello");
        let expected = check_package(&folder).unwrap();
        let source = Source::open(&folder).unwrap();
        fs::rename(&folder, root.path().join("original")).unwrap();
        plugin(&folder, "hello");
        write(&folder, "main.js", "// edited");
        assert_eq!(source.inspect(|_, _| {}).unwrap(), expected);
        assert_ne!(check_package(&folder).unwrap(), expected);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_directory_cannot_supply_a_script_or_an_approved_asset() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("hello");
        plugin(&folder, "hello");
        write(
            &folder,
            "manifest.json",
            r#"{"manifestVersion":1,"id":"hello","name":"Hi","version":"1","main":"lib/util.js"}"#,
        );
        let package = check_package(&folder).unwrap();
        approve_files(root.path(), &package).unwrap();
        let moved = root.path().join(".original");
        fs::rename(folder.join("lib"), &moved).unwrap();
        symlink(&moved, folder.join("lib")).unwrap();
        assert!(check_package(&folder).is_err());
        assert!(package_stamp(&folder).is_err());
        assert!(manifests(root.path()).0.is_empty());
        assert!(read(root.path(), "hello", "lib/util.js").is_none());
        fs::remove_file(folder.join("lib")).unwrap();
        fs::rename(&moved, folder.join("lib")).unwrap();
        fs::rename(&folder, &moved).unwrap();
        symlink(&moved, &folder).unwrap();
        assert!(read(root.path(), "hello", "main.js").is_none());
    }

    #[test]
    fn actual_bytes_still_have_to_fit_after_listing() {
        let folder = tempfile::tempdir().unwrap();
        plugin(folder.path(), "hello");
        let source = Source::open(folder.path()).unwrap();
        let manifest = folder.path().join("manifest.json");
        let mut text = fs::read_to_string(&manifest).unwrap();
        text.push_str(&" ".repeat(MAX_MANIFEST_BYTES as usize));
        fs::write(manifest, text).unwrap();
        assert!(source.inspect(|_, _| {}).is_err());
        let target = tempfile::tempdir().unwrap();
        assert!(
            source
                .copy_to(&package_dir(target.path()).unwrap())
                .is_err()
        );
    }

    #[test]
    fn approvals_and_stops_hold_after_a_panic_under_their_lock() {
        let root = tempfile::tempdir().unwrap();
        plugin(&root.path().join("hello"), "hello");
        let package = check_package(&root.path().join("hello")).unwrap();
        let held = std::thread::spawn(|| {
            let _held = lock(file_approvals());
            panic!("while holding the lock");
        });
        assert!(held.join().is_err());
        approve_files(root.path(), &package).unwrap();
        assert!(read(root.path(), "hello", "main.js").is_some());
        stop_files(root.path(), "hello");
        assert!(read(root.path(), "hello", "main.js").is_none());
    }

    #[test]
    fn a_plugin_is_copied_listed_and_removed() {
        let source = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        plugin(source.path(), "hello");

        let m = install(root.path(), source.path()).unwrap();
        assert_eq!(m.id, "hello");
        assert!(root.path().join("hello/lib/util.js").is_file());
        assert!(
            !root.path().join("hello/.git").exists(),
            "hidden files stay behind"
        );

        let (plugins, problems) = manifests(root.path());
        assert_eq!(plugins[0].id, "hello");
        assert!(problems.is_empty());

        // A second install replaces the first.
        write(source.path(), "main.js", "// new");
        install(root.path(), source.path()).unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join("hello/main.js")).unwrap(),
            "// new"
        );
        assert_eq!(
            fs::read_dir(root.path()).unwrap().count(),
            1,
            "no staging folders left"
        );

        assert!(remove(root.path(), "hello"));
        assert!(!root.path().join("hello").exists());
        assert!(!remove(root.path(), "../etc"));
    }

    #[test]
    fn a_folder_that_isnt_its_plugin_is_a_problem() {
        let root = tempfile::tempdir().unwrap();
        plugin(&root.path().join("other"), "hello");
        fs::create_dir_all(root.path().join("empty")).unwrap();

        let (plugins, problems) = manifests(root.path());
        assert!(plugins.is_empty());
        let folders: Vec<_> = problems.iter().map(|(folder, _)| folder.as_str()).collect();
        assert_eq!(folders, vec!["empty", "other"]);
    }

    #[test]
    fn install_refuses_a_missing_script_and_links() {
        let source = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        write(
            source.path(),
            "manifest.json",
            r#"{"manifestVersion":1,"id":"hello","name":"Hi","version":"1"}"#,
        );
        assert!(
            install(root.path(), source.path())
                .unwrap_err()
                .0
                .contains("main.js is missing")
        );

        write(source.path(), "main.js", "");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hosts", source.path().join("hosts")).unwrap();
            assert!(
                install(root.path(), source.path())
                    .unwrap_err()
                    .0
                    .contains("is a link")
            );
        }
    }

    #[test]
    fn the_sandbox_reads_only_its_own_plain_files() {
        let source = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        plugin(source.path(), "hello");
        install(root.path(), source.path()).unwrap();
        write(root.path(), "secret.txt", "nope");

        let (page, mime) = read(root.path(), "hello", "__bay/host.html").unwrap();
        assert_eq!(mime, "text/html");
        assert!(
            String::from_utf8(page)
                .unwrap()
                .contains(r#"<script src="../main.js"></script>"#)
        );
        assert!(read(root.path(), "hello", "__bay/runtime.js").is_some());

        let (script, mime) = read(root.path(), "hello", "lib/util.js?v=2").unwrap();
        assert_eq!(
            (script.as_slice(), mime),
            (b"export {};".as_slice(), "text/javascript")
        );

        for bad in [
            "../secret.txt",
            "lib/../../secret.txt",
            "manifest.json/..",
            ".git/config",
            "",
            "lib",
        ] {
            assert!(read(root.path(), "hello", bad).is_none(), "{bad}");
        }
        assert!(read(root.path(), "../hello", "main.js").is_none());

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                root.path().join("secret.txt"),
                root.path().join("hello/out.txt"),
            )
            .unwrap();
            assert!(read(root.path(), "hello", "out.txt").is_none());
        }
    }

    #[test]
    fn the_host_page_escapes_the_script_path() {
        let m = manifest::check(r#"{"manifestVersion":1,"id":"hello","name":"Hi","version":"1","main":"src/my main.js"}"#).unwrap();
        assert!(host_page(&m).contains(r#"src="../src/my%20main.js""#));
    }
}
