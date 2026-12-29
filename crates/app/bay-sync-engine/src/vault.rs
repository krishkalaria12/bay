//! A chain in its folder (SyncVault.swift): `<chain>/<scope>/<file>.nns`, every name a tag, every file sealed and put in
//! place whole. On macOS reads and writes are coordinated, so iCloud Drive sees whole files and downloads what it has
//! only listed.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use bay_core::sync::transport::{Listing, Transport, TransportError};
use bay_sync::SyncKeys;
use bay_sync::is_tag;

use crate::engine::Journal;

const SUFFIX: &str = ".nns";
/// A file iCloud Drive has only listed, before macOS 14 made them look like any other.
const PLACEHOLDER: &str = ".nns.icloud";

pub struct Vault {
    folder: PathBuf,
    keys: Arc<SyncKeys>,
    pub(crate) journal: Option<Arc<Journal>>,
}

impl Vault {
    pub fn new(folder: impl Into<PathBuf>, keys: Arc<SyncKeys>) -> Self {
        Self {
            folder: folder.into(),
            keys,
            journal: None,
        }
    }

    fn chain(&self) -> PathBuf {
        self.folder.join(&self.keys.chain_tag)
    }

    fn scope(&self, scope: &str) -> PathBuf {
        self.chain().join(self.keys.scope_tag(scope))
    }

    /// Whether the folder holds the chain. Only a folder that says the chain isn't there answers `false`; one that
    /// won't let its contents be seen is an error, and nothing is known about the chain.
    pub fn chain_exists(&self) -> io::Result<bool> {
        match fs::metadata(self.chain()) {
            Ok(meta) if meta.is_dir() => Ok(true),
            Ok(_) => Err(io::Error::other("The sync chain is not a directory.")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub fn create_chain(&self) -> io::Result<()> {
        fs::create_dir_all(self.chain())
    }

    pub fn delete_chain(&self) -> io::Result<()> {
        if !self.chain_exists()? {
            return Ok(());
        }
        files::deleting(&self.chain(), |path| fs::remove_dir_all(path))
    }

    pub fn write(&self, scope: &str, payload: &str) -> io::Result<String> {
        let id = if let Some(journal) = &self.journal
            && let Some(id) = journal.log_id(scope, payload)?
        {
            if !is_tag(&id) {
                return Err(io::Error::other("Invalid sync journal file name"));
            }
            // The relay may have timed out after the coordinated rename. Reuse the local
            // copy without another cloud write, but never trust a file by name alone.
            let path = self.scope(scope).join(format!("{id}{SUFFIX}"));
            if path.symlink_metadata().is_ok_and(|meta| meta.is_file())
                && !files::needs_download(&path)
                && let Ok(sealed) = files::read(&path)
                && let Ok(plain) = self.keys.open(&sealed, &self.keys.scope_tag(scope), &id)
                && plain == payload.as_bytes()
            {
                return Ok(id);
            }
            id
        } else {
            SyncKeys::new_file_id()
        };
        self.write_as(scope, &id, payload)?;
        Ok(id)
    }

    /// A file under a name it already has: one the relay holds, mirrored into the folder.
    pub fn write_as(&self, scope: &str, id: &str, payload: &str) -> io::Result<()> {
        if !is_tag(id) {
            return Err(io::Error::other("Not a sync file’s name."));
        }
        let sealed = self
            .keys
            .seal(payload.as_bytes(), &self.keys.scope_tag(scope), id);
        let directory = self.scope(scope);
        fs::create_dir_all(&directory)?;
        // Staged, then moved over: a sync client never sees part of a file.
        let staging = files::staging(&directory)?;
        let temporary = staging.path().join(id);
        fs::write(&temporary, sealed)?;
        files::replacing(&directory.join(format!("{id}{SUFFIX}")), |path| {
            fs::rename(&temporary, path)
        })
    }

    pub fn remove(&self, scope: &str, ids: &[String]) -> io::Result<()> {
        let directory = self.scope(scope);
        for id in ids.iter().filter(|id| is_tag(id)) {
            // One already gone is as good as removed.
            let removed = files::deleting(&directory.join(format!("{id}{SUFFIX}")), |path| {
                fs::remove_file(path)
            });
            for result in [
                removed,
                fs::remove_file(directory.join(format!(".{id}{PLACEHOLDER}"))),
            ] {
                if let Err(error) = result
                    && error.kind() != io::ErrorKind::NotFound
                {
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    pub fn read(&self, scope: &str, known: &[String]) -> io::Result<Listing> {
        let mut listing = Listing::default();
        let directory = self.scope(scope);
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // An absent scope in an accessible chain is empty. A missing drive/chain is not a deletion.
                if !fs::metadata(self.chain())?.is_dir() {
                    return Err(io::Error::other("The sync chain is not a directory."));
                }
                return Ok(listing);
            }
            Err(error) => return Err(error),
        };
        let mut names = Vec::new();
        for entry in entries {
            if let Ok(name) = entry?.file_name().into_string() {
                names.push(name);
            }
        }
        names.sort();
        let known: HashSet<&str> = known.iter().map(String::as_str).collect();
        let mut seen_present: HashSet<&str> = HashSet::with_capacity(names.len());
        let scope_tag = self.keys.scope_tag(scope);
        for name in &names {
            let placeholder = name
                .strip_prefix('.')
                .and_then(|name| name.strip_suffix(PLACEHOLDER));
            let Some(id) = placeholder
                .or_else(|| name.strip_suffix(SUFFIX))
                .filter(|id| is_tag(id))
            else {
                continue;
            };
            let file = format!("{id}{SUFFIX}");
            let path = directory.join(&file);
            if placeholder.is_some() {
                // The file itself is here too, and answers for both.
                if names.binary_search(&file).is_ok()
                    && path.symlink_metadata().is_ok_and(|m| m.is_file())
                {
                    continue;
                }
                if seen_present.insert(id) {
                    listing.present.push(id.to_owned());
                    if !known.contains(id) {
                        files::download(&path);
                        listing.pending.push(id.to_owned());
                    }
                }
                continue;
            }
            // Only a file of the folder's own, never a link to one somewhere else.
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() => meta,
                Ok(_) => continue,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if seen_present.insert(id) {
                listing.present.push(id.to_owned());
            }
            if known.contains(id) {
                continue;
            }
            if files::needs_download(&path) {
                files::download(&path);
                listing.pending.push(id.to_owned());
                continue;
            }
            // One that can't be read now says nothing about what's in it: it waits, as one still downloading does.
            let data = match files::read(&path) {
                Ok(data) => data,
                Err(error) => {
                    eprintln!("[sync] a sync file couldn't be read: {error}");
                    listing.pending.push(id.to_owned());
                    continue;
                }
            };
            match self.keys.open(&data, &scope_tag, id).ok() {
                Some(plain) => listing
                    .files
                    .push((id.to_owned(), String::from_utf8_lossy(&plain).into_owned())),
                None => {
                    let age = meta
                        .modified()
                        .ok()
                        .and_then(|at| SystemTime::now().duration_since(at).ok())
                        .map_or(0, |age| age.as_millis() as i64);
                    listing.damaged.push((id.to_owned(), age));
                }
            }
        }
        Ok(listing)
    }
}

/// The chain's folder as the merge reads and writes it.
pub struct FolderTransport(pub Vault);

fn folder_error(error: io::Error) -> TransportError {
    TransportError::Folder(error.to_string())
}

impl FolderTransport {
    pub fn write_as(&self, scope: &str, id: &str, payload: &str) -> Result<(), TransportError> {
        self.0.write_as(scope, id, payload).map_err(folder_error)
    }
}

#[async_trait::async_trait]
impl Transport for FolderTransport {
    async fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        self.0.write(scope, payload).map_err(folder_error)
    }

    async fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        self.0.read(scope, known).map_err(folder_error)
    }

    async fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        self.0.remove(scope, ids).map_err(folder_error)
    }
}

/// Files as macOS's sync clients want them touched (NSFileCoordinator, iCloud Drive's downloads).
#[cfg(target_os = "macos")]
mod files {
    use std::cell::RefCell;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2::AnyThread;
    use objc2::rc::Retained;
    use objc2_foundation::{
        NSError, NSFileCoordinator, NSFileCoordinatorReadingOptions,
        NSFileCoordinatorWritingOptions, NSFileManager, NSNumber, NSSearchPathDirectory,
        NSSearchPathDomainMask, NSString, NSURL, NSURLIsUbiquitousItemKey,
        NSURLUbiquitousItemDownloadingStatusCurrent, NSURLUbiquitousItemDownloadingStatusKey,
    };

    fn url(path: &Path) -> Retained<NSURL> {
        NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
    }

    fn path_of(url: &NSURL) -> Option<PathBuf> {
        url.path().map(|path| PathBuf::from(path.to_string()))
    }

    fn error_of(error: &NSError) -> io::Error {
        io::Error::other(error.localizedDescription().to_string())
    }

    /// Runs `body` once coordinated, with the place it's given; a coordination that never ran is its error.
    fn coordinated<T>(
        path: &Path,
        body: impl FnOnce(&Path) -> io::Result<T>,
        ask: impl FnOnce(
            &NSFileCoordinator,
            &NSURL,
            &mut Option<Retained<NSError>>,
            &block2::DynBlock<dyn Fn(NonNull<NSURL>)>,
        ),
    ) -> io::Result<T> {
        let body = RefCell::new(Some(body));
        let result = RefCell::new(None);
        let run = |given: NonNull<NSURL>| {
            if let Some(body) = body.borrow_mut().take() {
                // SAFETY: the coordinator's URL is valid for the block's call.
                let place = path_of(unsafe { given.as_ref() });
                *result.borrow_mut() = Some(body(place.as_deref().unwrap_or(path)));
            }
        };
        let mut error = None;
        // SAFETY: the coordinator calls the block before it returns, so what it borrows outlives it.
        let block = unsafe {
            std::mem::transmute::<
                RcBlock<dyn Fn(NonNull<NSURL>) + '_>,
                RcBlock<dyn Fn(NonNull<NSURL>) + 'static>,
            >(RcBlock::new(run))
        };
        let coordinator =
            NSFileCoordinator::initWithFilePresenter(NSFileCoordinator::alloc(), None);
        ask(&coordinator, &url(path), &mut error, &block);
        drop(block);
        match (result.into_inner(), error) {
            (Some(done), _) => done,
            (None, Some(error)) => Err(error_of(&error)),
            (None, None) => Err(io::Error::other("The file couldn’t be coordinated.")),
        }
    }

    pub fn replacing(path: &Path, body: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
        writing(path, NSFileCoordinatorWritingOptions::ForReplacing, body)
    }

    pub fn deleting(path: &Path, body: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
        writing(path, NSFileCoordinatorWritingOptions::ForDeleting, body)
    }

    fn writing(
        path: &Path,
        options: NSFileCoordinatorWritingOptions,
        body: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        coordinated(path, body, |coordinator, url, error, block| {
            coordinator.coordinateWritingItemAtURL_options_error_byAccessor(
                url,
                options,
                Some(error),
                block,
            )
        })
    }

    pub fn read(path: &Path) -> io::Result<Vec<u8>> {
        coordinated(
            path,
            |path| std::fs::read(path),
            |coordinator, url, error, block| {
                coordinator.coordinateReadingItemAtURL_options_error_byAccessor(
                    url,
                    NSFileCoordinatorReadingOptions::WithoutChanges,
                    Some(error),
                    block,
                )
            },
        )
    }

    /// Whether iCloud Drive has the file only in the cloud, or a newer one there.
    pub fn needs_download(path: &Path) -> bool {
        let url = url(path);
        let mut value = None;
        // SAFETY: Foundation's keys live for the process; each names a value of the type it's read as.
        unsafe {
            let ubiquitous = url
                .getResourceValue_forKey_error(&mut value, NSURLIsUbiquitousItemKey)
                .is_ok()
                && value
                    .take()
                    .and_then(|v| v.downcast::<NSNumber>().ok())
                    .is_some_and(|v| v.boolValue());
            ubiquitous
                && url
                    .getResourceValue_forKey_error(
                        &mut value,
                        NSURLUbiquitousItemDownloadingStatusKey,
                    )
                    .is_ok()
                && value
                    .take()
                    .and_then(|v| v.downcast::<NSString>().ok())
                    .is_some_and(|v| {
                        !v.isEqualToString(NSURLUbiquitousItemDownloadingStatusCurrent)
                    })
        }
    }

    pub fn download(path: &Path) {
        let _ =
            NSFileManager::defaultManager().startDownloadingUbiquitousItemAtURL_error(&url(path));
    }

    /// A folder on the destination's volume to write a file in before it's moved there.
    pub struct Staging(PathBuf);

    impl Staging {
        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Staging {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn staging(near: &Path) -> io::Result<Staging> {
        NSFileManager::defaultManager()
            .URLForDirectory_inDomain_appropriateForURL_create_error(
                NSSearchPathDirectory::ItemReplacementDirectory,
                NSSearchPathDomainMask::UserDomainMask,
                Some(&url(near)),
                true,
            )
            .map_err(|error| error_of(&error))
            .and_then(|url| path_of(&url).ok_or_else(|| io::Error::other("No folder to stage in.")))
            .map(Staging)
    }
}

#[cfg(not(target_os = "macos"))]
mod files {
    use std::io;
    use std::path::Path;

    pub fn replacing(path: &Path, body: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
        body(path)
    }

    pub fn deleting(path: &Path, body: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
        body(path)
    }

    pub fn read(path: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    pub fn needs_download(_: &Path) -> bool {
        false
    }

    pub fn download(_: &Path) {}

    pub fn staging(near: &Path) -> io::Result<tempfile::TempDir> {
        tempfile::Builder::new()
            .prefix(".staging-")
            .tempdir_in(near)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault(folder: &std::path::Path, key: u8) -> Vault {
        Vault::new(folder, Arc::new(SyncKeys::new([key; 32])))
    }

    #[test]
    fn files_are_sealed_under_the_chains_names_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let vault = vault(dir.path(), 1);
        assert!(!vault.chain_exists().unwrap());
        vault.create_chain().unwrap();
        assert!(vault.chain_exists().unwrap());
        // Long enough that a random nonce never holds it by chance.
        let text = "the first file's own words";
        let first = vault.write("app", text).unwrap();
        let second = vault.write("app", "two").unwrap();
        let file = vault.scope("app").join(format!("{first}.nns"));
        let sealed = fs::read(&file).unwrap();
        assert!(!sealed.windows(text.len()).any(|w| w == text.as_bytes()));
        assert_eq!(
            fs::read_dir(vault.scope("app")).unwrap().count(),
            2,
            "nothing staged is left"
        );

        let listing = vault.read("app", std::slice::from_ref(&first)).unwrap();
        assert_eq!(listing.files, vec![(second.clone(), "two".to_owned())]);
        assert_eq!(listing.present.len(), 2);
        assert!(vault.read("p:x", &[]).unwrap().present.is_empty());

        vault.remove("app", std::slice::from_ref(&first)).unwrap();
        assert_eq!(vault.read("app", &[]).unwrap().present, vec![second]);
        vault.delete_chain().unwrap();
        assert!(!vault.chain_exists().unwrap());
        vault.delete_chain().unwrap();
    }

    #[test]
    fn what_isnt_a_whole_file_of_the_chains_is_damaged_or_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let ours = vault(dir.path(), 1);
        let id = ours.write("app", "ours").unwrap();
        let scope = ours.scope("app");
        let moved = SyncKeys::new_file_id();
        fs::copy(
            scope.join(format!("{id}.nns")),
            scope.join(format!("{moved}.nns")),
        )
        .unwrap();
        fs::write(scope.join("notes.txt"), "x").unwrap();
        fs::write(scope.join("short.nns"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            scope.join(format!("{id}.nns")),
            scope.join(format!("{}.nns", SyncKeys::new_file_id())),
        )
        .unwrap();
        let listing = ours.read("app", &[]).unwrap();
        assert_eq!(listing.files, vec![(id.clone(), "ours".to_owned())]);
        assert_eq!(listing.damaged.len(), 1);
        assert_eq!(listing.damaged[0].0, moved);
        assert_eq!(listing.present.len(), 2);
        assert!(ours.write_as("app", "../out", "x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cant_be_read_waits_and_is_never_called_damaged() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let vault = vault(dir.path(), 1);
        let id = vault.write("app", "whole").unwrap();
        let file = vault.scope("app").join(format!("{id}.nns"));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        let listing = vault.read("app", &[]).unwrap();
        assert!(listing.damaged.is_empty() && listing.files.is_empty());
        assert_eq!(listing.pending, vec![id.clone()]);
        assert_eq!(listing.present, vec![id.clone()]);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let listing = vault.read("app", &[]).unwrap();
        assert_eq!(listing.files, vec![(id, "whole".to_owned())]);
    }

    #[test]
    fn a_file_icloud_drive_only_listed_is_pending() {
        let dir = tempfile::tempdir().unwrap();
        let vault = vault(dir.path(), 1);
        vault.create_chain().unwrap();
        let scope = vault.scope("app");
        fs::create_dir_all(&scope).unwrap();
        let id = SyncKeys::new_file_id();
        fs::write(scope.join(format!(".{id}.nns.icloud")), "").unwrap();
        let listing = vault.read("app", &[]).unwrap();
        assert_eq!(
            (listing.pending, listing.present),
            (vec![id.clone()], vec![id])
        );
    }

    #[test]
    fn read_deduplicates_placeholder_and_regular_file_without_quadratic_scans() {
        let dir = tempfile::tempdir().unwrap();
        let vault = vault(dir.path(), 2);
        let id = vault.write("app", "both-exist").unwrap();
        let scope = vault.scope("app");
        fs::write(scope.join(format!(".{id}.nns.icloud")), "").unwrap();
        let listing = vault.read("app", &[]).unwrap();
        assert_eq!(listing.present, vec![id.clone()]);
        assert_eq!(listing.files, vec![(id, "both-exist".to_owned())]);
        assert_eq!(listing.pending, Vec::<String>::new());
    }
}
