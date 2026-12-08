//! The userscripts' folder in the data folder, as the bay command publishes it (packages/desktop/ios/UserScripts.swift,
//! apps/cli scriptsStore.ts): Scripts/extension is one unpacked extension of every installed script, its generation
//! and the folder's own say whether a publication is whole, and .lock keeps the two sides apart. The extension may hold
//! content scripts and nothing else: the manifest is checked key by key, and its files must be plain ones inside it.
//! Reading waits for the lock: off the main thread.

use std::collections::BTreeSet;
use std::fs::{self, File, Metadata, OpenOptions, TryLockError};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};

use super::scripts::{Folder, FolderState};

const MANIFEST_LIMIT: u64 = 1 << 20;
const FILE_LIMIT: u64 = 64 * 1024 * 1024;
const LOCK_ATTEMPTS: usize = 200;
const LOCK_RETRY: Duration = Duration::from_millis(50);
/// Generations past this aren't whole numbers in the bay command's own (JavaScript's) terms.
const MAX_GENERATION: u64 = (1 << 53) - 1;

const TOP_KEYS: [&str; 5] = [
    "manifest_version",
    "name",
    "version",
    "description",
    "content_scripts",
];
const ENTRY_KEYS: [&str; 11] = [
    "matches",
    "exclude_matches",
    "include_globs",
    "exclude_globs",
    "js",
    "css",
    "run_at",
    "all_frames",
    "world",
    "match_about_blank",
    "match_origin_as_fallback",
];
const LIST_KEYS: [&str; 6] = [
    "matches",
    "exclude_matches",
    "include_globs",
    "exclude_globs",
    "js",
    "css",
];
const FLAG_KEYS: [&str; 3] = [
    "all_frames",
    "match_about_blank",
    "match_origin_as_fallback",
];

/// The data folder's Scripts.
#[derive(Clone, Debug)]
pub struct ScriptFolder {
    dir: PathBuf,
}

impl ScriptFolder {
    pub fn new(data: &Path) -> Self {
        Self {
            dir: data.join("Scripts"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    fn extension(&self) -> PathBuf {
        self.dir.join("extension")
    }

    /// The folder as it is now, with the bay command kept from publishing meanwhile; busy when it's publishing.
    pub fn read(&self) -> Folder {
        self.read_waiting(LOCK_ATTEMPTS)
    }

    fn read_waiting(&self, attempts: usize) -> Folder {
        let _ = fs::create_dir_all(&self.dir);
        let busy = Folder {
            state: FolderState::Busy,
            ..Default::default()
        };
        // Held until it goes out of scope.
        let Some(_lock) = self.lock(attempts) else {
            return busy;
        };
        Folder {
            token: self.token(),
            ..self.snapshot()
        }
    }

    fn lock(&self, attempts: usize) -> Option<File> {
        let lock_path = self.dir.join(".lock");
        #[cfg(unix)]
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CREAT | libc::O_NOFOLLOW)
            .mode(0o644)
            .open(&lock_path)
            .ok()?;
        #[cfg(not(unix))]
        let file = {
            if fs::symlink_metadata(&lock_path).is_ok_and(|m| m.file_type().is_symlink()) {
                return None;
            }
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&lock_path)
                .ok()?
        };
        for attempt in 0..attempts {
            match file.try_lock_shared() {
                Ok(()) => return Some(file),
                Err(TryLockError::WouldBlock) if attempt + 1 < attempts => {
                    std::thread::sleep(LOCK_RETRY);
                }
                Err(_) => return None,
            }
        }
        None
    }

    /// Changes with every publication, whatever the generation says.
    fn token(&self) -> String {
        let text = |path: PathBuf| fs::read_to_string(path).unwrap_or_else(|_| "-".to_owned());
        let folder =
            fs::symlink_metadata(&self.dir).map_or_else(|_| "-".to_owned(), |m| metadata_id(&m));
        let extension = self.extension();
        let node =
            fs::symlink_metadata(&extension).map_or_else(|_| "-".to_owned(), |m| metadata_node(&m));
        let generation = text(self.dir.join("generation"));
        let inner = text(extension.join("generation"));
        format!("{folder}|{generation}|{inner}|{node}")
    }

    /// What a change to the folder must change to matter: its generation and extension (not the status the app writes).
    pub fn signature(&self) -> String {
        let generation =
            fs::read_to_string(self.dir.join("generation")).unwrap_or_else(|_| "-".to_owned());
        let extension = fs::symlink_metadata(self.extension())
            .map_or_else(|_| "-".to_owned(), |m| metadata_signature(&m));
        format!("{generation}|{extension}")
    }

    fn snapshot(&self) -> Folder {
        // The path the engine is given has no links in it, above the folder either.
        let parent = self.dir.parent().unwrap_or(&self.dir);
        let parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_owned());
        let path = Some(
            parent
                .join("Scripts/extension")
                .to_string_lossy()
                .into_owned(),
        );
        let written = read_generation(&self.dir.join("generation"));
        let folder = |state, generation| Folder {
            state,
            generation,
            path: path.clone(),
            token: String::new(),
        };
        let invalid =
            |error: &str, generation| folder(FolderState::Invalid(error.to_owned()), generation);

        if !fs::symlink_metadata(&self.dir).is_ok_and(|m| m.is_dir()) {
            return invalid("Scripts isn't a plain folder", written);
        }
        let extension = self.extension();
        let Ok(meta) = fs::symlink_metadata(&extension) else {
            return match written {
                Some(_) => folder(FolderState::Absent, written),
                None => Folder::default(),
            };
        };
        if !meta.is_dir() {
            return invalid("Scripts/extension isn't a plain folder", written);
        }
        // The extension is published first and the folder's generation after it: the extension's may be ahead, never
        // behind.
        let inner = read_generation(&extension.join("generation"));
        let Some(inner) = inner.filter(|inner| Some(*inner) >= written) else {
            return Folder {
                state: FolderState::Pending,
                ..Default::default()
            };
        };
        match validate(&extension) {
            Ok(()) => folder(FolderState::Ready, Some(inner)),
            Err(error) => invalid(&error, Some(inner)),
        }
    }

    /// What the app last told the bay command.
    pub fn read_status(&self) -> Option<String> {
        fs::read_to_string(self.dir.join("status.json")).ok()
    }

    /// Tells the bay command how the scripts went, whole or not at all.
    pub fn write_status(&self, json: &str) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let temp = self
            .dir
            .join(format!(".status.json.{}", std::process::id()));
        let written =
            fs::write(&temp, json).and_then(|()| fs::rename(&temp, self.dir.join("status.json")));
        if written.is_err() {
            let _ = fs::remove_file(&temp);
        }
        written
    }
}

fn metadata_id(m: &Metadata) -> String {
    #[cfg(unix)]
    {
        format!("{}.{}:{}", m.mtime(), m.mtime_nsec(), m.ino())
    }
    #[cfg(not(unix))]
    {
        let modified = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        format!("{modified}:{}", m.len())
    }
}

fn metadata_node(m: &Metadata) -> String {
    #[cfg(unix)]
    {
        m.ino().to_string()
    }
    #[cfg(not(unix))]
    {
        metadata_id(m)
    }
}

fn metadata_signature(m: &Metadata) -> String {
    #[cfg(unix)]
    {
        format!("{}:{}", m.ino(), m.mode())
    }
    #[cfg(not(unix))]
    {
        format!("{}:{}", metadata_id(m), m.is_dir())
    }
}

fn has_extra_links(meta: &Metadata) -> bool {
    #[cfg(unix)]
    {
        meta.nlink() != 1
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

fn read_generation(path: &Path) -> Option<u64> {
    let meta = plain_file(path)?;
    if meta.len() > 64 {
        return None;
    }
    let generation = fs::read_to_string(path).ok()?.trim().parse().ok()?;
    (generation <= MAX_GENERATION).then_some(generation)
}

fn plain_file(path: &Path) -> Option<Metadata> {
    fs::symlink_metadata(path).ok().filter(Metadata::is_file)
}

fn extra<'a>(object: &'a Map<String, Value>, allowed: &[&str]) -> Option<&'a str> {
    let mut extra: Vec<&str> = object
        .keys()
        .map(String::as_str)
        .filter(|k| !allowed.contains(k))
        .collect();
    extra.sort_unstable();
    extra.first().copied()
}

/// Why the extension can't be loaded: anything but content scripts and their own files.
fn validate(extension: &Path) -> Result<(), String> {
    let path = extension.join("manifest.json");
    let meta = plain_file(&path).ok_or("manifest.json is missing or isn't a plain file")?;
    if meta.len() > MANIFEST_LIMIT {
        return Err("manifest.json is too large".to_owned());
    }
    let manifest: Value = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let manifest = manifest
        .as_object()
        .ok_or("manifest.json isn't a JSON object")?;
    if let Some(key) = extra(manifest, &TOP_KEYS) {
        return Err(format!("manifest.json may not contain \"{key}\""));
    }
    if manifest.get("manifest_version").and_then(Value::as_f64) != Some(3.) {
        return Err("manifest_version must be 3".to_owned());
    }
    for key in ["name", "version"] {
        if !manifest.get(key).is_some_and(Value::is_string) {
            return Err(format!("{key} must be a string"));
        }
    }
    if manifest.get("description").is_some_and(|d| !d.is_string()) {
        return Err("description must be a string".to_owned());
    }
    let entries = manifest
        .get("content_scripts")
        .and_then(Value::as_array)
        .ok_or("content_scripts must be a list")?;
    if entries.is_empty() || entries.len() > 256 {
        return Err("content_scripts must have between 1 and 256 entries".to_owned());
    }
    let mut files = BTreeSet::new();
    for (index, entry) in entries.iter().enumerate() {
        check_entry(
            entry,
            &format!("content_scripts[{index}]"),
            extension,
            &mut files,
        )?;
    }
    if files.len() > 512 {
        return Err("content_scripts names too many files".to_owned());
    }
    Ok(())
}

fn check_entry(
    entry: &Value,
    at: &str,
    extension: &Path,
    files: &mut BTreeSet<String>,
) -> Result<(), String> {
    let entry = entry
        .as_object()
        .ok_or_else(|| format!("{at} must be an object"))?;
    if let Some(key) = extra(entry, &ENTRY_KEYS) {
        return Err(format!("{at} may not contain \"{key}\""));
    }
    for key in LIST_KEYS {
        let strings = |v: &Value| v.as_array().is_some_and(|l| l.iter().all(Value::is_string));
        if entry.get(key).is_some_and(|v| !strings(v)) {
            return Err(format!("{at}.{key} must be a list of strings"));
        }
    }
    for key in FLAG_KEYS {
        if entry.get(key).is_some_and(|v| !v.is_boolean()) {
            return Err(format!("{at}.{key} must be true or false"));
        }
    }
    let one_of = |key: &str, values: &[&str]| {
        entry
            .get(key)
            .is_none_or(|v| v.as_str().is_some_and(|v| values.contains(&v)))
    };
    if !one_of(
        "run_at",
        &["document_start", "document_end", "document_idle"],
    ) {
        return Err(format!(
            "{at}.run_at must be document_start, document_end or document_idle"
        ));
    }
    if !one_of("world", &["ISOLATED", "MAIN"]) {
        return Err(format!("{at}.world must be ISOLATED or MAIN"));
    }
    for key in ["js", "css"] {
        let list = entry.get(key).and_then(Value::as_array);
        let list: Vec<&str> = list
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if list.len() > 256 {
            return Err(format!("{at}.{key} lists too many files"));
        }
        for file in list {
            files.insert(file.to_owned());
            check_file(file, extension, &format!("{at}.{key}"))?;
        }
    }
    Ok(())
}

/// A file the manifest names: a plain one inside the extension, reached through plain folders, its only link.
fn check_file(relative: &str, root: &Path, at: &str) -> Result<(), String> {
    let parts: Vec<&str> = relative.split('/').collect();
    if relative.contains(['\0', '\\']) || parts.iter().any(|p| ["", ".", ".."].contains(p)) {
        return Err(format!(
            "{at}: \"{relative}\" must be a plain relative path inside the extension"
        ));
    }
    let mut path = root.to_owned();
    for (index, part) in parts.iter().enumerate() {
        path.push(part);
        let meta =
            fs::symlink_metadata(&path).map_err(|_| format!("{at}: \"{relative}\" is missing"))?;
        let last = index + 1 == parts.len();
        if !(if last { meta.is_file() } else { meta.is_dir() }) {
            return Err(format!(
                "{at}: \"{relative}\" must be a plain file, not a link"
            ));
        }
        if last && (has_extra_links(&meta) || meta.len() > FILE_LIMIT) {
            return Err(format!(
                "{at}: \"{relative}\" must have no hard links and be at most 64 MiB"
            ));
        }
    }
    Ok(())
}

// packages/desktop/tests/user-scripts.swift and webui/user_scripts_unittest.cc.
#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    use serde_json::json;

    use super::*;

    struct Fixture {
        #[cfg_attr(not(unix), allow(dead_code))]
        data: tempfile::TempDir,
        scripts: ScriptFolder,
    }

    impl Fixture {
        fn new() -> Self {
            let data = tempfile::tempdir().unwrap();
            let scripts = ScriptFolder::new(data.path());
            Self { data, scripts }
        }

        fn publish(&self, manifest: Value) {
            let _ = fs::remove_dir_all(&self.scripts.dir);
            let extension = self.scripts.extension();
            fs::create_dir_all(extension.join("js")).unwrap();
            fs::write(self.scripts.dir.join("generation"), "1\n").unwrap();
            fs::write(extension.join("generation"), "1\n").unwrap();
            fs::write(extension.join("js/a.js"), "console.log('hello');").unwrap();
            fs::write(extension.join("manifest.json"), manifest.to_string()).unwrap();
        }

        fn state(&self) -> FolderState {
            self.scripts.read_waiting(1).state
        }

        fn refused(&self, manifest: Value) -> String {
            self.publish(manifest);
            match self.state() {
                FolderState::Invalid(error) => error,
                other => panic!("{other:?}"),
            }
        }
    }

    fn manifest() -> Value {
        json!({
            "manifest_version": 3, "name": "Bay Scripts", "version": "1.0.1",
            "content_scripts": [{ "matches": ["https://example.com/*"], "js": ["js/a.js"], "run_at": "document_end",
                "world": "MAIN", "all_frames": true }],
        })
    }

    #[test]
    fn a_publication_is_ready_whole_pending_until_then_and_absent_once_removed() {
        let f = Fixture::new();
        assert_eq!(f.state(), FolderState::Empty);
        f.publish(manifest());
        let ready = f.scripts.read();
        assert_eq!(ready.state, FolderState::Ready);
        assert_eq!(ready.generation, Some(1));
        assert!(!ready.token.is_empty());
        assert_eq!(f.scripts.read().token, ready.token);
        let real = fs::canonicalize(f.scripts.extension()).unwrap();
        assert_eq!(ready.path.as_deref(), real.to_str());

        fs::write(f.scripts.dir.join("generation"), "2\n").unwrap();
        assert_eq!(f.state(), FolderState::Pending);
        assert_ne!(f.scripts.read().token, ready.token);
        fs::write(
            f.scripts.extension().join("generation"),
            "9007199254740992\n",
        )
        .unwrap();
        assert_eq!(f.state(), FolderState::Pending, "not a generation");
        fs::write(f.scripts.extension().join("generation"), "3\n").unwrap();
        assert_eq!(
            f.state(),
            FolderState::Ready,
            "published, its own to follow"
        );
        fs::remove_dir_all(f.scripts.extension()).unwrap();
        assert_eq!(f.state(), FolderState::Absent);
        #[cfg(unix)]
        {
            symlink(f.data.path(), f.scripts.extension()).unwrap();
            assert!(matches!(f.state(), FolderState::Invalid(_)));
        }
    }

    #[test]
    fn a_manifest_with_more_than_content_scripts_is_refused() {
        let f = Fixture::new();
        let with = |change: &dyn Fn(&mut Value)| {
            let mut m = manifest();
            change(&mut m);
            f.refused(m)
        };
        for key in ["permissions", "host_permissions", "background", "key"] {
            let said = with(&|m| m[key] = json!(["cookies"]));
            assert_eq!(said, format!("manifest.json may not contain \"{key}\""));
        }
        assert_eq!(
            with(&|m| m["manifest_version"] = json!(true)),
            "manifest_version must be 3"
        );
        assert_eq!(
            with(&|m| m["content_scripts"] = json!([])),
            "content_scripts must have between 1 and 256 entries"
        );
        assert_eq!(
            with(&|m| m["content_scripts"][0]["all_frames"] = json!(1)),
            "content_scripts[0].all_frames must be true or false"
        );
        assert_eq!(
            with(&|m| m["content_scripts"][0]["world"] = json!("USER_SCRIPT")),
            "content_scripts[0].world must be ISOLATED or MAIN"
        );
        assert_eq!(
            with(&|m| m["content_scripts"][0]["matches"] = json!("<all_urls>")),
            "content_scripts[0].matches must be a list of strings"
        );
        assert_eq!(
            with(&|m| m["content_scripts"][0]["run_at"] = json!("now")),
            "content_scripts[0].run_at must be document_start, document_end or document_idle"
        );
        for file in [
            "",
            "/etc/passwd",
            "js/../../x.js",
            "./js/a.js",
            "js\\a.js",
            "js//a.js",
        ] {
            let said = with(&|m| m["content_scripts"][0]["js"] = json!([file]));
            assert!(said.contains("must be a plain relative path"), "{said}");
        }
        let said = with(&|m| m["content_scripts"][0]["css"] = json!(["css/a.css"]));
        assert_eq!(said, "content_scripts[0].css: \"css/a.css\" is missing");
    }

    #[cfg(unix)]
    #[test]
    fn linked_folders_and_sources_are_refused() {
        let f = Fixture::new();
        f.publish(manifest());
        let outside = f.data.path().join("outside.js");
        fs::write(&outside, "private").unwrap();
        let source = f.scripts.extension().join("js/a.js");
        fs::remove_file(&source).unwrap();
        symlink(&outside, &source).unwrap();
        assert!(matches!(f.state(), FolderState::Invalid(e) if e.contains("not a link")));
        fs::remove_file(&source).unwrap();
        fs::hard_link(&outside, &source).unwrap();
        assert!(matches!(f.state(), FolderState::Invalid(e) if e.contains("no hard links")));
        fs::remove_dir_all(f.scripts.extension().join("js")).unwrap();
        let elsewhere = f.data.path().join("js");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("a.js"), "private").unwrap();
        symlink(&elsewhere, f.scripts.extension().join("js")).unwrap();
        assert!(matches!(f.state(), FolderState::Invalid(e) if e.contains("not a link")));
    }

    #[test]
    fn the_bay_commands_lock_keeps_it_from_being_read_half_published() {
        let f = Fixture::new();
        f.publish(manifest());
        let writer = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(f.scripts.dir.join(".lock"))
            .unwrap();
        writer.lock().unwrap();
        assert_eq!(f.state(), FolderState::Busy);
        drop(writer);
        // Waited for: a process another test is starting may still share the lock for a moment.
        assert_eq!(f.scripts.read().state, FolderState::Ready);
        // A lock that's a link is never followed.
        #[cfg(unix)]
        {
            fs::remove_file(f.scripts.dir.join(".lock")).unwrap();
            symlink(f.data.path().join("made"), f.scripts.dir.join(".lock")).unwrap();
            assert_eq!(f.state(), FolderState::Busy);
            assert!(!f.data.path().join("made").exists());
        }
    }

    #[test]
    fn the_status_is_written_whole_and_isnt_a_change_of_the_scripts() {
        let f = Fixture::new();
        f.publish(manifest());
        assert_eq!(f.scripts.read_status(), None);
        let signature = f.scripts.signature();
        f.scripts.write_status(r#"{"generation":1}"#).unwrap();
        assert_eq!(
            f.scripts.read_status().as_deref(),
            Some(r#"{"generation":1}"#)
        );
        assert_eq!(f.scripts.signature(), signature);
        assert_eq!(f.state(), FolderState::Ready);
        assert!(
            fs::read_dir(&f.scripts.dir)
                .unwrap()
                .flatten()
                .all(|e| !e.file_name().to_string_lossy().starts_with(".status"))
        );
        fs::write(f.scripts.dir.join("generation"), "2\n").unwrap();
        assert_ne!(f.scripts.signature(), signature);
    }
}
