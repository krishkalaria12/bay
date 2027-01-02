//! Another browser's extensions, for importing: a Chromium profile's (from the Chrome Web Store, or unpacked) and a
//! Firefox profile's add-ons, and each prepared as a copy Bay's profile owns, so a browser upgrade or a removed profile
//! never breaks an import. A Firefox add-on is converted into a Chromium extension, only when static checks find
//! nothing Chromium does differently (FirefoxAdapter); a few have the publisher's own Chromium build instead.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use base64::Engine;
use regex::{Regex, RegexSet};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::failure::{Failure, Result};

const STORE: &str = "https://chromewebstore.google.com/detail/";

/// A profile's extensions as the import window lists them: `[{id, name, webStoreUrl?, path?, enabled, pinned, source,
/// compatibility?, destinationId?, updateMode?, warnings}]`, by name.
pub fn list(profile: &Path, firefox: bool) -> Vec<Value> {
    let mut out = if firefox {
        firefox_list(profile)
    } else {
        chromium_list(profile)
    };
    out.sort_by(|a, b| {
        let name = |v: &Value| v["name"].as_str().unwrap_or_default().to_lowercase();
        name(a)
            .cmp(&name(b))
            .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
    });
    out
}

/// Extension `id` copied from `profile` into a new folder in `directory`, as Chromium loads an unpacked extension.
pub fn prepare(profile: &Path, firefox: bool, id: &str, directory: &Path) -> Result<PathBuf> {
    if firefox {
        firefox_prepare(profile, id, directory)
    } else {
        chromium_prepare(profile, id, directory)
    }
}

/// Chromium's extension id: 32 letters a to p.
pub fn is_extension_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// The extension id a key gives: its SHA-256's first 16 bytes, each nibble a letter a to p.
fn key_id(key: &[u8]) -> String {
    Sha256::digest(key)[..16]
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 15])
        .map(|nibble| (b'a' + nibble) as char)
        .collect()
}

fn read_json(path: &Path) -> Option<Map<String, Value>> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice(&bytes).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn unavailable(message: &str) -> Failure {
    Failure::new("unreadable", message)
}

/// The path with `.` and `..` resolved, without touching the disk.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if out.parent().is_some() {
                    out.pop();
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// The path with its links resolved, or as written when it doesn't exist.
fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| lexical(path))
}

fn within(path: &Path, parent: &Path) -> bool {
    lexical(path).starts_with(lexical(parent))
}

fn strictly_within(path: &Path, parent: &Path) -> bool {
    within(path, parent) && lexical(path) != lexical(parent)
}

fn is_link(path: &Path) -> Result<bool> {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .map_err(|_| unavailable(CHROMIUM_UNAVAILABLE))
}

/// A folder named for this copy alone.
fn fresh(directory: &Path) -> PathBuf {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system's random source");
    directory.join(hex::encode_upper(bytes))
}

// MARK: Chromium

const CHROMIUM_UNAVAILABLE: &str = "The source extension files are unavailable.";
const INVALID_MANIFEST: &str = "The source extension has an invalid or unsupported manifest.";
const INVALID_IDENTITY: &str = "The source extension identity couldn’t be preserved. Add this extension from the Chrome Web Store instead.";
const UNSAFE_PATH: &str = "The source extension contains an unsafe path or symbolic link.";

/// Preferences' and Secure Preferences' extension settings, merged, and the pinned ids.
fn preferences(profile: &Path) -> (Map<String, Value>, HashSet<String>) {
    let mut settings = Map::new();
    let mut pinned = HashSet::new();
    for file in ["Preferences", "Secure Preferences"] {
        let Some(mut root) = read_json(&profile.join(file)) else {
            continue;
        };
        let Some(Value::Object(mut extensions)) = root.remove("extensions") else {
            continue;
        };
        if let Some(Value::Array(ids)) = extensions.get("pinned_extensions") {
            pinned.extend(ids.iter().filter_map(Value::as_str).map(String::from));
        }
        let Some(Value::Object(more)) = extensions.remove("settings") else {
            continue;
        };
        for (id, new) in more {
            match (settings.get_mut(&id), new) {
                (Some(Value::Object(old)), Value::Object(new)) => old.extend(new),
                (_, new) => {
                    settings.insert(id, new);
                }
            }
        }
    }
    (settings, pinned)
}

fn location(entry: &Value) -> i64 {
    entry["location"].as_i64().unwrap_or(1)
}

fn chromium_list(profile: &Path) -> Vec<Value> {
    let (settings, pinned) = preferences(profile);
    settings
        .iter()
        .filter(|(id, entry)| {
            is_extension_id(id) && entry.is_object() && matches!(location(entry), 1 | 4)
        })
        .filter_map(|(id, entry)| {
            let folder = extension_directory(id, entry, profile);
            let manifest = folder
                .as_ref()
                .and_then(|f| read_json(&f.join("manifest.json")))
                .or_else(|| entry["manifest"].as_object().cloned())?;
            if manifest.contains_key("theme") || manifest.contains_key("app") {
                return None;
            }
            let mut out = json!({
                "id": id,
                "name": name(&manifest, folder.as_deref()).unwrap_or_else(|| id.clone()),
                "enabled": enabled(entry),
                "pinned": pinned.contains(id),
                "source": "chromium",
                "warnings": [],
            });
            if entry["from_webstore"] == true {
                out["webStoreUrl"] = json!(format!("{STORE}{id}"));
            }
            if let Some(folder) = folder {
                out["path"] = json!(folder.to_string_lossy());
            }
            Some(out)
        })
        .collect()
}

/// Where an extension's files are: inside the profile's Extensions folder for one it installed, anywhere for an
/// unpacked one (location 4).
fn extension_directory(id: &str, entry: &Value, profile: &Path) -> Option<PathBuf> {
    let root = lexical(&profile.join("Extensions"));
    let id_root = root.join(id);
    let unpacked = location(entry) == 4;
    if !unpacked && !within(&real(&root), &real(profile)) {
        return None;
    }
    if let Some(path) = entry["path"].as_str().filter(|p| !p.is_empty()) {
        let absolute = Path::new(path).is_absolute();
        if unpacked && !absolute {
            return None;
        }
        let folder = lexical(&if absolute {
            PathBuf::from(path)
        } else {
            root.join(path)
        });
        if !unpacked
            && !(within(&folder, &id_root)
                && within(&real(&folder), &real(&id_root))
                && within(&real(&folder), &real(&root)))
        {
            return None;
        }
        return folder.is_dir().then_some(folder);
    }
    if unpacked {
        return None;
    }
    let version = entry["manifest"]["version"].as_str();
    let real_root = real(&root);
    let mut folders: Vec<PathBuf> = std::fs::read_dir(&id_root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|f| {
            within(&real(f), &real_root)
                && f.is_dir()
                && read_json(&f.join("manifest.json")).is_some()
        })
        .collect();
    let file_name = |f: &PathBuf| {
        f.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    folders.sort_by(|a, b| {
        let current =
            |f: &PathBuf| version.is_some_and(|v| file_name(f).split('_').next() == Some(v));
        current(b)
            .cmp(&current(a))
            .then_with(|| natural(&file_name(b), &file_name(a)))
    });
    folders.into_iter().next()
}

/// Compares as Finder does: runs of digits by their value.
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let number = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().filter(|c| c.is_ascii_digit()) {
                        digits.push(*c);
                        it.next();
                    }
                    digits.trim_start_matches('0').to_owned()
                };
                let (x, y) = (number(&mut a), number(&mut b));
                let order = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

fn enabled(entry: &Value) -> bool {
    if entry["state"].as_i64().is_some_and(|state| state != 1) {
        return false;
    }
    match &entry["disable_reasons"] {
        Value::Number(n) => n.as_i64() == Some(0),
        Value::Array(reasons) => reasons.is_empty(),
        _ => true,
    }
}

/// The manifest's name, a `__MSG_key__` one from its default locale's messages.
fn name(manifest: &Map<String, Value>, directory: Option<&Path>) -> Option<String> {
    let raw = manifest.get("name")?.as_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    let Some(key) = raw
        .strip_prefix("__MSG_")
        .and_then(|k| k.strip_suffix("__"))
    else {
        return Some(raw.to_owned());
    };
    let key = key.to_lowercase();
    let locale = manifest
        .get("default_locale")?
        .as_str()
        .filter(|l| !l.is_empty() && !l.contains(['/', '\\']) && *l != "." && *l != "..")?;
    let directory = directory?;
    let file = directory
        .join("_locales")
        .join(locale)
        .join("messages.json");
    if !within(&real(&file), &real(directory)) {
        return None;
    }
    read_json(&file)?
        .iter()
        .find(|(k, _)| k.to_lowercase() == key)?
        .1["message"]
        .as_str()
        .filter(|m| !m.is_empty())
        .map(String::from)
}

fn chromium_prepare(profile: &Path, id: &str, directory: &Path) -> Result<PathBuf> {
    let selected = chromium_list(profile)
        .into_iter()
        .find(|e| e["id"] == id)
        .filter(|e| e["path"].is_string())
        .ok_or_else(|| unavailable(CHROMIUM_UNAVAILABLE))?;
    let source = PathBuf::from(selected["path"].as_str().unwrap_or_default());
    let (settings, _) = preferences(profile);
    let entry = settings.get(id).cloned().unwrap_or(Value::Null);
    reject_links(&source, (location(&entry) != 4).then_some(profile))?;
    let invalid = || unavailable(INVALID_MANIFEST);
    let mut manifest = read_json(&source.join("manifest.json")).ok_or_else(invalid)?;
    let text = |key: &str| {
        manifest
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|t| !t.is_empty())
    };
    if !text("name")
        || !text("version")
        || !matches!(
            manifest.get("manifest_version").and_then(Value::as_i64),
            Some(2 | 3)
        )
        || manifest.contains_key("theme")
        || manifest.contains_key("app")
    {
        return Err(invalid());
    }
    if !manifest.contains_key("key")
        && let Some(key) = entry["manifest"]["key"].as_str()
    {
        manifest.insert("key".into(), json!(key));
    }
    let identity = || unavailable(INVALID_IDENTITY);
    match manifest.get("key") {
        Some(Value::String(encoded)) => {
            let key = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .ok()
                .filter(|k| !k.is_empty())
                .ok_or_else(identity)?;
            if key_id(&key) != id {
                return Err(identity());
            }
        }
        Some(_) => return Err(identity()),
        None if selected["webStoreUrl"].is_string() => return Err(identity()),
        None => {}
    }
    let destination = fresh(directory);
    // A destination inside the source would make copying it recursive.
    if within(&real(&destination), &real(&source)) {
        return Err(unavailable(UNSAFE_PATH));
    }
    std::fs::create_dir_all(directory).map_err(|e| unavailable(&e.to_string()))?;
    let copied = (|| {
        copy_dir(&source, &destination)?;
        let metadata = destination.join("_metadata");
        if metadata.exists() {
            std::fs::remove_dir_all(&metadata)?;
        }
        std::fs::write(
            destination.join("manifest.json"),
            serde_json::to_vec(&manifest).map_err(std::io::Error::other)?,
        )
    })();
    match copied {
        Ok(()) => Ok(destination),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&destination);
            Err(unavailable(&e.to_string()))
        }
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Refuses a folder that is, holds, or (up to `profile`) sits under a symbolic link.
fn reject_links(directory: &Path, profile: Option<&Path>) -> Result<()> {
    let unsafe_path = || unavailable(UNSAFE_PATH);
    let mut ancestor = lexical(directory);
    let profile = profile.map(real);
    while ancestor.parent().is_some() {
        if is_link(&ancestor)? {
            return Err(unsafe_path());
        }
        let Some(profile) = &profile else {
            break;
        };
        ancestor.pop();
        if &real(&ancestor) == profile {
            break;
        }
    }
    fn walk(dir: &Path) -> Result<bool> {
        let entries = std::fs::read_dir(dir).map_err(|_| unavailable(CHROMIUM_UNAVAILABLE))?;
        for entry in entries {
            let entry = entry.map_err(|_| unavailable(CHROMIUM_UNAVAILABLE))?;
            let kind = entry
                .file_type()
                .map_err(|_| unavailable(CHROMIUM_UNAVAILABLE))?;
            if kind.is_symlink() || (kind.is_dir() && walk(&entry.path())?) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    if walk(directory)? {
        return Err(unsafe_path());
    }
    Ok(())
}

// MARK: Firefox

/// Why an add-on can't be converted.
enum Refusal {
    Unavailable,
    UnsafeArchive,
    Unsupported(Vec<String>),
}

impl Refusal {
    fn reasons(self) -> Vec<String> {
        match self {
            Self::Unavailable => vec!["The source Firefox add-on package is unavailable.".into()],
            Self::UnsafeArchive => {
                vec!["The Firefox add-on package contains an unsafe archive entry.".into()]
            }
            Self::Unsupported(reasons) => reasons,
        }
    }

    fn failure(self) -> Failure {
        Failure::new("unreadable", self.reasons().join(" "))
    }
}

const FIREFOX_WARNINGS: [&str; 3] = [
    "Firefox compatibility uses conservative static checks; extension behavior still needs verification.",
    "Converted Firefox add-ons are local copies without automatic Firefox updates.",
    "Firefox extension settings and saved extension data are not migrated.",
];

/// Add-ons whose publisher ships a Chromium build, by the publisher's own ids. A display name never decides it.
const COUNTERPARTS: [(&str, &str); 4] = [
    // github.com/darkreader/darkreader b4fb44b3 src/manifest-firefox.json; its README links the Chromium listing.
    ("addon@darkreader.org", "eimadpbcbfnmbkopoojfekhnkhdbieeh"),
    // github.com/EFForg/privacybadger f5c47652 src/js/constants.js and release-utils/firefox-release.sh.
    (
        "jid1-MnnxcxisBPnSXQ@jetpack",
        "pkehgijcmpdhfbdbbnkijodmdjhbjlgp",
    ),
    (
        "jid1-MnnxcxisBPnSXQ-eff@jetpack",
        "pkehgijcmpdhfbdbbnkijodmdjhbjlgp",
    ),
    // github.com/bitwarden/clients df964182 apps/browser/src/manifest.v3.json; apps/browser/README.md.
    (
        "{446900e4-71c2-419f-a6a7-df9c091e268b}",
        "nngceckbapebfimnlniiiahkandclblb",
    ),
];

/// Whether the profile has add-ons to list, from their registry alone: listing converts every package.
pub fn has_addons(profile: &Path) -> bool {
    !addons(profile).is_empty()
}

/// The add-ons a person installed in the profile, each once.
fn addons(profile: &Path) -> Vec<Map<String, Value>> {
    let Some(mut root) = read_json(&profile.join("extensions.json")) else {
        return Vec::new();
    };
    let Some(Value::Array(addons)) = root.remove("addons") else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    addons
        .into_iter()
        .filter_map(|addon| match addon {
            Value::Object(addon) => Some(addon),
            _ => None,
        })
        .filter(|a| {
            let id = a.get("id").and_then(Value::as_str).unwrap_or_default();
            !id.is_empty()
                && seen.insert(id.to_owned())
                && a.get("type").and_then(Value::as_str) == Some("extension")
                && a.get("location").and_then(Value::as_str) == Some("app-profile")
                && a.get("isSystem") != Some(&Value::Bool(true))
                && a.get("hidden") != Some(&Value::Bool(true))
        })
        .collect()
}

fn firefox_list(profile: &Path) -> Vec<Value> {
    addons(profile)
        .into_iter()
        .map(|addon| {
            let id = addon.get("id").and_then(Value::as_str).unwrap_or_default();
            let package = package(&addon, profile);
            let reasons = match &package {
                Some(path) => match contents(path).and_then(|files| convert(files, id)) {
                    Ok(_) => Vec::new(),
                    Err(refusal) => refusal.reasons(),
                },
                None => vec![
                    "The source Firefox add-on package is unavailable or outside its profile."
                        .into(),
                ],
            };
            let flag = |key: &str| addon.get(key) == Some(&Value::Bool(true));
            let name = addon
                .get("defaultLocale")
                .and_then(|l| l["name"].as_str())
                .or_else(|| addon.get("name").and_then(Value::as_str))
                .unwrap_or(id);
            let status = if reasons.is_empty() {
                "compatible"
            } else {
                "unsupported"
            };
            let mut out = json!({
                "id": id,
                "name": name,
                "enabled": flag("active") && !flag("userDisabled") && !flag("appDisabled"),
                "pinned": false,
                "source": "firefox",
                "destinationId": destination_id(id),
                "updateMode": "local",
                "warnings": FIREFOX_WARNINGS,
                "compatibility": {"status": status, "reasons": reasons},
            });
            if let Some(path) = package {
                out["path"] = json!(path.to_string_lossy());
            }
            if let Some((_, chromium)) = COUNTERPARTS.iter().find(|(firefox, _)| *firefox == id) {
                out["destinationId"] = json!(chromium);
                out["webStoreUrl"] = json!(format!("{STORE}{chromium}"));
                out["compatibility"] = json!({"status": "compatible", "reasons": []});
                out["updateMode"] = json!("store");
                out["warnings"] = json!([
                    "Installed the publisher’s Chromium version. Firefox extension settings aren’t migrated."
                ]);
            }
            out
        })
        .collect()
}

/// The folder an imported copy of extension `id` goes in: its destination id when it has one, else its own id when
/// that is a Chromium one, else its id's SHA-256 in hex.
pub fn folder_id(expected: Option<&str>, id: &str) -> String {
    match expected {
        Some(expected) => expected.to_owned(),
        None if is_extension_id(id) => id.to_owned(),
        None => hex::encode(Sha256::digest(id.as_bytes())),
    }
}

/// The Chromium id a converted add-on gets: its identity key's.
pub fn destination_id(addon: &str) -> String {
    key_id(&identity_key(addon))
}

/// An Ed25519 SubjectPublicKeyInfo from a seed derived from the add-on's id: an identity namespace, not a key that
/// signs anything.
fn identity_key(addon: &str) -> Vec<u8> {
    let seed: [u8; 32] = Sha256::digest(format!("bay.firefox-extension.v1:{addon}")).into();
    let public = ed25519_dalek::SigningKey::from_bytes(&seed)
        .verifying_key()
        .to_bytes();
    let mut key = vec![
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    key.extend_from_slice(&public);
    key
}

/// The add-on's package: an .xpi in the profile's extensions folder, reached through no symbolic link.
fn package(addon: &Map<String, Value>, profile: &Path) -> Option<PathBuf> {
    let raw = addon.get("path")?.as_str().filter(|p| !p.is_empty())?;
    let source = lexical(&profile.join(raw));
    let root = lexical(&profile.join("extensions"));
    let xpi = source
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xpi"));
    if !strictly_within(&source, &root)
        || !xpi
        || !strictly_within(&real(&source), &real(&root))
        || !strictly_within(&real(&root), &real(profile))
    {
        return None;
    }
    let top = lexical(profile);
    let mut ancestor = source.clone();
    while ancestor != top && ancestor.parent().is_some() {
        if std::fs::symlink_metadata(&ancestor)
            .ok()?
            .file_type()
            .is_symlink()
        {
            return None;
        }
        ancestor.pop();
    }
    source.is_file().then_some(source)
}

const MAX_PACKAGE: u64 = 64 << 20;
const MAX_ENTRIES: usize = 8192;
const MAX_ENTRY: u64 = 32 << 20;
const MAX_TOTAL: u64 = 128 << 20;

/// A package's files by name, its signature left out. Any entry that could escape a folder, collide with another or
/// be a link refuses the whole package.
fn contents(source: &Path) -> std::result::Result<BTreeMap<String, Vec<u8>>, Refusal> {
    let size = std::fs::metadata(source)
        .map_err(|_| Refusal::Unavailable)?
        .len();
    if size > MAX_PACKAGE {
        return Err(Refusal::UnsafeArchive);
    }
    let data = std::fs::read(source).map_err(|_| Refusal::Unavailable)?;
    // The zip reader decompresses; links and special files are refused here, from the central directory.
    if !central_directory_is_plain(&data) {
        return Err(Refusal::UnsafeArchive);
    }
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| Refusal::UnsafeArchive)?;
    if archive.len() > MAX_ENTRIES {
        return Err(Refusal::UnsafeArchive);
    }
    let mut files = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut total = 0;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|_| Refusal::UnsafeArchive)?;
        let name = entry
            .name()
            .map_err(|_| Refusal::UnsafeArchive)?
            .into_owned();
        if !safe_path(&name) || !seen.insert(folded(&name)) || entry.size() > MAX_ENTRY {
            return Err(Refusal::UnsafeArchive);
        }
        total += entry.size();
        if total > MAX_TOTAL {
            return Err(Refusal::UnsafeArchive);
        }
        if name.ends_with('/') {
            continue;
        }
        let mut body = Vec::new();
        entry
            .read_to_end(&mut body)
            .map_err(|_| Refusal::UnsafeArchive)?;
        if body.len() as u64 != entry.size() {
            return Err(Refusal::UnsafeArchive);
        }
        if !name.to_uppercase().starts_with("META-INF/") {
            files.insert(name, body);
        }
    }
    // A file named as another's folder is ambiguous: refused before anything is written.
    let names: HashSet<String> = files.keys().map(|n| folded(n)).collect();
    for name in files.keys() {
        let mut parent = name.as_str();
        while let Some((up, _)) = parent.rsplit_once('/') {
            if names.contains(&folded(up)) {
                return Err(Refusal::UnsafeArchive);
            }
            parent = up;
        }
    }
    Ok(files)
}

/// A name as a case-insensitive, normalizing file system compares it.
fn folded(name: &str) -> String {
    name.nfd().collect::<String>().to_lowercase()
}

/// A relative path with no `.`, `..`, drive, backslash or empty part (but a folder's trailing slash).
fn safe_path(name: &str) -> bool {
    if name.is_empty() || name.starts_with('/') || name.contains(['\\', ':', '\0']) {
        return false;
    }
    let parts: Vec<&str> = name.split('/').collect();
    parts.iter().enumerate().all(|(i, part)| {
        *part != "." && *part != ".." && (!part.is_empty() || i == parts.len() - 1)
    })
}

/// Whether the archive is one plain zip: one disk, consistent counts, no encryption, and only files and folders.
fn central_directory_is_plain(data: &[u8]) -> bool {
    let u16_at = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]) as usize;
    let u32_at =
        |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
    if data.len() < 22 {
        return false;
    }
    let last = data.len() - 22;
    let Some(end) = (last.saturating_sub(65535)..=last)
        .rev()
        .find(|&i| u32_at(i) == 0x0605_4b50 && i + 22 + u16_at(i + 20) == data.len())
    else {
        return false;
    };
    let count = u16_at(end + 10);
    if u16_at(end + 4) != 0 || u16_at(end + 6) != 0 || u16_at(end + 8) != count || count == 65535 {
        return false;
    }
    let mut offset = u32_at(end + 16);
    if offset.checked_add(u32_at(end + 12)) != Some(end) {
        return false;
    }
    for _ in 0..count {
        if offset + 46 > end || u32_at(offset) != 0x0201_4b50 {
            return false;
        }
        let kind = (u32_at(offset + 38) >> 16) & 0xf000;
        if u16_at(offset + 8) & 1 != 0
            || !matches!(kind, 0 | 0x8000 | 0x4000)
            || u16_at(offset + 34) != 0
        {
            return false;
        }
        offset += 46 + u16_at(offset + 28) + u16_at(offset + 30) + u16_at(offset + 32);
        if offset > end {
            return false;
        }
    }
    offset == end
}

fn firefox_prepare(profile: &Path, id: &str, directory: &Path) -> Result<PathBuf> {
    let source = addons(profile)
        .iter()
        .find(|a| a.get("id").and_then(Value::as_str) == Some(id))
        .and_then(|addon| package(addon, profile))
        .ok_or_else(|| Refusal::Unavailable.failure())?;
    let files = contents(&source)
        .and_then(|files| convert(files, id))
        .map_err(Refusal::failure)?;
    let destination = fresh(directory);
    let written = (|| {
        std::fs::create_dir_all(directory)?;
        std::fs::create_dir(&destination)?;
        for (name, data) in &files {
            let target = destination.join(name);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(target, data)?;
        }
        Ok::<(), std::io::Error>(())
    })();
    match written {
        Ok(()) => Ok(destination),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&destination);
            Err(unavailable(&e.to_string()))
        }
    }
}

// MARK: Firefox to Chromium

const SHIM: &str = "bay-firefox-compat.js";
const WORKER: &str = "bay-firefox-background.js";

/// Permissions Chromium has as Firefox does.
const PERMISSIONS: &[&str] = &[
    "activeTab",
    "alarms",
    "bookmarks",
    "browsingData",
    "clipboardRead",
    "clipboardWrite",
    "contextMenus",
    "cookies",
    "debugger",
    "declarativeNetRequest",
    "declarativeNetRequestFeedback",
    "declarativeNetRequestWithHostAccess",
    "downloads",
    "downloads.open",
    "fontSettings",
    "geolocation",
    "history",
    "idle",
    "management",
    "nativeMessaging",
    "notifications",
    "pageCapture",
    "privacy",
    "scripting",
    "search",
    "sessions",
    "storage",
    "tabCapture",
    "tabs",
    "topSites",
    "unlimitedStorage",
    "webNavigation",
    "webRequest",
];

/// Firefox APIs Chromium lacks or runs differently.
const UNSUPPORTED_APIS: &[&str] = &[
    "contextualIdentities",
    "pageAction",
    "proxy",
    "browserSettings",
    "privacy.network",
    "sidebarAction",
    "userScripts",
    "webRequest.filterResponseData",
    "webRequest.getSecurityInfo",
    "tabs.hide",
    "tabs.show",
    "tabs.getPanel",
    "tabs.moveInSuccession",
    "tabs.captureTab",
    "tabs.executeScript",
    "tabs.insertCSS",
    "tabs.removeCSS",
    "runtime.getFrameId",
    "runtime.onUserScriptConnect",
    "runtime.onUserScriptMessage",
    "runtime.connectNative",
    "runtime.sendNativeMessage",
    "menus.overrideContext",
    "menus.getTargetElement",
    "commands.update",
    "commands.reset",
    "sessions.setTabValue",
    "sessions.getTabValue",
    "sessions.removeTabValue",
    "sessions.setWindowValue",
    "sessions.getWindowValue",
    "sessions.removeWindowValue",
    "extension.getBackgroundPage",
    "runtime.getBackgroundPage",
    "extension.lastError",
    "extension.onRequest",
    "extension.onRequestExternal",
    "extension.sendRequest",
    "extension.getExtensionTabs",
    "tabs.getAllInWindow",
    "tabs.getSelected",
    "tabs.sendRequest",
    "tabs.onActiveChanged",
    "tabs.onHighlightChanged",
    "tabs.onSelectionChanged",
];

static UNSUPPORTED_API_SET: LazyLock<RegexSet> = LazyLock::new(|| {
    let patterns = UNSUPPORTED_APIS.iter().map(|api| {
        let segments: Vec<String> = api.split('.').map(regex::escape).collect();
        format!(
            r"\b(?:browser|chrome)\s*\.\s*{}\b",
            segments.join(r"\s*\.\s*")
        )
    });
    RegexSet::new(patterns).expect("valid patterns")
});

static GENERATED_CODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:browser|chrome)\s*\[|\b(?:eval\s*\(|new\s+Function\s*\()")
        .expect("a valid pattern")
});

static PAGE_APIS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:window|document|localStorage|sessionStorage|XMLHttpRequest|DOMParser|alert|confirm|prompt)\b",
    )
    .expect("a valid pattern")
});

static HEAD_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<head(?:\s[^>]*)?>").expect("a valid pattern"));

static IMPORT_SCRIPTS_CALLS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bimportScripts\s*\(([^)]*)\)").expect("a valid pattern"));

static IMPORT_SCRIPTS_LITERAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*["']([^"'\\]+)["']\s*$"#).expect("a valid pattern"));

/// Firefox-to-Chromium equivalents. A missing API is never replaced with a no-op.
const SHIM_SOURCE: &str = r#"// Firefox-to-Chromium equivalents. Missing APIs are not replaced with no-op implementations.
(() => {
  for (const api of [globalThis.browser, globalThis.chrome]) {
    if (!api || !api.runtime) continue;
    if (typeof api.runtime.getBrowserInfo !== 'function') {
      api.runtime.getBrowserInfo = () => Promise.resolve({name: 'Bay', vendor: 'Bay', version: (globalThis.navigator?.userAgent.match(/Chrome\/(\S+)/)?.[1] || 'unknown'), buildID: 'firefox-compat'});
    }
    if (!api.menus && api.contextMenus) api.menus = api.contextMenus;
    if (!api.browserAction && api.action) api.browserAction = api.action;
    if (!api.extension) api.extension = {};
    if (typeof api.extension.getURL !== 'function' && typeof api.runtime.getURL === 'function') {
      api.extension.getURL = api.runtime.getURL.bind(api.runtime);
    }
  }
})();"#;

fn extension_of(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    value?
        .as_array()?
        .iter()
        .map(|v| v.as_str().map(String::from))
        .collect()
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// The shim's path relative to `path`'s folder.
fn relative_shim(path: &str) -> String {
    "../".repeat(path.split('/').count() - 1) + SHIM
}

/// An add-on's files as a Chromium Manifest V3 extension: its manifest translated, the shim loaded before every script
/// and page, and the key that gives it its destination id. Anything the checks can't vouch for refuses it.
fn convert(
    mut files: BTreeMap<String, Vec<u8>>,
    id: &str,
) -> std::result::Result<BTreeMap<String, Vec<u8>>, Refusal> {
    let invalid = || {
        Refusal::Unsupported(vec![
            "The Firefox add-on manifest is invalid or unsupported.".into(),
        ])
    };
    let mut manifest = files
        .get("manifest.json")
        .and_then(|data| serde_json::from_slice::<Value>(data).ok())
        .and_then(|v| match v {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .ok_or_else(invalid)?;
    let version = manifest
        .get("manifest_version")
        .and_then(Value::as_i64)
        .filter(|v| matches!(v, 2 | 3))
        .ok_or_else(invalid)?;
    let text = |key: &str| {
        manifest
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|t| !t.is_empty())
    };
    if !text("name") || !text("version") {
        return Err(invalid());
    }
    let mut reasons: BTreeSet<String> = BTreeSet::new();
    let declared = manifest
        .get("browser_specific_settings")
        .or_else(|| manifest.get("applications"))
        .and_then(|s| s["gecko"]["id"].as_str());
    if declared.is_some_and(|d| d != id) {
        reasons
            .insert("The Firefox add-on package identity does not match its profile entry.".into());
    }
    for key in [
        "sidebar_action",
        "page_action",
        "protocol_handlers",
        "user_scripts",
        "experiment_apis",
        "theme",
        "chrome_settings_overrides",
    ] {
        if manifest.contains_key(key) {
            reasons.insert(format!(
                "Firefox manifest field {key} requires browser support that is not available."
            ));
        }
    }
    for (key, hosts_key) in [
        ("permissions", "host_permissions"),
        ("optional_permissions", "optional_host_permissions"),
    ] {
        let Some(values) = manifest.get(key).map(|v| strings(Some(v))) else {
            continue;
        };
        let Some(values) = values else {
            reasons.insert(format!("Firefox {key} is not a list of strings."));
            continue;
        };
        let mut regular = Vec::new();
        let mut hosts: BTreeSet<String> = strings(manifest.get(hosts_key))
            .unwrap_or_default()
            .into_iter()
            .collect();
        for permission in values {
            if permission == "<all_urls>" || permission.contains("://") {
                hosts.insert(permission);
            } else if permission == "menus" {
                regular.push("contextMenus".to_owned());
            } else if PERMISSIONS.contains(&permission.as_str()) {
                regular.push(permission);
            } else {
                reasons.insert(format!(
                    "Firefox permission {permission} is unsupported and can’t be removed safely."
                ));
            }
        }
        manifest.insert(key.into(), json!(regular));
        if !hosts.is_empty() {
            manifest.insert(hosts_key.into(), json!(hosts));
        }
    }
    if strings(manifest.get("permissions"))
        .unwrap_or_default()
        .iter()
        .any(|p| p == "nativeMessaging")
    {
        reasons.insert(
            "Firefox native messaging hosts require a separate Chromium host installation.".into(),
        );
    }
    if let Some(resources) = strings(manifest.get("web_accessible_resources")) {
        manifest.insert(
            "web_accessible_resources".into(),
            json!([{"resources": resources, "matches": ["<all_urls>"]}]),
        );
    }
    if let Some(Value::String(csp)) = manifest.get("content_security_policy") {
        let csp = csp.clone();
        manifest.insert(
            "content_security_policy".into(),
            json!({"extension_pages": csp}),
        );
    }
    if let Some(Value::Object(csp)) = manifest.get("content_security_policy") {
        let policy = csp
            .get("extension_pages")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // Chromium's MV3 refuses remote scripts, eval and arbitrary hashes: refused rather than quietly weakened.
        if [
            "'unsafe-eval'",
            "'unsafe-inline'",
            "http:",
            "https:",
            "'sha",
            "'nonce",
        ]
        .iter()
        .any(|s| policy.contains(s))
        {
            reasons.insert(
                "The Firefox extension CSP requires script execution forbidden by Chromium Manifest V3.".into(),
            );
        }
    }
    if version == 2
        && manifest.contains_key("browser_action")
        && manifest.contains_key("page_action")
    {
        reasons.insert(
            "Separate Firefox browser_action and page_action can’t both map to one Chromium action.".into(),
        );
    }
    let browser_action = manifest.remove("browser_action");
    let page_action = manifest.remove("page_action");
    if !manifest.contains_key("action")
        && let Some(action) = browser_action.or(page_action)
    {
        manifest.insert("action".into(), action);
    }
    for key in ["options_ui", "action"] {
        if let Some(Value::Object(part)) = manifest.get_mut(key) {
            part.remove("browser_style");
        }
    }
    if files.contains_key(SHIM) || files.contains_key(WORKER) {
        reasons.insert("The add-on uses reserved compatibility script names.".into());
    }
    for (path, contents) in &files {
        if !matches!(extension_of(path).as_str(), "js" | "mjs" | "html" | "htm") {
            continue;
        }
        let Ok(script) = std::str::from_utf8(contents) else {
            reasons.insert(format!("Add-on script {path} is not UTF-8."));
            continue;
        };
        for matched in UNSUPPORTED_API_SET.matches(script) {
            let api = UNSUPPORTED_APIS[matched];
            reasons.insert(format!(
                "Firefox API {api} in {path} is unsupported or differs from Chromium."
            ));
        }
        if GENERATED_CODE.is_match(script) {
            reasons.insert(format!(
                "Dynamic API access or generated code in {path} can’t be checked by the compatibility adapter."
            ));
        }
        if [
            "moz-extension://",
            "cookieStoreId",
            "firstPartyDomain",
            "incognito: \"not_allowed\"",
        ]
        .iter()
        .any(|s| script.contains(s))
        {
            reasons.insert(format!(
                "Firefox-specific origins or container semantics in {path} require a manual port."
            ));
        }
    }
    let mut deferred_background: Option<(String, Vec<u8>)> = None;
    if let Some(Value::Object(background)) = manifest.get("background").cloned() {
        let persistent = background.get("persistent").and_then(Value::as_bool);
        if background.contains_key("page") || (version == 2 && persistent != Some(false)) {
            reasons.insert(
                "Firefox persistent or HTML background pages need a manual service worker port."
                    .into(),
            );
        }
        let scripts = strings(background.get("scripts")).unwrap_or_default();
        let worker = background
            .get("service_worker")
            .and_then(Value::as_str)
            .map(String::from);
        if scripts.is_empty() && worker.is_none() {
            reasons.insert("The Firefox background definition has no supported scripts.".into());
        }
        if !scripts.is_empty() && worker.is_some() {
            reasons.insert("The Firefox background mixes scripts with a service worker.".into());
        }
        let base = worker
            .as_deref()
            .and_then(|w| w.rsplit_once('/'))
            .map(|(dir, _)| dir.to_owned())
            .unwrap_or_default();
        let roots: Vec<String> = scripts.iter().cloned().chain(worker.clone()).collect();
        for script in background_dependencies(&roots, &base, &files, &mut reasons) {
            let code = files
                .get(&script)
                .filter(|_| safe_path(&script))
                .and_then(|data| std::str::from_utf8(data).ok());
            match code {
                None => {
                    reasons.insert(format!(
                        "Firefox background script {script} is missing or unsafe."
                    ));
                }
                Some(code) if PAGE_APIS.is_match(code) => {
                    reasons.insert(format!(
                        "Firefox background script {script} uses DOM or persistent page APIs unavailable in service workers."
                    ));
                }
                Some(_) => {}
            }
        }
        if background.get("type").and_then(Value::as_str) == Some("module") {
            reasons
                .insert("Firefox module backgrounds require a manual service worker port.".into());
        }
        if let Some(worker) = worker {
            // Prefixed in place, so URLs relative to the worker's folder still resolve.
            if let Some(data) = files.get(&worker) {
                let prefix = format!("importScripts({});\n", quoted(&relative_shim(&worker)));
                let mut prefixed = Vec::with_capacity(prefix.len() + data.len());
                prefixed.extend_from_slice(prefix.as_bytes());
                prefixed.extend_from_slice(data);
                deferred_background = Some((worker.clone(), prefixed));
            }
            manifest.insert("background".into(), json!({"service_worker": worker}));
        } else {
            let imports: Vec<String> = std::iter::once(SHIM.to_owned())
                .chain(scripts)
                .map(|s| quoted(&s))
                .collect();
            deferred_background = Some((
                WORKER.into(),
                format!("importScripts({});\n", imports.join(",")).into_bytes(),
            ));
            manifest.insert("background".into(), json!({"service_worker": WORKER}));
        }
    }
    if let Some(Value::Array(scripts)) = manifest.get_mut("content_scripts") {
        for entry in scripts.iter_mut() {
            if let Some(js) = strings(entry.get("js")).filter(|js| !js.is_empty()) {
                entry["js"] = json!(
                    std::iter::once(SHIM.to_owned())
                        .chain(js)
                        .collect::<Vec<_>>()
                );
            }
        }
    }
    // Extension pages load the shim before their own scripts, as a packaged script MV3's default CSP allows.
    let mut entry_pages: HashSet<String> = manifest
        .get("chrome_url_overrides")
        .and_then(Value::as_object)
        .map(|o| {
            o.values()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    for page in [
        manifest.get("options_page").and_then(Value::as_str),
        manifest.get("devtools_page").and_then(Value::as_str),
        manifest.get("options_ui").and_then(|o| o["page"].as_str()),
        manifest
            .get("action")
            .and_then(|a| a["default_popup"].as_str()),
    ]
    .into_iter()
    .flatten()
    {
        entry_pages.insert(page.to_owned());
    }
    for (path, data) in &mut files {
        if !matches!(extension_of(path).as_str(), "html" | "htm") {
            continue;
        }
        let Ok(html) = std::str::from_utf8(data) else {
            continue;
        };
        match HEAD_TAG.find(html).map(|m| m.end()) {
            Some(at) => {
                let inject = format!("<script src=\"{}\"></script>", relative_shim(path));
                let mut updated = String::with_capacity(html.len() + inject.len());
                updated.push_str(&html[..at]);
                updated.push_str(&inject);
                updated.push_str(&html[at..]);
                *data = updated.into_bytes();
            }
            None if entry_pages.contains(path) => {
                reasons.insert(format!(
                    "Extension page {path} has no head element for safe compatibility script injection."
                ));
            }
            None => {}
        }
    }
    if !reasons.is_empty() {
        return Err(Refusal::Unsupported(reasons.into_iter().collect()));
    }
    files.insert(SHIM.into(), SHIM_SOURCE.as_bytes().to_vec());
    if let Some((name, contents)) = deferred_background {
        files.insert(name, contents);
    }
    manifest.insert("manifest_version".into(), json!(3));
    manifest.insert(
        "key".into(),
        json!(base64::engine::general_purpose::STANDARD.encode(identity_key(id))),
    );
    for key in [
        "browser_specific_settings",
        "applications",
        "update_url",
        "offline_enabled",
    ] {
        manifest.remove(key);
    }
    files.insert(
        "manifest.json".into(),
        serde_json::to_vec(&manifest).map_err(|_| invalid())?,
    );
    Ok(files)
}

/// The background scripts and what they `importScripts`, each a literal path inside the package.
fn background_dependencies(
    roots: &[String],
    base: &str,
    files: &BTreeMap<String, Vec<u8>>,
    reasons: &mut BTreeSet<String>,
) -> BTreeSet<String> {
    let mut pending: Vec<String> = roots.to_vec();
    let mut checked = BTreeSet::new();
    while let Some(path) = pending.pop() {
        if !checked.insert(path.clone()) {
            continue;
        }
        let Some(script) = files.get(&path).and_then(|d| std::str::from_utf8(d).ok()) else {
            continue;
        };
        for call in IMPORT_SCRIPTS_CALLS.captures_iter(script) {
            for argument in call[1].split(',') {
                let Some(imported) = IMPORT_SCRIPTS_LITERAL
                    .captures(argument)
                    .map(|c| c[1].to_owned())
                else {
                    reasons.insert(format!(
                        "Dynamic background script imports in {path} can’t be checked."
                    ));
                    continue;
                };
                if imported.contains([':', '?', '#']) {
                    reasons.insert(format!(
                        "External or dynamic background script import {imported} is unsupported."
                    ));
                    continue;
                }
                // Package paths use `/` on every system, so they're resolved as text, not as a `Path`
                // (which would join them with `\` on Windows).
                let from = if imported.starts_with('/') { "" } else { base };
                let mut parts: Vec<&str> = Vec::new();
                for part in from.split('/').chain(imported.split('/')) {
                    match part {
                        "" | "." => {}
                        ".." => {
                            parts.pop();
                        }
                        part => parts.push(part),
                    }
                }
                let name = parts.join("/");
                if !safe_path(&name) || !files.contains_key(&name) {
                    reasons.insert(format!(
                        "Background dependency {imported} in {path} is missing or unsafe."
                    ));
                    continue;
                }
                pending.push(name);
            }
        }
    }
    checked
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{fixtures, put};

    #[test]
    fn chromium_extensions_list_store_and_unpacked_and_copy_with_their_identity() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("Default");
        let store = "a".repeat(32);
        let unpacked_dir = dir.path().join("unpacked");
        put(
            &profile.join(format!("Extensions/{store}/1.0_0/manifest.json")),
            r#"{"name": "__MSG_n__", "default_locale": "en", "version": "1.0", "manifest_version": 3}"#,
        );
        put(
            &profile.join(format!(
                "Extensions/{store}/1.0_0/_locales/en/messages.json"
            )),
            r#"{"N": {"message": "Store One"}}"#,
        );
        put(
            &unpacked_dir.join("manifest.json"),
            r#"{"name": "Local", "version": "2", "manifest_version": 3}"#,
        );
        let local = "b".repeat(32);
        put(
            &profile.join("Preferences"),
            &json!({"extensions": {"pinned_extensions": [local], "settings": {
                store.clone(): {"location": 1, "from_webstore": true, "state": 1, "manifest": {"version": "1.0"}},
                local.clone(): {"location": 4, "path": unpacked_dir, "state": 0},
                "c".repeat(32): {"location": 1, "manifest": {"name": "Theme", "theme": {}}},
            }}})
            .to_string(),
        );
        let list = list(&profile, false);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["name"], "Local");
        assert_eq!(list[0]["pinned"], true);
        assert_eq!(list[0]["enabled"], false);
        assert!(list[0].get("webStoreUrl").is_none());
        assert_eq!(list[1]["name"], "Store One");
        assert_eq!(list[1]["webStoreUrl"], format!("{STORE}{store}"));

        let copied = prepare(&profile, false, &local, &dir.path().join("out")).unwrap();
        assert!(copied.join("manifest.json").is_file());
        // A store extension without the key its id comes from can't keep its identity.
        let refused = prepare(&profile, false, &store, &dir.path().join("out"));
        assert_eq!(refused.unwrap_err().message, INVALID_IDENTITY);
    }

    fn xpi(path: &Path, files: &[(&str, &str)]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, body) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut zip, body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn firefox_add_ons_convert_or_say_why_not() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("p");
        xpi(
            &profile.join("extensions/good@x.xpi"),
            &[
                (
                    "manifest.json",
                    r#"{"manifest_version": 2, "name": "Good", "version": "1", "permissions": ["storage", "menus", "https://a.example/*"],
                        "background": {"scripts": ["bg.js"], "persistent": false}, "browser_action": {"default_popup": "p.html"}}"#,
                ),
                (
                    "bg.js",
                    "importScripts('lib.js'); chrome.storage.local.get();",
                ),
                ("lib.js", "self.x = 1;"),
                ("p.html", "<html><head></head><body></body></html>"),
                ("META-INF/mozilla.rsa", "sig"),
            ],
        );
        xpi(
            &profile.join("extensions/bad@x.xpi"),
            &[
                (
                    "manifest.json",
                    r#"{"manifest_version": 2, "name": "Bad", "version": "1", "permissions": ["proxy"]}"#,
                ),
                ("a.js", "browser.proxy.onRequest.addListener(() => {});"),
            ],
        );
        put(
            &profile.join("extensions.json"),
            &json!({"addons": [
                {"id": "good@x", "type": "extension", "location": "app-profile", "path": "extensions/good@x.xpi", "active": true},
                {"id": "bad@x", "type": "extension", "location": "app-profile", "path": "extensions/bad@x.xpi", "active": true},
                {"id": "addon@darkreader.org", "type": "extension", "location": "app-profile", "path": "extensions/none.xpi"},
                {"id": "sys@x", "type": "extension", "location": "app-system-defaults"},
            ]})
            .to_string(),
        );
        let list = list(&profile, true);
        let find = |id: &str| list.iter().find(|e| e["id"] == id).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(find("good@x")["compatibility"]["status"], "compatible");
        assert_eq!(find("good@x")["destinationId"], destination_id("good@x"));
        let bad = &find("bad@x")["compatibility"];
        assert_eq!(bad["status"], "unsupported");
        assert!(bad["reasons"].to_string().contains("proxy"));
        assert_eq!(find("addon@darkreader.org")["updateMode"], "store");

        let copied = prepare(&profile, true, "good@x", &dir.path().join("out")).unwrap();
        let manifest: Value =
            serde_json::from_slice(&std::fs::read(copied.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["manifest_version"], 3);
        assert_eq!(manifest["permissions"], json!(["storage", "contextMenus"]));
        assert_eq!(manifest["host_permissions"], json!(["https://a.example/*"]));
        assert_eq!(manifest["background"]["service_worker"], WORKER);
        assert_eq!(manifest["action"]["default_popup"], "p.html");
        let key = base64::engine::general_purpose::STANDARD
            .decode(manifest["key"].as_str().unwrap())
            .unwrap();
        assert_eq!(key_id(&key), destination_id("good@x"));
        assert!(!copied.join("META-INF").exists());
        let page = std::fs::read_to_string(copied.join("p.html")).unwrap();
        assert!(page.contains(&format!("<head><script src=\"{SHIM}\"></script>")));
        assert!(prepare(&profile, true, "bad@x", &dir.path().join("out")).is_err());
    }

    #[test]
    fn the_shared_fixtures_list_as_the_swift_readers_did() {
        let chromium = list(&fixtures().join("extensions/Default"), false);
        let names: Vec<&str> = chromium
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "Localized Blocker",
                "Older Chrome Keeps Manifests",
                "Plain Name"
            ]
        );
        assert_eq!(
            chromium[0]["webStoreUrl"],
            format!("{STORE}{}", "a".repeat(32))
        );
        assert!(list(&fixtures().join("extensions/Nope"), false).is_empty());

        let firefox = list(&fixtures().join("firefox-extensions/profile"), true);
        let ids: Vec<&str> = firefox.iter().map(|e| e["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["example@tests.invalid", "disabled@tests.invalid"]);
        assert_eq!(firefox[1]["enabled"], false);
        assert!(
            firefox
                .iter()
                .all(|e| e["compatibility"]["status"] == "compatible")
        );
        assert!(has_addons(&fixtures().join("firefox-extensions/profile")));
    }

    #[test]
    fn a_key_gives_chromiums_extension_id() {
        let key = base64::engine::general_purpose::STANDARD
            .decode("MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDx45QYgxFQt3EQt8C7A7k7UPSQ18YnrsLTXlz+pTcWFiFZQHL9jsY57jOpCT9f1Ua91GI9ZofP9rNcXWVoyi6vyX3dgrjNXvMfq97lUBl+s8Ohl3Z4JAtXv9cQ0ojnMzZezvgHQk7cRKU6H2CzY8AIXqTYDvZlSt9+m2rWgyAwSQIDAQAB")
            .unwrap();
        assert_eq!(key_id(&key), "liiecdacpeonjdiebgmimlblehpcoodg");
        assert!(is_extension_id(&destination_id("x@y")));
    }

    #[test]
    fn archive_names_must_stay_inside_their_folder() {
        assert!(safe_path("a/b.js"));
        assert!(safe_path("dir/"));
        for bad in ["", "/a", "a/../b", "./a", "a//b", "c:a", "a\\b"] {
            assert!(!safe_path(bad), "{bad}");
        }
        assert_eq!(natural("1.10_0", "1.9_0"), Ordering::Greater);
    }
}
