//! Windows/Linux browser discovery, platform secret unlocking, and whole-profile reading for the import window.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::browsers::BROWSERS;
pub use crate::browsers::Family;
use crate::dto::{
    BrowserSource, EnginePassword, ProfileSuggestion, ReadResult, Space, Warning, now_ms, to_value,
};
use crate::failure::Result;
use crate::{Cancel, DiscoveryOptions, Failure, HistoryOptions, Plain, Secrets, Unlock};

/// A browser's data folder on this desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub root: PathBuf,
    pub family: Family,
    pub root_is_profile: bool,
    pub root_id: &'static str,
    pub product: &'static str,
}

impl Source {
    fn firefox(&self) -> bool {
        self.family == Family::Firefox
    }

    fn arc_sidebar(&self) -> Option<PathBuf> {
        (self.family == Family::Arc)
            .then(|| self.root.parent().map(|p| p.join("StorableSidebar.json")))
            .flatten()
    }

    pub fn profiles(&self) -> Vec<Value> {
        let sidebar = self.arc_sidebar();
        let options = DiscoveryOptions {
            firefox: self.firefox(),
            root_is_profile: self.root_is_profile,
            root_id: self.root_id,
            chromium_cookies: false,
            arc_sidebar: sidebar.as_deref(),
        };
        match crate::profiles(&self.root, &options) {
            Value::Array(list) => list,
            _ => Vec::new(),
        }
    }
}

/// Windows's browsers, from %LOCALAPPDATA% and %APPDATA%.
pub fn windows_sources(local: Option<&Path>, roaming: Option<&Path>) -> Vec<Source> {
    let mk = |id: &str, name: &str, root: PathBuf, family, root_is_profile, product| Source {
        id: id.into(),
        name: name.into(),
        root,
        family,
        root_is_profile,
        root_id: "Default",
        product,
    };
    let mut out = Vec::new();
    if let Some(local) = local {
        for b in BROWSERS {
            if let Some(dir) = b.win_local {
                out.push(mk(
                    b.id,
                    b.name,
                    local.join(dir).join("User Data"),
                    b.family,
                    b.root_is_profile,
                    b.product,
                ));
            }
        }
    }
    if let Some(roaming) = roaming {
        for b in BROWSERS {
            if let Some(dir) = b.win_roaming {
                out.push(mk(
                    b.id,
                    b.name,
                    roaming.join(dir),
                    b.family,
                    b.root_is_profile,
                    b.product,
                ));
            }
        }
    }
    if let Some(local) = local {
        let mut pkgs: Vec<PathBuf> = std::fs::read_dir(local.join("Packages"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("TheBrowserCompany.Arc_"))
            })
            .collect();
        pkgs.sort();
        for pkg in pkgs {
            out.push(mk(
                "arc",
                "Arc",
                pkg.join("LocalCache/Local/Arc/User Data"),
                Family::Arc,
                false,
                "arc",
            ));
        }
    }
    out.retain(|s| s.root.is_dir());
    out
}

const NON_ID: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_');

fn encode(value: &str) -> String {
    utf8_percent_encode(value, NON_ID)
        .map(|part| {
            if part.starts_with('%') {
                part.to_ascii_lowercase()
            } else {
                part.to_owned()
            }
        })
        .collect()
}

/// Linux's browsers in XDG, Snap and Flatpak folders, each data folder once.
pub fn linux_sources(home: &Path, config: Option<&Path>) -> Vec<Source> {
    if !home.is_absolute() {
        return Vec::new();
    }
    let config = config
        .filter(|c| c.is_absolute())
        .map_or_else(|| home.join(".config"), Path::to_path_buf);
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    let mut add = |id: String,
                   name: String,
                   root: PathBuf,
                   product: &'static str,
                   family,
                   root_is_profile| {
        if let Ok(root) = root.canonicalize()
            && root.is_dir()
            && seen.insert(root.clone())
        {
            out.push(Source {
                id,
                name,
                root,
                family,
                root_is_profile,
                root_id: "Root",
                product,
            });
        }
    };
    let linux_chromiums = || BROWSERS.iter().filter_map(|b| Some((b, b.linux_xdg?)));
    for (b, folder) in linux_chromiums() {
        add(
            b.id.into(),
            b.name.into(),
            config.join(folder),
            b.product,
            Family::Chromium,
            b.root_is_profile,
        );
    }
    add(
        "chromium:snap".into(),
        "Chromium (Snap)".into(),
        home.join("snap/chromium/common/chromium"),
        "chromium",
        Family::Chromium,
        false,
    );
    for (id, name, root, product) in [
        (
            "firefox",
            "Firefox",
            home.join(".mozilla/firefox"),
            "firefox",
        ),
        (
            "firefox:xdg",
            "Firefox (XDG)",
            config.join("mozilla/firefox"),
            "firefox",
        ),
        (
            "firefox:snap",
            "Firefox (Snap)",
            home.join("snap/firefox/common/.mozilla/firefox"),
            "firefox",
        ),
        ("zen", "Zen", config.join("zen"), "zen"),
        ("zen:legacy", "Zen (legacy)", home.join(".zen"), "zen"),
    ] {
        add(
            id.into(),
            name.into(),
            root,
            product,
            Family::Firefox,
            false,
        );
    }
    let mut apps: Vec<PathBuf> = std::fs::read_dir(home.join(".var/app"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    apps.sort();
    for app in apps {
        let app_id = app
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let key = encode(&app_id);
        for (b, folder) in linux_chromiums() {
            add(
                format!("{}:flatpak:{key}", b.id),
                format!("{} (Flatpak: {app_id})", b.name),
                app.join("config").join(folder),
                b.product,
                Family::Chromium,
                b.root_is_profile,
            );
        }
        if app_id == "org.mozilla.firefox" {
            add(
                format!("firefox:flatpak:{key}"),
                "Firefox (Flatpak)".into(),
                app.join(".mozilla/firefox"),
                "firefox",
                Family::Firefox,
                false,
            );
            add(
                format!("firefox:flatpak:{key}:xdg"),
                "Firefox (Flatpak XDG)".into(),
                app.join("config/mozilla/firefox"),
                "firefox",
                Family::Firefox,
                false,
            );
        } else if app_id == "app.zen_browser.zen" {
            for suffix in ["config/zen", ".zen", "zen"] {
                add(
                    format!("zen:flatpak:{key}:{}", encode(suffix)),
                    format!("Zen (Flatpak: {suffix})"),
                    app.join(suffix),
                    "zen",
                    Family::Firefox,
                    false,
                );
            }
        }
    }
    out
}

/// The import window's browser list: each source with profiles, Chromium extensions counted in.
pub fn list(sources: &[Source]) -> Vec<Value> {
    sources
        .iter()
        .filter_map(|source| {
            let mut profiles = source.profiles();
            if profiles.is_empty() {
                return None;
            }
            if !source.firefox() {
                for profile in &mut profiles {
                    let path = PathBuf::from(profile["path"].as_str().unwrap_or_default());
                    if !extensions(&path, false).is_empty()
                        && let Some(avail) = profile["available"].as_array_mut()
                    {
                        avail.push(json!("extensions"));
                    }
                }
            }
            Some(to_value(BrowserSource {
                id: source.id.clone(),
                name: source.name.clone(),
                family: source.family.name(),
                app_path: None,
                requires_export: false,
                needs_keychain: !source.firefox(),
                needs_full_disk_access: None,
                profiles,
            }))
        })
        .collect()
}

/// A source's profile by id.
pub fn resolve<'a>(sources: &'a [Source], id: &str, profile: &str) -> Result<(&'a Source, Value)> {
    sources
        .iter()
        .filter(|s| s.id == id)
        .find_map(|source| {
            let found = source
                .profiles()
                .into_iter()
                .find(|p| p["id"].as_str() == Some(profile) && p["path"].is_string())?;
            Some((source, found))
        })
        .ok_or_else(|| Failure::new("notFound", "The browser profile is no longer available"))
}

pub enum Unlocked {
    Firefox(Zeroizing<String>),
    Chromium(Plain),
}

#[cfg(windows)]
pub fn windows_key(root: &Path) -> Result<Plain> {
    use base64::Engine;
    #[derive(serde::Deserialize)]
    struct State {
        #[serde(default)]
        os_crypt: OsCrypt,
    }
    #[derive(Default, serde::Deserialize)]
    struct OsCrypt {
        #[serde(default)]
        encrypted_key: String,
    }
    let state: State = std::fs::read(root.join("Local State"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or_else(|| Failure::new("notFound", "Source file is unavailable"))?;
    let encrypted = base64::engine::general_purpose::STANDARD
        .decode(&state.os_crypt.encrypted_key)
        .map_err(|_| Failure::new("format", "Invalid base64"))?;
    let sealed = encrypted.strip_prefix(b"DPAPI").ok_or_else(|| {
        Failure::new(
            "appBound",
            "The browser does not expose a DPAPI key. Export passwords as CSV",
        )
    })?;
    match dpapi(sealed) {
        Some(key) if key.len() == 32 => Ok(key),
        Some(_) => Err(Failure::new(
            "locked",
            "The browser key has an unexpected length",
        )),
        None => Err(Failure::new(
            "locked",
            "Windows could not open the browser key",
        )),
    }
}

#[cfg(windows)]
fn dpapi(sealed: &[u8]) -> Option<Plain> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptUnprotectData};
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(sealed.len()).ok()?,
        pbData: sealed.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: valid input/output blobs; Windows allocates output which we copy, wipe, and LocalFree.
    unsafe {
        if CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            &mut output,
        ) == 0
            || output.pbData.is_null()
        {
            return None;
        }
        let bytes = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let plain = Zeroizing::new(bytes.to_vec());
        zeroize::Zeroize::zeroize(bytes);
        LocalFree(output.pbData.cast());
        Some(plain)
    }
}

#[cfg(not(windows))]
fn dpapi(_: &[u8]) -> Option<Plain> {
    None
}

pub fn open_windows(value: &[u8], key: Option<&[u8]>) -> Option<Plain> {
    use aes_gcm::aead::{Aead, KeyInit};
    if value.starts_with(b"v10") || value.starts_with(b"v11") {
        let key = key.filter(|k| k.len() == 32)?;
        if value.len() < 31 {
            return None;
        }
        let cipher = aes_gcm::Aes256Gcm::new_from_slice(key).ok()?;
        let nonce = aes_gcm::Nonce::try_from(&value[3..15]).ok()?;
        return cipher
            .decrypt(&nonce, &value[15..])
            .ok()
            .map(Zeroizing::new);
    }
    dpapi(value)
}

const LINUX_V10_KEY: [u8; 16] = [
    0xfd, 0x62, 0x1f, 0xe5, 0xa2, 0xb4, 0x02, 0x53, 0x9d, 0xfa, 0x14, 0x7c, 0xa9, 0x27, 0x27, 0x78,
];

pub fn linux_key(password: &[u8]) -> Plain {
    crate::crypto::pbkdf2_sha1(password, b"saltysalt", 1, 16)
}

pub fn mac_key(secret: &[u8]) -> Plain {
    crate::crypto::pbkdf2_sha1(secret, b"saltysalt", 1003, 16)
}

pub fn open_linux(value: &[u8], v11: Option<&[u8]>) -> Option<Plain> {
    let (body, key) = match value.split_at_checked(3)? {
        (b"v10", body) => (body, &LINUX_V10_KEY[..]),
        (b"v11", body) => (body, v11?),
        _ => return None,
    };
    crate::crypto::cbc(body, key).map(Zeroizing::new)
}

pub fn linux_safe_storage(product: &str) -> Result<(&'static str, &'static str, &'static str)> {
    Ok(match product {
        "chrome" | "vivaldi" => ("chrome", "Chrome Keys", "Chrome Safe Storage"),
        "chromium" | "edge" | "opera" | "helium" => {
            ("chromium", "Chromium Keys", "Chromium Safe Storage")
        }
        "brave" => ("brave", "Brave Keys", "Brave Safe Storage"),
        _ => {
            return Err(Failure::new(
                "unsupported",
                "Unknown Linux browser secret identity",
            ));
        }
    })
}

/// Bay's own saved passwords in an engine profile, for phone sync.
pub fn engine_passwords(
    profile: &Path,
    unlock: &mut Unlock<'_>,
    cancel: Cancel<'_>,
) -> Result<Value> {
    let mut present = false;
    for name in ["Login Data", "Login Data For Account"] {
        present |= profile.join(name).try_exists().map_err(|e| {
            Failure::new(
                "unreadable",
                format!("Couldn't inspect saved passwords: {e}"),
            )
        })?;
    }
    if !present {
        return Ok(json!([]));
    }
    let mut answer = crate::chromium_logins(profile, unlock, cancel)?;
    if answer["blocked"].as_i64().unwrap_or(0) > 0 {
        crate::wipe(&mut answer);
        return Ok(Value::Null);
    }
    let mut items = answer["credentials"].take();
    let passwords: Vec<EnginePassword> = items
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter(|item| item["httpAuth"] != true)
        .map(|item| {
            let take_str = |v: &mut Value| match v.take() {
                Value::String(s) => s,
                _ => String::new(),
            };
            let url = take_str(&mut item["url"]);
            let origin = item
                .get("realm")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| url.clone());
            EnginePassword {
                origin,
                url,
                username: take_str(&mut item["username"]),
                password: take_str(&mut item["password"]),
                created: item.get("created").and_then(Value::as_f64).unwrap_or(0.0),
            }
        })
        .collect();
    crate::wipe(&mut items);
    Ok(to_value(passwords))
}

/// Batches at most `size` cookies without splitting a domain.
pub fn cookie_batches(cookies: &[Value], size: usize) -> Result<Vec<Vec<&Value>>> {
    let mut order = Vec::new();
    let mut by_domain: HashMap<String, Vec<&Value>> = HashMap::new();
    for cookie in cookies {
        let domain = cookie["domain"].as_str().unwrap_or_default().to_lowercase();
        if !by_domain.contains_key(&domain) {
            order.push(domain.clone());
        }
        by_domain.entry(domain).or_default().push(cookie);
    }
    let (mut batches, mut current) = (Vec::new(), Vec::new());
    for domain in order {
        let group = by_domain.remove(&domain).unwrap_or_default();
        if group.len() > size {
            return Err(Failure::new(
                "tooLarge",
                format!(
                    "A site's {} cookies exceed the import limit of {size}",
                    group.len()
                ),
            ));
        }
        if !current.is_empty() && current.len() + group.len() > size {
            batches.push(std::mem::take(&mut current));
        }
        current.extend(group);
    }
    if !current.is_empty() {
        batches.push(current);
    }
    Ok(batches)
}

/// Cookie values, addresses and card numbers kept apart for the engine, wiped on drop.
#[derive(Default)]
pub struct Sensitive {
    pub cookies: Vec<Value>,
    pub addresses: Vec<Value>,
    pub cards: Vec<Value>,
    pub dropped_cookies: usize,
}

impl Sensitive {
    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty() && self.addresses.is_empty() && self.cards.is_empty()
    }
}

impl Drop for Sensitive {
    fn drop(&mut self) {
        for list in [&mut self.cookies, &mut self.addresses, &mut self.cards] {
            list.iter_mut().for_each(crate::wipe);
        }
    }
}

fn take_array(value: &mut Value, key: &str) -> Vec<Value> {
    match value.get_mut(key).map(Value::take) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

fn tabs_of(spaces: &[Space]) -> Value {
    to_value(spaces.iter().flat_map(|s| &s.tabs).collect::<Vec<_>>())
}

/// Extensions a profile can import here.
pub fn extensions(path: &Path, firefox: bool) -> Vec<Value> {
    let mut list = crate::extensions::list(path, firefox);
    if !cfg!(target_os = "macos") {
        list.retain(|e| {
            e["source"] == "chromium" && e["webStoreUrl"].is_string() && e["enabled"] == true
        });
    }
    list
}

fn count(n: i64, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn mk_unlock<'a>(key: Option<&[u8]>, open: crate::Opener<'a>) -> Unlock<'a> {
    if cfg!(target_os = "macos") {
        Unlock {
            key: key.map(|k| Zeroizing::new(k.to_vec())),
            unsealed_is_plain: true,
            opener: None,
        }
    } else {
        Unlock {
            key: None,
            unsealed_is_plain: false,
            opener: Some(open),
        }
    }
}

fn with_values(
    read: impl FnOnce(&mut Secrets<'_>) -> Result<Value>,
) -> Result<(Value, Vec<Value>, usize)> {
    let mut values: Vec<Plain> = Vec::new();
    let mut sink = |plain: &[u8]| {
        values.push(Zeroizing::new(plain.to_vec()));
        values.len() - 1
    };
    let mut answer = read(&mut Secrets(Some(&mut sink)))?;
    let mut dropped = 0;
    let cookies = take_array(&mut answer, "cookies")
        .into_iter()
        .filter_map(|mut cookie| {
            let val = values.get(cookie["value"]["secret"].as_u64()? as usize)?;
            match std::str::from_utf8(val) {
                Ok(text) => {
                    cookie["value"] = json!(text);
                    Some(cookie)
                }
                Err(_) => {
                    dropped += 1;
                    None
                }
            }
        })
        .collect();
    Ok((answer, cookies, dropped))
}

/// One profile's `kinds` read for the import window, with engine-bound secrets kept apart.
pub fn read(
    source: &Source,
    profile: &Value,
    kinds: &[String],
    space_ids: Option<&[Value]>,
    unlocked: Option<&Unlocked>,
    cancel: Cancel<'_>,
) -> Result<(Value, Sensitive)> {
    let mac = cfg!(target_os = "macos");
    let profile_id = profile["id"].as_str().unwrap_or_default();
    let path = &PathBuf::from(profile["path"].as_str().unwrap_or_default());
    let mut result = ReadResult {
        browser_id: source.id.clone(),
        profile_id: profile_id.into(),
        profile: ProfileSuggestion {
            name: profile["name"].clone(),
            color: profile
                .get("color")
                .and_then(Value::as_str)
                .map(str::to_owned),
            avatar_path: profile
                .get("avatarPath")
                .and_then(Value::as_str)
                .map(str::to_owned),
        },
        history: json!([]),
        tabs: json!([]),
        tab_groups: json!([]),
        credentials: json!([]),
        spaces: json!([]),
        favorites: json!([]),
        ..ReadResult::default()
    };
    let mut sensitive = Sensitive::default();
    let key = match unlocked {
        Some(Unlocked::Chromium(k)) => Some(k.as_slice()),
        _ => None,
    };
    let mut open = |v: &[u8]| {
        if cfg!(windows) {
            open_windows(v, key)
        } else {
            open_linux(v, key)
        }
    };
    let locked =
        |what: &str| Failure::new("locked", format!("Unlock {} to import {what}", source.name));
    let wants = |k: &str| kinds.iter().any(|x| x == k);

    for kind in kinds {
        cancel.check()?;
        let mut notes: Vec<(&str, String)> = Vec::new();
        let mut failed = false;
        let step: Result<()> = (|| {
            match kind.as_str() {
                "bookmarks" => {
                    result.bookmarks = Some(if source.firefox() {
                        crate::firefox_bookmarks(path, cancel)?
                    } else {
                        crate::chromium_bookmarks(path)?
                    });
                }
                "history" => {
                    let (entries, total) = crate::history(
                        path,
                        source.firefox(),
                        &HistoryOptions::default(),
                        &mut |_| {},
                        cancel,
                    )?;
                    result.history = entries;
                    result.history_count = total;
                }
                "spaces" | "pinnedTabs" | "tabs" | "favorites" if source.family == Family::Arc => {
                    let sidebar_path = source.arc_sidebar().unwrap_or_default();
                    if !sidebar_path.exists() {
                        return Err(Failure::new("notFound", "No Arc sidebar data"));
                    }
                    let sidebar = crate::arc::arc_sidebar_data(&sidebar_path)?;
                    if kind == "favorites" {
                        result.favorites = sidebar
                            .favorites
                            .get(profile_id)
                            .map(to_value)
                            .unwrap_or_else(|| json!([]));
                        return Ok(());
                    }
                    let spaces: Vec<Space> = sidebar
                        .spaces
                        .into_iter()
                        .filter(|s| s.profile_id == profile_id)
                        .filter(|s| {
                            space_ids.is_none_or(|ids| {
                                ids.iter().any(|id| id.as_str() == Some(s.id.as_str()))
                            })
                        })
                        .map(|mut s| {
                            if !wants("pinnedTabs") {
                                s.pinned.clear();
                            }
                            if !wants("tabs") {
                                s.tabs.clear();
                            }
                            s
                        })
                        .collect();
                    if kind == "tabs" {
                        result.tabs = tabs_of(&spaces);
                    }
                    result.spaces = to_value(spaces);
                }
                "tabs" => {
                    let spaces = if source.product == "zen" {
                        crate::sessions::zen_spaces_list(path, profile_id)?
                    } else {
                        Vec::new()
                    };
                    if !spaces.is_empty() {
                        result.tabs = tabs_of(&spaces);
                        result.spaces = to_value(spaces);
                    } else {
                        let mut tabs = if source.firefox() {
                            crate::firefox_tabs(path, cancel)?
                        } else {
                            crate::chromium_tabs(path, cancel, key, mac)?
                        };
                        result.tabs = tabs["tabs"].take();
                        result.tab_groups = tabs["groups"].take();
                    }
                }
                "passwords" if source.firefox() => {
                    let primary = match unlocked {
                        Some(Unlocked::Firefox(pw)) => pw.as_str(),
                        _ => "",
                    };
                    result.credentials = match crate::firefox_logins(path, primary, cancel) {
                        Err(e) if e.code == "locked" && !primary.is_empty() => {
                            crate::firefox_logins(path, "", cancel)?
                        }
                        other => other?,
                    };
                }
                "passwords" => {
                    if mac && key.is_none() {
                        return Err(locked("passwords"));
                    }
                    let mut answer =
                        crate::chromium_logins(path, &mut mk_unlock(key, &mut open), cancel)?;
                    let blocked = answer["blocked"].as_i64().unwrap_or(0);
                    result.credentials = answer["credentials"].take();
                    let none = result.credentials.as_array().is_none_or(Vec::is_empty);
                    if blocked > 0 && mac {
                        notes.push((
                            "undecryptable",
                            format!("{} couldn't be decrypted", count(blocked, "password")),
                        ));
                        if none {
                            return Err(Failure::new(
                                "locked",
                                format!("The {} key didn't decrypt any passwords", source.name),
                            ));
                        }
                    } else if blocked > 0 {
                        failed = none;
                        notes.push((
                            "passwordExportRequired",
                            format!(
                                "{blocked} passwords are protected by the source browser. Export its password CSV and import that file"
                            ),
                        ));
                    }
                }
                "extensions" => result.extensions = Some(extensions(path, source.firefox())),
                "autofill" if !source.firefox() => {
                    let mut answer = crate::chromium_autofill(
                        path,
                        &mut mk_unlock(key, &mut open),
                        &mut Secrets(None),
                        cancel,
                    )?;
                    sensitive.addresses = take_array(&mut answer, "addresses");
                    sensitive.cards = take_array(&mut answer, "cards");
                    let blocked = answer["blocked"].as_i64().unwrap_or(0);
                    let held = answer["locked"].as_i64().unwrap_or(0);
                    if mac && held > 0 {
                        notes.push((
                            "locked",
                            format!(
                                "Unlock {} to import {}",
                                source.name,
                                count(held, "saved card")
                            ),
                        ));
                    }
                    if mac && blocked > 0 {
                        notes.push((
                            "undecryptable",
                            format!("{} couldn't be decrypted", count(blocked, "card")),
                        ));
                    } else if blocked > 0 {
                        notes.push((
                            "appBound",
                            "Protected payment cards were skipped. Their source browser must export them".into(),
                        ));
                    }
                    crate::wipe(&mut answer);
                }
                "cookies" if source.firefox() => {
                    let database = path.join("cookies.sqlite");
                    if !database.exists() {
                        return Err(Failure::new("notFound", "No cookies in this profile"));
                    }
                    let (answer, cookies, dropped) =
                        with_values(|s| crate::firefox_cookies(&database, s, now_ms(), cancel))?;
                    sensitive.cookies = cookies;
                    sensitive.dropped_cookies += dropped;
                    let skipped = answer["skipped"].as_i64().unwrap_or(0);
                    if skipped > 0 {
                        notes.push((
                            "skipped",
                            format!(
                                "{} from containers or private windows weren't imported",
                                count(skipped, "cookie")
                            ),
                        ));
                    }
                }
                "cookies" if mac => {
                    if key.is_none() {
                        return Err(locked("cookies"));
                    }
                    let database = ["Network/Cookies", "Cookies"]
                        .into_iter()
                        .map(|n| path.join(n))
                        .find(|f| f.exists())
                        .ok_or_else(|| Failure::new("notFound", "No cookies in this profile"))?;
                    let (answer, cookies, dropped) = with_values(|s| {
                        crate::chromium_cookies(
                            &database,
                            &mut mk_unlock(key, &mut open),
                            s,
                            now_ms(),
                            cancel,
                        )
                    })?;
                    sensitive.cookies = cookies;
                    sensitive.dropped_cookies += dropped;
                    let blocked = answer["blocked"].as_i64().unwrap_or(0);
                    if blocked > 0 {
                        notes.push((
                            "undecryptable",
                            format!("{} couldn't be decrypted", count(blocked, "cookie")),
                        ));
                    }
                }
                "cookies" => {
                    return Err(Failure::new(
                        "unsupported",
                        "Chromium cookies stay protected by their source browser. Sign in again in Bay",
                    ));
                }
                _ => {
                    return Err(Failure::new(
                        "unsupported",
                        "This import kind is unavailable for this browser",
                    ));
                }
            }
            Ok(())
        })();
        match step {
            Err(e) if e.code == "cancelled" => return Err(e),
            Err(e) if e.code == "notFound" => notes.push(("empty", e.message)),
            Err(e) => {
                failed = true;
                notes.push((e.code, e.message));
            }
            Ok(()) => {}
        }
        if failed {
            result.failed.push(kind.clone());
        }
        for (code, message) in notes {
            result.warnings.push(Warning {
                kind: Some(kind.clone()),
                code: code.into(),
                message,
            });
        }
    }
    cancel.check()?;
    result.cookie_count = sensitive.cookies.len();
    result.address_count = sensitive.addresses.len();
    result.card_count = sensitive.cards.len();
    Ok((to_value(result), sensitive))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn linux_sources_find_xdg_snap_and_flatpak_folders_once() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        for p in [
            ".config/google-chrome",
            ".config/opera",
            ".mozilla/firefox",
            ".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser",
            ".var/app/app.zen_browser.zen/.zen",
        ] {
            std::fs::create_dir_all(home.join(p)).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            home.join(".config/google-chrome"),
            home.join(".config/google-chrome-beta"),
        )
        .unwrap();
        let found: Vec<(String, &str, bool)> = linux_sources(&home, None)
            .into_iter()
            .map(|s| (s.id, s.product, s.root_is_profile))
            .collect();
        assert_eq!(
            found,
            [
                ("chrome".into(), "chrome", false),
                ("opera".into(), "opera", true),
                ("firefox".into(), "firefox", false),
                (
                    "zen:flatpak:app%2ezen_browser%2ezen:%2ezen".into(),
                    "zen",
                    false
                ),
                ("brave:flatpak:com%2ebrave%2eBrowser".into(), "brave", false),
            ]
        );
        assert!(linux_sources(Path::new("relative"), None).is_empty());
    }

    #[test]
    fn windows_sources_need_their_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (local, roaming) = (dir.path().join("Local"), dir.path().join("Roaming"));
        std::fs::create_dir_all(local.join("Microsoft/Edge/User Data")).unwrap();
        std::fs::create_dir_all(
            local.join("Packages/TheBrowserCompany.Arc_ttt/LocalCache/Local/Arc/User Data"),
        )
        .unwrap();
        std::fs::create_dir_all(roaming.join("Opera Software/Opera Stable")).unwrap();
        let found: Vec<_> = windows_sources(Some(&local), Some(&roaming))
            .into_iter()
            .map(|s| (s.id, s.root_is_profile, s.family))
            .collect();
        assert_eq!(
            found,
            [
                ("edge".into(), false, Family::Chromium),
                ("opera".into(), true, Family::Chromium),
                ("arc".into(), false, Family::Arc),
            ]
        );
    }

    #[test]
    fn sealed_values_open_with_their_platform_keys() {
        use aes_gcm::aead::{Aead, KeyInit};
        let (key, nonce) = ([5u8; 32], [9u8; 12]);
        let cipher = aes_gcm::Aes256Gcm::new_from_slice(&key).unwrap();
        let mut sealed = b"v10".to_vec();
        sealed.extend_from_slice(&nonce);
        sealed.extend(
            cipher
                .encrypt(
                    &aes_gcm::Nonce::try_from(&nonce[..]).unwrap(),
                    &b"secret"[..],
                )
                .unwrap(),
        );
        assert_eq!(
            open_windows(&sealed, Some(&key))
                .as_deref()
                .map(Vec::as_slice),
            Some(&b"secret"[..])
        );
        assert!(open_windows(&sealed, Some(&[6u8; 32])).is_none());
        assert!(open_windows(&sealed, None).is_none());
        assert_eq!(linux_key(b"peanuts").as_slice(), LINUX_V10_KEY);
        assert_eq!(
            mac_key(b"mock_password").as_slice(),
            [
                0xaf, 0x0f, 0x76, 0x2a, 0xaf, 0x6d, 0x7d, 0x11, 0x58, 0x1b, 0x7a, 0xa8, 0xce, 0x72,
                0x18, 0xde
            ]
        );
        assert!(open_linux(b"v11\x00", None).is_none());
        assert!(open_linux(b"v20whatever", Some(&[0; 16])).is_none());
        assert_eq!(linux_safe_storage("vivaldi").unwrap().0, "chrome");
        assert!(linux_safe_storage("firefox").is_err());
    }

    #[test]
    fn a_profile_reads_each_kind_and_lists_what_failed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("chrome");
        put(
            &root.join("Default/Bookmarks"),
            r#"{"roots": {"bookmark_bar": {"type": "folder", "name": "Bar", "children": [{"type": "url", "name": "A", "url": "https://a.example/"}]}}}"#,
        );
        put(
            &root.join("Local State"),
            r#"{"profile": {"info_cache": {"Default": {"name": "Person 1"}}}}"#,
        );
        let source = Source {
            id: "chrome".into(),
            name: "Google Chrome".into(),
            root,
            family: Family::Chromium,
            root_is_profile: false,
            root_id: "Default",
            product: "chrome",
        };
        let stop = AtomicBool::new(false);
        let kinds = ["bookmarks", "cookies", "history"].map(String::from);
        let (_, profile) = resolve(std::slice::from_ref(&source), "chrome", "Default").unwrap();
        assert_eq!(profile["name"], "Person 1");
        let (result, sensitive) =
            read(&source, &profile, &kinds, None, None, Cancel(&stop)).unwrap();
        assert!(sensitive.is_empty());
        assert_eq!(result["profile"]["name"], "Person 1");
        assert!(result["bookmarks"].is_object());
        assert_eq!(result["failed"], json!(["cookies"]));
        let refused = if cfg!(target_os = "macos") {
            "locked"
        } else {
            "unsupported"
        };
        assert_eq!(result["warnings"][0]["code"], refused);
        assert_eq!(result["warnings"][1]["kind"], "history");
        assert_eq!(result["warnings"][1]["code"], "empty");
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(
            read(&source, &profile, &kinds, None, None, Cancel(&stop))
                .err()
                .map(|e| e.code),
            Some("cancelled")
        );
    }

    #[test]
    fn cookie_batches_preserve_whole_domains_and_refuse_oversized_sites() {
        let cookie = |d: &str| json!({"domain": d});
        let cookies = [
            cookie("a"),
            cookie("b"),
            cookie("A"),
            cookie("b"),
            cookie("c"),
        ];
        let domains: Vec<Vec<&str>> = cookie_batches(&cookies, 4)
            .unwrap()
            .iter()
            .map(|b| b.iter().map(|c| c["domain"].as_str().unwrap()).collect())
            .collect();
        assert_eq!(domains, [vec!["a", "A", "b", "b"], vec!["c"]]);
        let mut many = vec![cookie("large.example"); 1000];
        assert_eq!(cookie_batches(&many, 1000).unwrap()[0].len(), 1000);
        many.insert(0, cookie("first.example"));
        assert_eq!(
            cookie_batches(&many, 1000)
                .unwrap()
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            [1, 1000]
        );
        many.push(cookie("large.example"));
        assert_eq!(cookie_batches(&many, 1000).unwrap_err().code, "tooLarge");
    }

    #[test]
    fn a_missing_safe_storage_key_preserves_an_encrypted_snapshot_as_null() {
        let dir = tempfile::tempdir().unwrap();
        let stop = AtomicBool::new(false);
        let mut unlock = Unlock {
            key: None,
            unsealed_is_plain: true,
            opener: None,
        };
        assert_eq!(
            engine_passwords(dir.path(), &mut unlock, Cancel(&stop)).unwrap(),
            json!([])
        );
        let db = rusqlite::Connection::open(dir.path().join("Login Data")).unwrap();
        db.execute_batch("CREATE TABLE logins (origin_url TEXT, signon_realm TEXT, username_value TEXT, password_value BLOB);").unwrap();
        assert_eq!(
            engine_passwords(dir.path(), &mut unlock, Cancel(&stop)).unwrap(),
            json!([])
        );
        db.execute(
            "INSERT INTO logins VALUES ('https://a.example/', 'https://a.example/', 'me', ?1)",
            [b"v10encrypted".as_slice()],
        )
        .unwrap();
        assert_eq!(
            engine_passwords(dir.path(), &mut unlock, Cancel(&stop)).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn engine_passwords_are_none_saved_all_opened_or_null() {
        let dir = tempfile::tempdir().unwrap();
        let stop = AtomicBool::new(false);
        let mut open = |v: &[u8]| v.strip_prefix(b"ok:").map(|p| Zeroizing::new(p.to_vec()));
        let mut unlock = Unlock {
            key: None,
            unsealed_is_plain: false,
            opener: Some(&mut open),
        };
        assert_eq!(
            engine_passwords(dir.path(), &mut unlock, Cancel(&stop)).unwrap(),
            json!([])
        );
        let db = rusqlite::Connection::open(dir.path().join("Login Data")).unwrap();
        db.execute_batch(
            "CREATE TABLE logins (origin_url TEXT, signon_realm TEXT, username_value TEXT, password_value BLOB,
               date_created INTEGER, blacklisted_by_user INTEGER, blocked_by_user INTEGER);
             INSERT INTO logins VALUES ('https://a.example/login', 'https://a.example/', 'me', CAST('ok:pw' AS BLOB), 0, 0, 0);",
        ).unwrap();
        let passwords = engine_passwords(dir.path(), &mut unlock, Cancel(&stop)).unwrap();
        assert_eq!(passwords[0]["origin"], "https://a.example/");
        assert_eq!(passwords[0]["url"], "https://a.example/login");
        assert_eq!(passwords[0]["password"], "pw");
        db.execute("INSERT INTO logins VALUES ('https://b.example/', '', 'me', CAST('v20' AS BLOB), 0, 0, 0)", []).unwrap();
        assert_eq!(
            engine_passwords(dir.path(), &mut unlock, Cancel(&stop)).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn engine_password_sync_excludes_http_auth_without_losing_matching_html_logins() {
        let profile = tempfile::tempdir().unwrap();
        let stop = AtomicBool::new(false);
        let db = rusqlite::Connection::open(profile.path().join("Login Data")).unwrap();
        db.execute_batch(
            "CREATE TABLE logins (origin_url TEXT, signon_realm TEXT, username_value TEXT, password_value BLOB, scheme INTEGER);
             INSERT INTO logins VALUES ('https://router.example/', 'https://router.example/', 'admin', CAST('fixture-basic-auth' AS BLOB), 1);
             INSERT INTO logins VALUES ('https://router.example/login', 'https://router.example/', 'admin', CAST('fixture-html' AS BLOB), 0);
             INSERT INTO logins VALUES ('https://digest.example/', 'https://digest.example/Realm', 'admin', CAST('fixture-digest-auth' AS BLOB), 2);",
        ).unwrap();
        let mut unlock = Unlock {
            key: None,
            unsealed_is_plain: true,
            opener: None,
        };
        assert_eq!(
            engine_passwords(profile.path(), &mut unlock, Cancel(&stop)).unwrap(),
            json!([{"origin": "https://router.example/", "url": "https://router.example/login", "username": "admin", "password": "fixture-html", "created": 0.0}])
        );
    }
}
