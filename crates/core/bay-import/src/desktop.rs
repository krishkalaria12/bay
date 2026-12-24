//! Where Windows's and Linux's browsers keep their data, how a profile's secrets open on each desktop, and one profile
//! read whole for the import window. macOS finds its browsers with browsers.rs and opens them with the Keychain's key.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha1::Sha1;
use zeroize::Zeroizing;

use crate::failure::Result;
use crate::{Cancel, DiscoveryOptions, Failure, HistoryOptions, Plain, Secrets, Unlock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Chromium,
    Firefox,
    Arc,
}

/// A browser's data folder on this desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub root: PathBuf,
    pub family: Family,
    /// Opera keeps its main profile in the data folder itself; this is the id it gets.
    pub root_is_profile: bool,
    pub root_id: &'static str,
    /// Which browser it is however it was installed: its Linux Safe Storage item, and "zen" for Zen's spaces.
    pub product: &'static str,
}

impl Source {
    fn firefox(&self) -> bool {
        self.family == Family::Firefox
    }

    /// Arc keeps its sidebar beside its user data.
    fn arc_sidebar(&self) -> Option<PathBuf> {
        (self.family == Family::Arc)
            .then(|| self.root.parent().map(|p| p.join("StorableSidebar.json")))
            .flatten()
    }

    /// Its profiles, the default first, each with what it has to import.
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

/// Windows's browsers, from %LOCALAPPDATA% and %APPDATA%: those with a data folder.
pub fn windows_sources(local: Option<&Path>, roaming: Option<&Path>) -> Vec<Source> {
    let source = |id: &str, name: &str, root: PathBuf, family, product| Source {
        id: id.into(),
        name: name.into(),
        root,
        family,
        root_is_profile: false,
        root_id: "Default",
        product,
    };
    let mut out = Vec::new();
    if let Some(local) = local {
        for (id, name, folder, product) in [
            ("chrome", "Google Chrome", "Google/Chrome", "chrome"),
            ("edge", "Microsoft Edge", "Microsoft/Edge", "edge"),
            ("brave", "Brave", "BraveSoftware/Brave-Browser", "brave"),
            ("vivaldi", "Vivaldi", "Vivaldi", "vivaldi"),
            ("chromium", "Chromium", "Chromium", "chromium"),
            (
                "chromeBeta",
                "Google Chrome Beta",
                "Google/Chrome Beta",
                "chrome",
            ),
            (
                "chromeDev",
                "Google Chrome Dev",
                "Google/Chrome Dev",
                "chrome",
            ),
            (
                "chromeCanary",
                "Google Chrome Canary",
                "Google/Chrome SxS",
                "chrome",
            ),
        ] {
            out.push(source(
                id,
                name,
                local.join(folder).join("User Data"),
                Family::Chromium,
                product,
            ));
        }
    }
    if let Some(roaming) = roaming {
        for (id, name, folder) in [
            ("opera", "Opera", "Opera Software/Opera Stable"),
            ("operaGX", "Opera GX", "Opera Software/Opera GX Stable"),
        ] {
            out.push(Source {
                root_is_profile: true,
                ..source(id, name, roaming.join(folder), Family::Chromium, "opera")
            });
        }
        out.push(source(
            "firefox",
            "Firefox",
            roaming.join("Mozilla/Firefox"),
            Family::Firefox,
            "firefox",
        ));
        // Zen keeps its profiles.ini beside Firefox's, in its own folder.
        out.push(source(
            "zen",
            "Zen",
            roaming.join("zen"),
            Family::Firefox,
            "zen",
        ));
    }
    if let Some(local) = local {
        let mut packages: Vec<PathBuf> = std::fs::read_dir(local.join("Packages"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("TheBrowserCompany.Arc_"))
            })
            .collect();
        packages.sort();
        for package in packages {
            out.push(source(
                "arc",
                "Arc",
                package.join("LocalCache/Local/Arc/User Data"),
                Family::Arc,
                "arc",
            ));
        }
    }
    out.retain(|s| s.root.is_dir());
    out
}

/// Percent encoding, injective unlike truncation or a hash: an app id or folder in a source id.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == b'-' || c == b'_' {
                (c as char).to_string()
            } else {
                format!("%{c:02x}")
            }
        })
        .collect()
}

/// Chrome's channel folders (chromium/src/docs/user_data_dir.md), Helium's (helium-linux 473c0f72).
const LINUX_CHROMIUMS: [(&str, &str, &str, bool); 10] = [
    ("chrome", "Google Chrome", "google-chrome", false),
    (
        "chromeBeta",
        "Google Chrome Beta",
        "google-chrome-beta",
        false,
    ),
    (
        "chromeDev",
        "Google Chrome Dev",
        "google-chrome-unstable",
        false,
    ),
    (
        "chromeCanary",
        "Google Chrome Canary",
        "google-chrome-canary",
        false,
    ),
    ("chromium", "Chromium", "chromium", false),
    ("brave", "Brave", "BraveSoftware/Brave-Browser", false),
    ("vivaldi", "Vivaldi", "vivaldi", false),
    ("opera", "Opera", "opera", true),
    ("edge", "Microsoft Edge", "microsoft-edge", false),
    ("helium", "Helium", "net.imput.helium", false),
];

/// Linux's browsers in XDG, Snap and Flatpak folders, each data folder once. `home` must be absolute: a missing HOME
/// never scans the working directory.
pub fn linux_sources(home: &Path, config: Option<&Path>) -> Vec<Source> {
    if !home.is_absolute() {
        return Vec::new();
    }
    let config = config
        .filter(|c| c.is_absolute())
        .map_or_else(|| home.join(".config"), Path::to_path_buf);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |id: String,
                   name: String,
                   root: PathBuf,
                   product: &'static str,
                   family,
                   root_is_profile| {
        let Ok(root) = root.canonicalize() else {
            return;
        };
        if root.is_dir() && seen.insert(root.clone()) {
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
    let product = |id: &'static str| {
        if id.starts_with("chrome") {
            "chrome"
        } else {
            id
        }
    };
    for (id, name, folder, root_is_profile) in LINUX_CHROMIUMS {
        add(
            id.into(),
            name.into(),
            config.join(folder),
            product(id),
            Family::Chromium,
            root_is_profile,
        );
    }
    let firefox = |id: &str, name: &str, root: PathBuf| (id.to_owned(), name.to_owned(), root);
    add(
        "chromium:snap".into(),
        "Chromium (Snap)".into(),
        home.join("snap/chromium/common/chromium"),
        "chromium",
        Family::Chromium,
        false,
    );
    for (id, name, root) in [
        firefox("firefox", "Firefox", home.join(".mozilla/firefox")),
        // Firefox 147+ uses XDG for new installations; existing ones keep .mozilla.
        firefox(
            "firefox:xdg",
            "Firefox (XDG)",
            config.join("mozilla/firefox"),
        ),
        firefox(
            "firefox:snap",
            "Firefox (Snap)",
            home.join("snap/firefox/common/.mozilla/firefox"),
        ),
    ] {
        add(id, name, root, "firefox", Family::Firefox, false);
    }
    // Zen fb80623e, nsXREDirProvider-cpp.patch: XDG plus legacy .zen.
    add(
        "zen".into(),
        "Zen".into(),
        config.join("zen"),
        "zen",
        Family::Firefox,
        false,
    );
    add(
        "zen:legacy".into(),
        "Zen (legacy)".into(),
        home.join(".zen"),
        "zen",
        Family::Firefox,
        false,
    );
    let mut apps: Vec<PathBuf> = std::fs::read_dir(home.join(".var/app"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    apps.sort();
    for app in apps {
        let app_id = app
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let key = encode(&app_id);
        for (id, name, folder, root_is_profile) in LINUX_CHROMIUMS {
            add(
                format!("{id}:flatpak:{key}"),
                format!("{name} (Flatpak: {app_id})"),
                app.join("config").join(folder),
                product(id),
                Family::Chromium,
                root_is_profile,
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
        }
        if app_id == "app.zen_browser.zen" {
            // The manifest persists .zen; Zen's FAQ also documents zen.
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

/// The import window's browser list: each source with profiles, a Chromium profile's extensions counted in.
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
                    let has = !extensions(&path, false).is_empty();
                    if has && let Some(available) = profile["available"].as_array_mut() {
                        available.push(json!("extensions"));
                    }
                }
            }
            Some(json!({
                "id": source.id,
                "name": source.name,
                "family": match source.family {
                    Family::Firefox => "firefox",
                    Family::Arc => "arc",
                    Family::Chromium => "chromium",
                },
                "requiresExport": false,
                "needsKeychain": !source.firefox(),
                "profiles": profiles,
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

/// What unlocking a browser gave: a Firefox primary password, or the Chromium key (Windows: Local State's AES-GCM
/// key; Linux: the `v11` key from the browser's Safe Storage password; macOS: the `v10` key from its Keychain item).
pub enum Unlocked {
    Firefox(Zeroizing<String>),
    Chromium(Plain),
}

/// Windows: the key Local State keeps under DPAPI.
#[cfg(windows)]
pub fn windows_key(root: &Path) -> Result<Plain> {
    use base64::Engine;
    let state: Value = std::fs::read(root.join("Local State"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| Failure::new("notFound", "Source file is unavailable"))?;
    let encrypted = base64::engine::general_purpose::STANDARD
        .decode(
            state["os_crypt"]["encrypted_key"]
                .as_str()
                .unwrap_or_default(),
        )
        .map_err(|_| Failure::new("format", "Invalid base64"))?;
    let Some(sealed) = encrypted.strip_prefix(b"DPAPI") else {
        return Err(Failure::new(
            "appBound",
            "The browser does not expose a DPAPI key. Export passwords as CSV",
        ));
    };
    match dpapi(sealed) {
        Some(key) if key.len() == 32 => Ok(key),
        Some(_) => Err(Failure::new(
            "locked",
            "The browser key has an unexpected length",
        )),
        None => Err(Failure::new(
            "locked",
            "Windows couldn’t open the browser key",
        )),
    }
}

/// DPAPI, bound to this Windows user.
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
    // SAFETY: valid input and output blobs; Windows allocates the output, freed below after it's copied and wiped.
    unsafe {
        let ok = CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            &mut output,
        );
        if ok == 0 || output.pbData.is_null() {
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

/// A sealed value as Windows Chromium keeps it: `v10`/`v11` AES-256-GCM under Local State's key, an old value under
/// DPAPI itself. App-bound `v20` values never reach here.
pub fn open_windows(value: &[u8], key: Option<&[u8]>) -> Option<Plain> {
    use aes_gcm::aead::{Aead, KeyInit as _};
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

/// Chromium's fixed `v10` key on Linux (PosixKeyProvider a654841): PBKDF2-SHA1("peanuts", "saltysalt", 1), 128 bits.
const LINUX_V10_KEY: [u8; 16] = [
    0xfd, 0x62, 0x1f, 0xe5, 0xa2, 0xb4, 0x02, 0x53, 0x9d, 0xfa, 0x14, 0x7c, 0xa9, 0x27, 0x27, 0x78,
];

/// The `v11` key from a browser's Safe Storage password: PBKDF2-SHA1(password, "saltysalt", 1), 128 bits.
pub fn linux_key(password: &[u8]) -> Plain {
    let mut mac = <Hmac<Sha1> as KeyInit>::new_from_slice(password).expect("HMAC takes any key");
    mac.update(b"saltysalt\0\0\0\x01");
    Zeroizing::new(mac.finalize().into_bytes()[..16].to_vec())
}

/// macOS: the key from a browser's Keychain Safe Storage secret: PBKDF2-SHA1(secret, "saltysalt", 1003), 128 bits.
pub fn mac_key(secret: &[u8]) -> Plain {
    let mac = <Hmac<Sha1> as KeyInit>::new_from_slice(secret).expect("HMAC takes any key");
    let mut block = mac.clone();
    block.update(b"saltysalt\0\0\0\x01");
    let mut u = block.finalize().into_bytes();
    let mut key = Zeroizing::new(u.to_vec());
    for _ in 1..1003 {
        let mut round = mac.clone();
        round.update(&u);
        u = round.finalize().into_bytes();
        key.iter_mut().zip(u.iter()).for_each(|(k, b)| *k ^= b);
    }
    key.truncate(16);
    key
}

/// A sealed value as Linux Chromium keeps it: `v10` under the fixed key, `v11` under the unlocked one; AES-128-CBC.
pub fn open_linux(value: &[u8], v11: Option<&[u8]>) -> Option<Plain> {
    let (body, key) = match value.split_at_checked(3)? {
        (b"v10", body) => (body, &LINUX_V10_KEY[..]),
        (b"v11", body) => (body, v11?),
        _ => return None,
    };
    crate::crypto::cbc(body, key).map(Zeroizing::new)
}

/// Where a Linux browser's Safe Storage password is (Chromium FreedesktopSecretKeyProvider's kAppName,
/// kKWalletFolder and kKeyName; Brave's own): the libsecret application, the KWallet folder and entry.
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

/// Bay's own saved passwords in an engine profile, for phone sync (BaySync.readPasswords): `[]` when it keeps none,
/// null when one is sealed past opening, so sync never reads a locked store as deleted.
pub fn engine_passwords(
    profile: &Path,
    unlock: &mut Unlock<'_>,
    cancel: Cancel<'_>,
) -> Result<Value> {
    let mut present = false;
    for name in ["Login Data", "Login Data For Account"] {
        present |= profile.join(name).try_exists().map_err(|error| {
            Failure::new(
                "unreadable",
                format!("Couldn’t inspect saved passwords: {error}"),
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
    let passwords = items
        .as_array_mut()
        .map(|items| {
            items
                .iter_mut()
                .filter(|item| item["httpAuth"] != true)
                .map(|item| {
                    let origin = item
                        .get("realm")
                        .or_else(|| item.get("url"))
                        .cloned()
                        .unwrap_or(json!(""));
                    json!({
                        "origin": origin,
                        "url": item["url"].take(),
                        "username": item["username"].take(),
                        "password": item["password"].take(),
                        "created": item.get("created").and_then(Value::as_f64).unwrap_or(0.0),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    crate::wipe(&mut items);
    Ok(Value::Array(passwords))
}

/// Batches at most `size` cookies without splitting a domain: each native call replaces that domain's cookies.
/// Refuses the entire cookie plan when a domain cannot fit, before any native writes can run.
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
    let mut batches = Vec::new();
    let mut current = Vec::new();
    for domain in order {
        let group = by_domain.remove(&domain).unwrap_or_default();
        if group.len() > size {
            return Err(Failure::new(
                "tooLarge",
                format!(
                    "A site’s {} cookies exceed the import limit of {size}",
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

/// Cookie values, addresses and card numbers read for writing into the engine, wiped when they go.
#[derive(Default)]
pub struct Sensitive {
    pub cookies: Vec<Value>,
    pub addresses: Vec<Value>,
    pub cards: Vec<Value>,
    /// Cookies whose value isn't text, which JSON can't carry to the engine: counted as rejected.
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

fn array(value: &mut Value, key: &str) -> Vec<Value> {
    match value.get_mut(key).map(Value::take) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

/// The tabs of `spaces`, in order.
fn tabs_of(spaces: &[Value]) -> Value {
    spaces
        .iter()
        .flat_map(|space| space["tabs"].as_array().cloned().unwrap_or_default())
        .collect()
}

/// The extensions a profile can import here: on Windows and Linux, only what the Chrome Web Store installs again.
pub fn extensions(path: &Path, firefox: bool) -> Vec<Value> {
    let mut list = crate::extensions::list(path, firefox);
    if !cfg!(target_os = "macos") {
        list.retain(|e| {
            e["source"] == "chromium" && e["webStoreUrl"].is_string() && e["enabled"] == true
        });
    }
    list
}

/// "1 password", "3 passwords".
fn count(n: i64, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// How a Chromium reader opens sealed values here: macOS's Keychain key (a password saved before Chromium sealed
/// anything is its plain text), Windows's and Linux's opener.
fn unlock<'a>(key: Option<&[u8]>, open: crate::Opener<'a>) -> Unlock<'a> {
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

/// A cookie reader's answer with each value handed out as it's read, so one that isn't text is dropped and counted,
/// never mangled: the answer, its cookies, and how many were dropped.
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
    let cookies = array(&mut answer, "cookies")
        .into_iter()
        .filter_map(|mut cookie| {
            let value = values.get(cookie["value"]["secret"].as_u64()? as usize)?;
            match std::str::from_utf8(value) {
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

/// One profile's `kinds` read for the import window, with what goes straight to the engine kept apart. A kind that
/// fails is listed in `failed` with a warning, and one with nothing to read warns it's empty; only cancelling fails
/// the read. Cookies that expired before `now` (milliseconds since 1970) are left out.
pub fn read(
    source: &Source,
    profile: &Value,
    kinds: &[String],
    space_ids: Option<&[Value]>,
    unlocked: Option<&Unlocked>,
    now: f64,
    cancel: Cancel<'_>,
) -> Result<(Value, Sensitive)> {
    let mac = cfg!(target_os = "macos");
    let profile_id = profile["id"].as_str().unwrap_or_default();
    let path = &PathBuf::from(profile["path"].as_str().unwrap_or_default());
    let mut suggestion = json!({"name": profile["name"]});
    for key in ["color", "avatarPath"] {
        if let Some(value) = profile.get(key).filter(|v| v.is_string()) {
            suggestion[key] = value.clone();
        }
    }
    let mut result = json!({
        "browserId": source.id, "profileId": profile_id, "profile": suggestion,
        "history": [], "historyCount": 0, "tabs": [], "tabGroups": [], "credentials": [], "spaces": [],
        "favorites": [], "failed": [], "warnings": [], "cookieCount": 0, "addressCount": 0, "cardCount": 0,
    });
    let mut sensitive = Sensitive::default();
    let key = match unlocked {
        Some(Unlocked::Chromium(key)) => Some(key.as_slice()),
        _ => None,
    };
    let mut open = |value: &[u8]| {
        if cfg!(windows) {
            open_windows(value, key)
        } else {
            open_linux(value, key)
        }
    };
    let locked =
        |what: &str| Failure::new("locked", format!("Unlock {} to import {what}", source.name));
    let wants = |kind: &str| kinds.iter().any(|k| k == kind);
    for kind in kinds {
        cancel.check()?;
        // Warnings about what read, and whether the kind counts as failed though it read.
        let mut notes: Vec<(&str, String)> = Vec::new();
        let mut failed = false;
        let read: Result<()> = (|| {
            match kind.as_str() {
                "bookmarks" => {
                    result["bookmarks"] = if source.firefox() {
                        crate::firefox_bookmarks(path, cancel)?
                    } else {
                        crate::chromium_bookmarks(path)?
                    };
                }
                "history" => {
                    let (entries, count) = crate::history(
                        path,
                        source.firefox(),
                        &HistoryOptions::default(),
                        &mut |_| {},
                        cancel,
                    )?;
                    result["history"] = entries;
                    result["historyCount"] = json!(count);
                }
                "spaces" | "pinnedTabs" | "tabs" | "favorites" if source.family == Family::Arc => {
                    let sidebar = source.arc_sidebar().unwrap_or_default();
                    if !sidebar.exists() {
                        return Err(Failure::new("notFound", "No Arc sidebar data"));
                    }
                    let routing = sidebar.with_file_name("StorableLinkRouting.json");
                    let sidebar = crate::arc_sidebar(&sidebar)?;
                    if kind == "favorites" {
                        result["favorites"] = sidebar["favorites"]
                            .get(profile_id)
                            .cloned()
                            .unwrap_or_else(|| json!([]));
                        return Ok(());
                    }
                    let spaces: Vec<Value> = sidebar["spaces"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|space| space["profileId"].as_str() == Some(profile_id))
                        .filter(|space| space_ids.is_none_or(|ids| ids.contains(&space["id"])))
                        .map(|space| {
                            let mut space = space.clone();
                            for (part, kind) in [("pinned", "pinnedTabs"), ("tabs", "tabs")] {
                                if !wants(kind) {
                                    space[part] = json!([]);
                                }
                            }
                            space
                        })
                        .collect();
                    if kind == "tabs" {
                        result["tabs"] = tabs_of(&spaces);
                    }
                    if result.get("linkRules").is_none() {
                        // The rules are extra: without them, the spaces still come.
                        result["linkRules"] =
                            crate::arc_link_rules(&routing).unwrap_or_else(|_| json!({}));
                        if let Some(said) = crate::arc::changed_on_the_way(&spaces) {
                            notes.push(("changed", said));
                        }
                    }
                    result["spaces"] = Value::Array(spaces);
                }
                "tabs" => {
                    // Zen's spaces come as spaces, each with its pins, folders, tabs and essentials, as Arc's do.
                    let spaces = if source.product == "zen" {
                        crate::zen_spaces(path, profile_id)?
                    } else {
                        json!([])
                    };
                    match spaces.as_array().filter(|s| !s.is_empty()) {
                        Some(list) => {
                            result["tabs"] = tabs_of(list);
                            result["spaces"] = spaces;
                        }
                        None => {
                            let mut tabs = if source.firefox() {
                                crate::firefox_tabs(path, cancel)?
                            } else {
                                crate::chromium_tabs(path, cancel, key, mac)?
                            };
                            result["tabs"] = tabs["tabs"].take();
                            result["tabGroups"] = tabs["groups"].take();
                        }
                    }
                }
                "passwords" if source.firefox() => {
                    let primary = match unlocked {
                        Some(Unlocked::Firefox(password)) => password.as_str(),
                        _ => "",
                    };
                    result["credentials"] = match crate::firefox_logins(path, primary, cancel) {
                        // The primary password is one profile's: the others, without one, still open.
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
                        crate::chromium_logins(path, &mut unlock(key, &mut open), cancel)?;
                    let blocked = answer["blocked"].as_i64().unwrap_or(0);
                    result["credentials"] = answer["credentials"].take();
                    let none = result["credentials"].as_array().is_none_or(Vec::is_empty);
                    if blocked > 0 && mac {
                        notes.push((
                            "undecryptable",
                            format!("{} couldn’t be decrypted", count(blocked, "password")),
                        ));
                        if none {
                            return Err(Failure::new(
                                "locked",
                                format!("The {} key didn’t decrypt any passwords", source.name),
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
                "extensions" => result["extensions"] = json!(extensions(path, source.firefox())),
                "autofill" if !source.firefox() => {
                    let mut answer = crate::chromium_autofill(
                        path,
                        &mut unlock(key, &mut open),
                        &mut Secrets(None),
                        cancel,
                    )?;
                    sensitive.addresses = array(&mut answer, "addresses");
                    sensitive.cards = array(&mut answer, "cards");
                    let blocked = answer["blocked"].as_i64().unwrap_or(0);
                    let held = answer["locked"].as_i64().unwrap_or(0);
                    if mac && held > 0 {
                        let cards = count(held, "saved card");
                        notes.push((
                            "locked",
                            format!("Unlock {} to import {cards}", source.name),
                        ));
                    }
                    if mac && blocked > 0 {
                        notes.push((
                            "undecryptable",
                            format!("{} couldn’t be decrypted", count(blocked, "card")),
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
                    let (answer, cookies, dropped) = with_values(|secrets| {
                        crate::firefox_cookies(&database, secrets, now, cancel)
                    })?;
                    sensitive.cookies = cookies;
                    sensitive.dropped_cookies += dropped;
                    let skipped = answer["skipped"].as_i64().unwrap_or(0);
                    if skipped > 0 {
                        notes.push((
                            "skipped",
                            format!(
                                "{} from containers or private windows weren’t imported",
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
                        .iter()
                        .map(|name| path.join(name))
                        .find(|file| file.exists())
                        .ok_or_else(|| Failure::new("notFound", "No cookies in this profile"))?;
                    let (answer, cookies, dropped) = with_values(|secrets| {
                        crate::chromium_cookies(
                            &database,
                            &mut unlock(key, &mut open),
                            secrets,
                            now,
                            cancel,
                        )
                    })?;
                    sensitive.cookies = cookies;
                    sensitive.dropped_cookies += dropped;
                    let blocked = answer["blocked"].as_i64().unwrap_or(0);
                    if blocked > 0 {
                        notes.push((
                            "undecryptable",
                            format!("{} couldn’t be decrypted", count(blocked, "cookie")),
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
        match read {
            Err(e) if e.code == "cancelled" => return Err(e),
            // Nothing of the kind here: it's empty, not failed.
            Err(e) if e.code == "notFound" => notes.push(("empty", e.message)),
            Err(e) => {
                failed = true;
                notes.push((e.code, e.message));
            }
            Ok(()) => {}
        }
        if failed {
            result["failed"]
                .as_array_mut()
                .expect("failed is a list")
                .push(json!(kind));
        }
        for (code, message) in notes {
            let note = json!({"kind": kind, "code": code, "message": message});
            result["warnings"]
                .as_array_mut()
                .expect("warnings is a list")
                .push(note);
        }
    }
    if !source.firefox() {
        let brought = ["tabs", "spaces", "favorites"];
        let mut pages = HashSet::new();
        for key in brought {
            crate::icons::pages_of(&result[key], &mut pages);
        }
        // An icon that can't be read is only a letter in its place.
        match crate::chromium_icons(path, &pages, cancel) {
            Ok(icons) => {
                for key in brought {
                    crate::icons::put_icons(&mut result[key], &icons);
                }
            }
            Err(error) if error.code == "cancelled" => return Err(error),
            Err(_) => {}
        }
    }
    cancel.check()?;
    result["cookieCount"] = json!(sensitive.cookies.len());
    result["addressCount"] = json!(sensitive.addresses.len());
    result["cardCount"] = json!(sensitive.cards.len());
    Ok((result, sensitive))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    /// The time the tests read at, in milliseconds since 1970.
    const NOW: f64 = 1_764_000_000_000.0;

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn linux_sources_find_xdg_snap_and_flatpak_folders_once() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(home.join(".config/google-chrome")).unwrap();
        std::fs::create_dir_all(home.join(".config/opera")).unwrap();
        std::fs::create_dir_all(home.join(".mozilla/firefox")).unwrap();
        std::fs::create_dir_all(
            home.join(".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser"),
        )
        .unwrap();
        std::fs::create_dir_all(home.join(".var/app/app.zen_browser.zen/.zen")).unwrap();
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
        let found: Vec<(String, bool, Family)> = windows_sources(Some(&local), Some(&roaming))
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
        use aes_gcm::aead::{Aead, KeyInit as _};
        let key = [5u8; 32];
        let nonce = [9u8; 12];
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

        // Chromium's v10 key is PBKDF2 of "peanuts", as the v11 one is of the Safe Storage password.
        assert_eq!(linux_key(b"peanuts").as_slice(), LINUX_V10_KEY);
        let mac = mac_key(b"mock_password");
        assert_eq!(
            mac.as_slice(),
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
            root: root.clone(),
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
            read(&source, &profile, &kinds, None, None, NOW, Cancel(&stop)).unwrap();
        assert!(sensitive.is_empty());
        assert_eq!(result["profile"]["name"], "Person 1");
        assert!(result["bookmarks"].is_object());
        assert_eq!(result["failed"], json!(["cookies"]));
        // macOS reads Chromium's cookies once the browser is unlocked; elsewhere they stay with the browser.
        let refused = if cfg!(target_os = "macos") {
            "locked"
        } else {
            "unsupported"
        };
        assert_eq!(result["warnings"][0]["code"], refused);
        // Nothing of a kind is empty, not failed.
        assert_eq!(result["warnings"][1]["kind"], "history");
        assert_eq!(result["warnings"][1]["code"], "empty");
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let cancelled = read(&source, &profile, &kinds, None, None, NOW, Cancel(&stop));
        assert_eq!(cancelled.err().map(|e| e.code), Some("cancelled"));
    }

    #[test]
    fn cookie_batches_preserve_whole_domains_and_refuse_oversized_sites() {
        let cookie = |domain: &str| json!({"domain": domain});
        let cookies = [
            cookie("a"),
            cookie("b"),
            cookie("A"),
            cookie("b"),
            cookie("c"),
        ];
        let batches = cookie_batches(&cookies, 4).unwrap();
        let domains: Vec<Vec<&str>> = batches
            .iter()
            .map(|batch| {
                batch
                    .iter()
                    .map(|cookie| cookie["domain"].as_str().unwrap())
                    .collect()
            })
            .collect();
        assert_eq!(domains, [vec!["a", "A", "b", "b"], vec!["c"]]);
        // More than the old 500-cookie batch must stay in one native call.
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
        let mut open = |value: &[u8]| {
            value
                .strip_prefix(b"ok:")
                .map(|p| Zeroizing::new(p.to_vec()))
        };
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
             INSERT INTO logins VALUES ('https://a.example/login', 'https://a.example/', 'me', CAST('ok:pw' AS BLOB),
               0, 0, 0);",
        )
        .unwrap();
        let passwords = engine_passwords(dir.path(), &mut unlock, Cancel(&stop)).unwrap();
        assert_eq!(passwords[0]["origin"], "https://a.example/");
        assert_eq!(passwords[0]["url"], "https://a.example/login");
        assert_eq!(passwords[0]["password"], "pw");
        db.execute("INSERT INTO logins VALUES ('https://b.example/', '', 'me', CAST('v20' AS BLOB), 0, 0, 0)", [])
            .unwrap();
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
            "CREATE TABLE logins (origin_url TEXT, signon_realm TEXT, username_value TEXT,
                password_value BLOB, scheme INTEGER);
             INSERT INTO logins VALUES ('https://router.example/', 'https://router.example/',
                'admin', CAST('fixture-basic-auth' AS BLOB), 1);
             INSERT INTO logins VALUES ('https://router.example/login', 'https://router.example/',
                'admin', CAST('fixture-html' AS BLOB), 0);
             INSERT INTO logins VALUES ('https://digest.example/', 'https://digest.example/Realm',
                'admin', CAST('fixture-digest-auth' AS BLOB), 2);",
        )
        .unwrap();
        let mut unlock = Unlock {
            key: None,
            unsealed_is_plain: true,
            opener: None,
        };
        let passwords = engine_passwords(profile.path(), &mut unlock, Cancel(&stop)).unwrap();
        assert_eq!(
            passwords,
            json!([{
                "origin": "https://router.example/",
                "url": "https://router.example/login",
                "username": "admin",
                "password": "fixture-html",
                "created": 0.0,
            }])
        );
    }
}
