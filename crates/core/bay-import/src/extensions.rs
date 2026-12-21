//! Another browser's extensions (Chromium and Firefox) and preparing local copies for Bay.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use base64::Engine;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::dto::{ExtensionCompat, ExtensionInfo, to_value};
use crate::failure::{Failure, Result};

const STORE: &str = "https://chromewebstore.google.com/detail/";

/// A profile's extensions as the import window lists them, sorted by name then id.
pub fn list(profile: &Path, firefox: bool) -> Vec<Value> {
    let mut out = if firefox {
        firefox_list(profile)
    } else {
        chromium_list(profile)
    };
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    out.into_iter().map(to_value).collect()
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

fn key_id(key: &[u8]) -> String {
    Sha256::digest(key)[..16]
        .iter()
        .flat_map(|b| [b >> 4, b & 15])
        .map(|n| (b'a' + n) as char)
        .collect()
}

fn read_json_map(path: &Path) -> Option<Map<String, Value>> {
    match serde_json::from_slice(&std::fs::read(path).ok()?).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn unavailable(message: &str) -> Failure {
    Failure::new("unreadable", message)
}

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

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| lexical(path))
}

fn within(path: &Path, parent: &Path) -> bool {
    lexical(path).starts_with(lexical(parent))
}

fn strictly_within(path: &Path, parent: &Path) -> bool {
    within(path, parent) && lexical(path) != lexical(parent)
}

fn fresh(directory: &Path) -> PathBuf {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("system random source");
    directory.join(bytes.iter().map(|b| format!("{b:02X}")).collect::<String>())
}

// MARK: Chromium

const CHROMIUM_UNAVAILABLE: &str = "The source extension files are unavailable.";
const INVALID_MANIFEST: &str = "The source extension has an invalid or unsupported manifest.";
const INVALID_IDENTITY: &str = "The source extension identity could not be preserved. Add this extension from the Chrome Web Store instead.";
const UNSAFE_PATH: &str = "The source extension contains an unsafe path or symbolic link.";

#[derive(Default, Deserialize)]
#[serde(default)]
struct PrefsFile {
    extensions: Option<PrefsExtensions>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PrefsExtensions {
    pinned_extensions: Vec<String>,
    settings: Map<String, Value>,
}

fn preferences(profile: &Path) -> (Map<String, Value>, HashSet<String>) {
    let (mut settings, mut pinned) = (Map::new(), HashSet::new());
    for file in ["Preferences", "Secure Preferences"] {
        let Some(ext) = std::fs::read(profile.join(file))
            .ok()
            .and_then(|b| serde_json::from_slice::<PrefsFile>(&b).ok())
            .and_then(|p| p.extensions)
        else {
            continue;
        };
        pinned.extend(ext.pinned_extensions);
        for (id, new) in ext.settings {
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

fn enabled(entry: &Value) -> bool {
    if entry["state"].as_i64().is_some_and(|s| s != 1) {
        return false;
    }
    match &entry["disable_reasons"] {
        Value::Number(n) => n.as_i64() == Some(0),
        Value::Array(reasons) => reasons.is_empty(),
        _ => true,
    }
}

fn chromium_list(profile: &Path) -> Vec<ExtensionInfo> {
    let (settings, pinned) = preferences(profile);
    settings
        .iter()
        .filter(|(id, e)| is_extension_id(id) && e.is_object() && matches!(location(e), 1 | 4))
        .filter_map(|(id, entry)| {
            let folder = extension_directory(id, entry, profile);
            let manifest = folder
                .as_ref()
                .and_then(|f| read_json_map(&f.join("manifest.json")))
                .or_else(|| entry["manifest"].as_object().cloned())?;
            if manifest.contains_key("theme") || manifest.contains_key("app") {
                return None;
            }
            Some(ExtensionInfo {
                id: id.clone(),
                name: manifest_name(&manifest, folder.as_deref()).unwrap_or_else(|| id.clone()),
                web_store_url: (entry["from_webstore"] == true).then(|| format!("{STORE}{id}")),
                path: folder.map(|f| f.to_string_lossy().into_owned()),
                enabled: enabled(entry),
                pinned: pinned.contains(id),
                source: "chromium",
                compatibility: None,
                destination_id: None,
                update_mode: None,
                warnings: Vec::new(),
            })
        })
        .collect()
}

fn extension_directory(id: &str, entry: &Value, profile: &Path) -> Option<PathBuf> {
    let root = lexical(&profile.join("Extensions"));
    let id_root = root.join(id);
    let unpacked = location(entry) == 4;
    if !unpacked && !within(&real(&root), &real(profile)) {
        return None;
    }
    if let Some(raw) = entry["path"].as_str().filter(|p| !p.is_empty()) {
        let abs = Path::new(raw).is_absolute();
        if unpacked && !abs {
            return None;
        }
        let folder = lexical(&if abs {
            PathBuf::from(raw)
        } else {
            root.join(raw)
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
                && read_json_map(&f.join("manifest.json")).is_some()
        })
        .collect();
    let fname = |f: &PathBuf| {
        f.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    folders.sort_by(|a, b| {
        let cur = |f: &PathBuf| version.is_some_and(|v| fname(f).split('_').next() == Some(v));
        cur(b)
            .cmp(&cur(a))
            .then_with(|| natural(&fname(b), &fname(a)))
    });
    folders.into_iter().next()
}

fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take_num = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        s.push(c);
                    }
                    s.trim_start_matches('0').to_owned()
                };
                let (x, y) = (take_num(&mut a), take_num(&mut b));
                let ord = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if ord != Ordering::Equal {
                    return ord;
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

fn manifest_name(manifest: &Map<String, Value>, dir: Option<&Path>) -> Option<String> {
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
    let locale = manifest
        .get("default_locale")?
        .as_str()
        .filter(|l| !l.is_empty() && !l.contains(['/', '\\']) && !matches!(*l, "." | ".."))?;
    let dir = dir?;
    let file = dir.join("_locales").join(locale).join("messages.json");
    if !within(&real(&file), &real(dir)) {
        return None;
    }
    let key = key.to_lowercase();
    read_json_map(&file)?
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
        .find(|e| e.id == id && e.path.is_some())
        .ok_or_else(|| unavailable(CHROMIUM_UNAVAILABLE))?;
    let source = PathBuf::from(selected.path.as_deref().unwrap_or_default());
    let (settings, _) = preferences(profile);
    let entry = settings.get(id).cloned().unwrap_or(Value::Null);
    reject_links(&source, (location(&entry) != 4).then_some(profile))?;
    let invalid = || unavailable(INVALID_MANIFEST);
    let mut manifest = read_json_map(&source.join("manifest.json")).ok_or_else(invalid)?;
    let has_str = |k: &str| {
        manifest
            .get(k)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    };
    if !has_str("name")
        || !has_str("version")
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
        None if selected.web_store_url.is_some() => return Err(identity()),
        None => {}
    }
    let destination = fresh(directory);
    if within(&real(&destination), &real(&source)) {
        return Err(unavailable(UNSAFE_PATH));
    }
    std::fs::create_dir_all(directory).map_err(|e| unavailable(&e.to_string()))?;
    let copied = (|| -> std::io::Result<()> {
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
    if let Err(e) = copied {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(unavailable(&e.to_string()));
    }
    Ok(destination)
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

fn reject_links(directory: &Path, profile: Option<&Path>) -> Result<()> {
    let unsafe_err = || unavailable(UNSAFE_PATH);
    let mut ancestor = lexical(directory);
    let profile = profile.map(real);
    while ancestor.parent().is_some() {
        let link = std::fs::symlink_metadata(&ancestor)
            .map(|m| m.file_type().is_symlink())
            .map_err(|_| unavailable(CHROMIUM_UNAVAILABLE))?;
        if link {
            return Err(unsafe_err());
        }
        let Some(profile) = &profile else {
            break;
        };
        ancestor.pop();
        if &real(&ancestor) == profile {
            break;
        }
    }
    fn has_link(dir: &Path) -> Result<bool> {
        let err = |_| unavailable(CHROMIUM_UNAVAILABLE);
        for entry in std::fs::read_dir(dir).map_err(err)? {
            let entry = entry.map_err(err)?;
            let kind = entry.file_type().map_err(err)?;
            if kind.is_symlink() || (kind.is_dir() && has_link(&entry.path())?) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    if has_link(directory)? {
        return Err(unsafe_err());
    }
    Ok(())
}

// MARK: Firefox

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
            Self::Unsupported(r) => r,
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

const COUNTERPARTS: [(&str, &str); 4] = [
    ("addon@darkreader.org", "eimadpbcbfnmbkopoojfekhnkhdbieeh"),
    (
        "jid1-MnnxcxisBPnSXQ@jetpack",
        "pkehgijcmpdhfbdbbnkijodmdjhbjlgp",
    ),
    (
        "jid1-MnnxcxisBPnSXQ-eff@jetpack",
        "pkehgijcmpdhfbdbbnkijodmdjhbjlgp",
    ),
    (
        "{446900e4-71c2-419f-a6a7-df9c091e268b}",
        "nngceckbapebfimnlniiiahkandclblb",
    ),
];

#[derive(Default, Deserialize)]
#[serde(default)]
struct AddonsFile {
    addons: Vec<AddonEntry>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct AddonEntry {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    location: String,
    is_system: bool,
    hidden: bool,
    active: bool,
    user_disabled: bool,
    app_disabled: bool,
    path: Option<String>,
    name: Option<String>,
    default_locale: Option<AddonLocale>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct AddonLocale {
    name: Option<String>,
}

pub fn has_addons(profile: &Path) -> bool {
    !addons(profile).is_empty()
}

fn addons(profile: &Path) -> Vec<AddonEntry> {
    let Ok(bytes) = std::fs::read(profile.join("extensions.json")) else {
        return Vec::new();
    };
    let Ok(file) = serde_json::from_slice::<AddonsFile>(&bytes) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    file.addons
        .into_iter()
        .filter(|a| {
            !a.id.is_empty()
                && seen.insert(a.id.clone())
                && a.kind == "extension"
                && a.location == "app-profile"
                && !a.is_system
                && !a.hidden
        })
        .collect()
}

fn firefox_list(profile: &Path) -> Vec<ExtensionInfo> {
    addons(profile)
        .into_iter()
        .map(|addon| {
            let pkg = package(&addon, profile);
            let name = addon
                .default_locale
                .and_then(|l| l.name)
                .or(addon.name)
                .unwrap_or_else(|| addon.id.clone());
            let enabled = addon.active && !addon.user_disabled && !addon.app_disabled;
            let path = pkg.as_ref().map(|p| p.to_string_lossy().into_owned());
            if let Some((_, chromium)) = COUNTERPARTS.iter().find(|(ff, _)| *ff == addon.id) {
                return ExtensionInfo {
                    id: addon.id,
                    name,
                    web_store_url: Some(format!("{STORE}{chromium}")),
                    path,
                    enabled,
                    pinned: false,
                    source: "firefox",
                    destination_id: Some((*chromium).into()),
                    update_mode: Some("store"),
                    compatibility: Some(ExtensionCompat {
                        status: "compatible",
                        reasons: Vec::new(),
                    }),
                    warnings: vec![
                        "Installed the publisher's Chromium version. Firefox extension settings aren't migrated.".into(),
                    ],
                };
            }
            let reasons = match &pkg {
                Some(p) => match contents(p).and_then(|files| convert(files, &addon.id)) {
                    Ok(_) => Vec::new(),
                    Err(refusal) => refusal.reasons(),
                },
                None => vec![
                    "The source Firefox add-on package is unavailable or outside its profile.".into(),
                ],
            };
            ExtensionInfo {
                destination_id: Some(destination_id(&addon.id)),
                id: addon.id,
                name,
                web_store_url: None,
                path,
                enabled,
                pinned: false,
                source: "firefox",
                update_mode: Some("local"),
                compatibility: Some(ExtensionCompat {
                    status: if reasons.is_empty() { "compatible" } else { "unsupported" },
                    reasons,
                }),
                warnings: FIREFOX_WARNINGS.map(str::to_owned).to_vec(),
            }
        })
        .collect()
}

pub fn folder_id(expected: Option<&str>, id: &str) -> String {
    match expected {
        Some(e) => e.to_owned(),
        None if is_extension_id(id) => id.to_owned(),
        None => Sha256::digest(id.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    }
}

pub fn destination_id(addon: &str) -> String {
    key_id(&identity_key(addon))
}

fn identity_key(addon: &str) -> Vec<u8> {
    let seed: [u8; 32] = Sha256::digest(format!("bay.firefox-extension.v1:{addon}")).into();
    let public = ed25519_dalek::SigningKey::from_bytes(&seed)
        .verifying_key()
        .to_bytes();
    [
        &[
            0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
        ][..],
        &public,
    ]
    .concat()
}

fn package(addon: &AddonEntry, profile: &Path) -> Option<PathBuf> {
    let raw = addon.path.as_deref().filter(|p| !p.is_empty())?;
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

fn contents(source: &Path) -> std::result::Result<BTreeMap<String, Vec<u8>>, Refusal> {
    if std::fs::metadata(source)
        .map_err(|_| Refusal::Unavailable)?
        .len()
        > MAX_PACKAGE
    {
        return Err(Refusal::UnsafeArchive);
    }
    let file = std::fs::File::open(source).map_err(|_| Refusal::Unavailable)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| Refusal::UnsafeArchive)?;
    if archive.len() > MAX_ENTRIES {
        return Err(Refusal::UnsafeArchive);
    }
    let (mut files, mut seen, mut total) = (BTreeMap::new(), HashSet::new(), 0u64);
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|_| Refusal::UnsafeArchive)?;
        let kind_ok = entry
            .unix_mode()
            .is_none_or(|m| matches!(m & 0xf000, 0 | 0x8000 | 0x4000));
        let name = entry.name().to_owned();
        if entry.encrypted()
            || !kind_ok
            || !safe_path(&name)
            || !seen.insert(folded(&name))
            || entry.size() > MAX_ENTRY
        {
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

fn folded(name: &str) -> String {
    name.nfd().collect::<String>().to_lowercase()
}

fn safe_path(name: &str) -> bool {
    if name.is_empty() || name.starts_with('/') || name.contains(['\\', ':', '\0']) {
        return false;
    }
    let parts: Vec<&str> = name.split('/').collect();
    parts
        .iter()
        .enumerate()
        .all(|(i, p)| *p != "." && *p != ".." && (!p.is_empty() || i == parts.len() - 1))
}

fn firefox_prepare(profile: &Path, id: &str, directory: &Path) -> Result<PathBuf> {
    let source = addons(profile)
        .iter()
        .find(|a| a.id == id)
        .and_then(|a| package(a, profile))
        .ok_or_else(|| Refusal::Unavailable.failure())?;
    let files = contents(&source)
        .and_then(|f| convert(f, id))
        .map_err(Refusal::failure)?;
    let destination = fresh(directory);
    let written = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(directory)?;
        std::fs::create_dir(&destination)?;
        for (name, data) in &files {
            let target = destination.join(name);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(target, data)?;
        }
        Ok(())
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_dir_all(&destination);
        return Err(unavailable(&e.to_string()));
    }
    Ok(destination)
}

// MARK: Firefox to Chromium

const SHIM: &str = "bay-firefox-compat.js";
const WORKER: &str = "bay-firefox-background.js";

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

static RE_GENERATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:browser|chrome)\s*\[|\b(?:eval\s*\(|new\s+Function\s*\()").expect("valid")
});
static RE_PAGE_APIS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:window|document|localStorage|sessionStorage|XMLHttpRequest|DOMParser|alert|confirm|prompt)\b")
        .expect("valid")
});
static RE_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<head(?:\s[^>]*)?>").expect("valid"));
static RE_IMPORT_CALLS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bimportScripts\s*\(([^)]*)\)").expect("valid"));
static RE_LITERAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*["']([^"'\\]+)["']\s*$"#).expect("valid"));
static RE_UNSUPPORTED_APIS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    UNSUPPORTED_APIS
        .iter()
        .map(|&api| {
            let parts: Vec<_> = api.split('.').map(regex::escape).collect();
            let pat = format!(r"\b(?:browser|chrome)\s*\.\s*{}\b", parts.join(r"\s*\.\s*"));
            (api, Regex::new(&pat).expect("valid"))
        })
        .collect()
});

fn ext_of(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn strings(val: Option<&Value>) -> Option<Vec<String>> {
    val?.as_array()?
        .iter()
        .map(|v| v.as_str().map(String::from))
        .collect()
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

fn relative_shim(path: &str) -> String {
    "../".repeat(path.split('/').count() - 1) + SHIM
}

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
        .and_then(|d| serde_json::from_slice::<Value>(d).ok())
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
    let has_str = |k: &str| {
        manifest
            .get(k)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    };
    if !has_str("name") || !has_str("version") {
        return Err(invalid());
    }
    let mut reasons = BTreeSet::new();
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
        let Some(raw) = manifest.get(key) else {
            continue;
        };
        let Some(values) = strings(Some(raw)) else {
            reasons.insert(format!("Firefox {key} is not a list of strings."));
            continue;
        };
        let mut regular = Vec::new();
        let mut hosts: BTreeSet<String> = strings(manifest.get(hosts_key))
            .unwrap_or_default()
            .into_iter()
            .collect();
        for perm in values {
            if perm == "<all_urls>" || perm.contains("://") {
                hosts.insert(perm);
            } else if perm == "menus" {
                regular.push("contextMenus".to_owned());
            } else if PERMISSIONS.contains(&perm.as_str()) {
                regular.push(perm);
            } else {
                reasons.insert(format!(
                    "Firefox permission {perm} is unsupported and cannot be removed safely."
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
    if let Some(Value::String(csp)) = manifest.get("content_security_policy").cloned() {
        manifest.insert(
            "content_security_policy".into(),
            json!({"extension_pages": csp}),
        );
    }
    if let Some(policy) = manifest
        .get("content_security_policy")
        .and_then(|c| c.get("extension_pages"))
        .and_then(Value::as_str)
        && [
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
    if version == 2
        && manifest.contains_key("browser_action")
        && manifest.contains_key("page_action")
    {
        reasons.insert(
            "Separate Firefox browser_action and page_action cannot both map to one Chromium action.".into(),
        );
    }
    let action = manifest
        .remove("browser_action")
        .or_else(|| manifest.remove("page_action"));
    if !manifest.contains_key("action")
        && let Some(action) = action
    {
        manifest.insert("action".into(), action);
    }
    for key in ["options_ui", "action"] {
        if let Some(Value::Object(part)) = manifest.get_mut(key) {
            part.remove("browser_style");
        }
    }
    let input = files.clone();
    if input.contains_key(SHIM) || input.contains_key(WORKER) {
        reasons.insert("The add-on uses reserved compatibility script names.".into());
    }
    for (path, data) in &input {
        if !matches!(ext_of(path).as_str(), "js" | "mjs" | "html" | "htm") {
            continue;
        }
        let Ok(script) = std::str::from_utf8(data) else {
            reasons.insert(format!("Add-on script {path} is not UTF-8."));
            continue;
        };
        for (api, pat) in RE_UNSUPPORTED_APIS.iter() {
            if pat.is_match(script) {
                reasons.insert(format!(
                    "Firefox API {api} in {path} is unsupported or differs from Chromium."
                ));
            }
        }
        if RE_GENERATED.is_match(script) {
            reasons.insert(format!(
                "Dynamic API access or generated code in {path} cannot be checked by the compatibility adapter."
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
    files.insert(SHIM.into(), SHIM_SOURCE.as_bytes().to_vec());
    if let Some(Value::Object(bg)) = manifest.get("background").cloned() {
        if bg.contains_key("page")
            || (version == 2 && bg.get("persistent").and_then(Value::as_bool) != Some(false))
        {
            reasons.insert(
                "Firefox persistent or HTML background pages need a manual service worker port."
                    .into(),
            );
        }
        let scripts = strings(bg.get("scripts")).unwrap_or_default();
        let worker = bg
            .get("service_worker")
            .and_then(Value::as_str)
            .map(String::from);
        if scripts.is_empty() && worker.is_none() {
            reasons.insert("The Firefox background definition has no supported scripts.".into());
        } else if !scripts.is_empty() && worker.is_some() {
            reasons.insert("The Firefox background mixes scripts with a service worker.".into());
        }
        let base = worker
            .as_deref()
            .and_then(|w| w.rsplit_once('/'))
            .map(|(dir, _)| dir.to_owned())
            .unwrap_or_default();
        let roots: Vec<_> = scripts.iter().cloned().chain(worker.clone()).collect();
        for script in background_dependencies(&roots, &base, &input, &mut reasons) {
            let code = input
                .get(&script)
                .filter(|_| safe_path(&script))
                .and_then(|d| std::str::from_utf8(d).ok());
            match code {
                None => {
                    reasons.insert(format!(
                        "Firefox background script {script} is missing or unsafe."
                    ));
                }
                Some(c) if RE_PAGE_APIS.is_match(c) => {
                    reasons.insert(format!(
                        "Firefox background script {script} uses DOM or persistent page APIs unavailable in service workers."
                    ));
                }
                Some(_) => {}
            }
        }
        if bg.get("type").and_then(Value::as_str) == Some("module") {
            reasons
                .insert("Firefox module backgrounds require a manual service worker port.".into());
        }
        if let Some(worker) = worker {
            if let Some(data) = input.get(&worker) {
                let mut prefixed =
                    format!("importScripts({});\n", quoted(&relative_shim(&worker))).into_bytes();
                prefixed.extend_from_slice(data);
                files.insert(worker.clone(), prefixed);
            }
            manifest.insert("background".into(), json!({"service_worker": worker}));
        } else {
            let imports: Vec<_> = std::iter::once(SHIM.to_owned())
                .chain(scripts)
                .map(|s| quoted(&s))
                .collect();
            files.insert(
                WORKER.into(),
                format!("importScripts({});\n", imports.join(",")).into_bytes(),
            );
            manifest.insert("background".into(), json!({"service_worker": WORKER}));
        }
    }
    if let Some(Value::Array(scripts)) = manifest.get_mut("content_scripts") {
        for entry in scripts {
            if let Some(js) = strings(entry.get("js")).filter(|js| !js.is_empty()) {
                entry["js"] = json!(
                    std::iter::once(SHIM.to_owned())
                        .chain(js)
                        .collect::<Vec<_>>()
                );
            }
        }
    }
    let mut entry_pages: HashSet<String> = manifest
        .get("chrome_url_overrides")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|o| o.values().filter_map(Value::as_str).map(String::from))
        .collect();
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
    for (path, data) in &input {
        if !matches!(ext_of(path).as_str(), "html" | "htm") {
            continue;
        }
        let Ok(html) = std::str::from_utf8(data) else {
            continue;
        };
        let mut html = html.to_owned();
        match RE_HEAD.find(&html).map(|m| m.end()) {
            Some(at) => html.insert_str(
                at,
                &format!("<script src=\"{}\"></script>", relative_shim(path)),
            ),
            None if entry_pages.contains(path) => {
                reasons.insert(format!(
                    "Extension page {path} has no head element for safe compatibility script injection."
                ));
            }
            None => {}
        }
        files.insert(path.clone(), html.into_bytes());
    }
    if !reasons.is_empty() {
        return Err(Refusal::Unsupported(reasons.into_iter().collect()));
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

fn background_dependencies(
    roots: &[String],
    base: &str,
    files: &BTreeMap<String, Vec<u8>>,
    reasons: &mut BTreeSet<String>,
) -> BTreeSet<String> {
    let mut pending = roots.to_vec();
    let mut checked = BTreeSet::new();
    while let Some(path) = pending.pop() {
        if !checked.insert(path.clone()) {
            continue;
        }
        let Some(script) = files.get(&path).and_then(|d| std::str::from_utf8(d).ok()) else {
            continue;
        };
        for call in RE_IMPORT_CALLS.captures_iter(script) {
            for arg in call[1].split(',') {
                let Some(imported) = RE_LITERAL.captures(arg).map(|c| c[1].to_owned()) else {
                    reasons.insert(format!(
                        "Dynamic background script imports in {path} cannot be checked."
                    ));
                    continue;
                };
                if imported.contains([':', '?', '#']) {
                    reasons.insert(format!(
                        "External or dynamic background script import {imported} is unsupported."
                    ));
                    continue;
                }
                let from = if imported.starts_with('/') { "" } else { base };
                let mut parts = Vec::new();
                for part in from.split('/').chain(imported.split('/')) {
                    match part {
                        "" | "." => {}
                        ".." => {
                            parts.pop();
                        }
                        p => parts.push(p),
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

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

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
        let items = list(&profile, false);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["name"], "Local");
        assert_eq!(items[0]["pinned"], true);
        assert_eq!(items[0]["enabled"], false);
        assert!(items[0].get("webStoreUrl").is_none());
        assert_eq!(items[1]["name"], "Store One");
        assert_eq!(items[1]["webStoreUrl"], format!("{STORE}{store}"));

        let copied = prepare(&profile, false, &local, &dir.path().join("out")).unwrap();
        assert!(copied.join("manifest.json").is_file());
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
        let items = list(&profile, true);
        let find = |id: &str| items.iter().find(|e| e["id"] == id).unwrap();
        assert_eq!(items.len(), 3);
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
        assert!(
            std::fs::read_to_string(copied.join("p.html"))
                .unwrap()
                .contains(&format!("<head><script src=\"{SHIM}\"></script>"))
        );
        assert!(prepare(&profile, true, "bad@x", &dir.path().join("out")).is_err());
    }

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../packages/import/fixtures")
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
