//! The browsers the GPUI app imports from on macOS (packages/import/ios/Core/Discovery.swift and Importer.swift, and
//! the onboarding's app list in apps/browser/src/components/onboarding/browsers.ts): where each keeps its data, the
//! profiles found there, and one profile's data read for the kinds asked. Finding an app is a look in the
//! Applications folders, not LaunchServices; Safari's data and the Keychain stay with the host.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use crate::failure::Result;
use crate::{Cancel, DiscoveryOptions, Failure, HistoryOptions};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Chromium,
    Firefox,
    Safari,
    Arc,
    /// Dia's tabs, asked of Dia over AppleScript.
    Automation,
}

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Self::Chromium => "chromium",
            Self::Firefox => "firefox",
            Self::Safari => "safari",
            Self::Arc => "arc",
            Self::Automation => "automation",
        }
    }

    fn chromium_based(self) -> bool {
        matches!(self, Self::Chromium | Self::Arc)
    }
}

/// A browser: its app's names, where its profiles live under Application Support, and its keychain item.
#[derive(Clone, Copy, Debug)]
pub struct Browser {
    pub id: &'static str,
    pub name: &'static str,
    pub family: Family,
    /// Its app's bundle names in an Applications folder, or absolute paths.
    pub apps: &'static [&'static str],
    pub data_path: Option<&'static str>,
    /// "<Browser> Safe Storage", the key its passwords, cookies and cards are sealed with.
    pub keychain: Option<&'static str>,
    /// Opera keeps its main profile in the data folder itself.
    pub root_is_profile: bool,
}

const fn chromium(
    id: &'static str,
    name: &'static str,
    apps: &'static [&'static str],
    data_path: &'static str,
    keychain: &'static str,
) -> Browser {
    Browser {
        id,
        name,
        family: Family::Chromium,
        apps,
        data_path: Some(data_path),
        keychain: Some(keychain),
        root_is_profile: false,
    }
}

const SAFARI_APPS: &[&str] = &[
    "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app",
    "Safari.app",
];

/// Every browser, in the import window's order (BrowserDefinition.all).
pub const BROWSERS: &[Browser] = &[
    chromium(
        "chrome",
        "Google Chrome",
        &["Google Chrome.app"],
        "Google/Chrome",
        "Chrome Safe Storage",
    ),
    Browser {
        family: Family::Arc,
        ..chromium(
            "arc",
            "Arc",
            &["Arc.app"],
            "Arc/User Data",
            "Arc Safe Storage",
        )
    },
    chromium(
        "dia",
        "Dia",
        &["Dia.app"],
        "Dia/User Data",
        "Dia Safe Storage",
    ),
    Browser {
        id: "safari",
        name: "Safari",
        family: Family::Safari,
        apps: SAFARI_APPS,
        data_path: None,
        keychain: None,
        root_is_profile: false,
    },
    Browser {
        id: "firefox",
        name: "Firefox",
        family: Family::Firefox,
        apps: &["Firefox.app"],
        data_path: Some("Firefox"),
        keychain: None,
        root_is_profile: false,
    },
    Browser {
        id: "zen",
        name: "Zen",
        family: Family::Firefox,
        apps: &["Zen.app", "Zen Browser.app"],
        data_path: Some("zen"),
        keychain: None,
        root_is_profile: false,
    },
    chromium(
        "edge",
        "Microsoft Edge",
        &["Microsoft Edge.app"],
        "Microsoft Edge",
        "Microsoft Edge Safe Storage",
    ),
    chromium(
        "brave",
        "Brave",
        &["Brave Browser.app"],
        "BraveSoftware/Brave-Browser",
        "Brave Safe Storage",
    ),
    chromium(
        "helium",
        "Helium",
        &["Helium.app"],
        "net.imput.helium",
        "Helium Storage Key",
    ),
    Browser {
        root_is_profile: true,
        ..chromium(
            "opera",
            "Opera",
            &["Opera.app"],
            "com.operasoftware.Opera",
            "Opera Safe Storage",
        )
    },
    Browser {
        root_is_profile: true,
        ..chromium(
            "operaGX",
            "Opera GX",
            &["Opera GX.app"],
            "com.operasoftware.OperaGX",
            "Opera Safe Storage",
        )
    },
    chromium(
        "vivaldi",
        "Vivaldi",
        &["Vivaldi.app"],
        "Vivaldi",
        "Vivaldi Safe Storage",
    ),
    chromium(
        "island",
        "Island",
        &["Island.app"],
        "Island",
        "Island Safe Storage",
    ),
    chromium(
        "chromeBeta",
        "Google Chrome Beta",
        &["Google Chrome Beta.app"],
        "Google/Chrome Beta",
        "Chrome Safe Storage",
    ),
    chromium(
        "chromeDev",
        "Google Chrome Dev",
        &["Google Chrome Dev.app"],
        "Google/Chrome Dev",
        "Chrome Safe Storage",
    ),
    chromium(
        "chromeCanary",
        "Google Chrome Canary",
        &["Google Chrome Canary.app"],
        "Google/Chrome Canary",
        "Chrome Safe Storage",
    ),
    chromium(
        "chromium",
        "Chromium",
        &["Chromium.app"],
        "Chromium",
        "Chromium Safe Storage",
    ),
];

/// The browsers onboarding offers to leave, in its order (browsers.ts CANDIDATES).
pub const ONBOARDING_ORDER: &[&str] = &[
    "arc", "dia", "chrome", "brave", "edge", "firefox", "zen", "helium", "vivaldi", "opera",
    "operaGX", "island", "chromium", "safari",
];

/// Dia's tabs, read through Dia itself.
pub const DIA_TABS_ID: &str = "diaTabs";

pub fn find(id: &str) -> Option<&'static Browser> {
    BROWSERS.iter().find(|b| b.id == id)
}

/// Where to look: Application Support, and the folders apps are installed in.
#[derive(Clone, Debug)]
pub struct Places {
    pub support: PathBuf,
    pub applications: Vec<PathBuf>,
}

impl Places {
    /// The user's own: ~/Library/Application Support, /Applications and ~/Applications.
    pub fn home(home: &Path) -> Self {
        Self {
            support: home.join("Library/Application Support"),
            applications: vec![PathBuf::from("/Applications"), home.join("Applications")],
        }
    }

    /// The browser's app, if it's installed.
    pub fn app(&self, browser: &Browser) -> Option<PathBuf> {
        browser.apps.iter().find_map(|name| {
            if name.starts_with('/') {
                // A system path stands only when the Applications folders are the system's.
                let system = self
                    .applications
                    .iter()
                    .any(|dir| dir == Path::new("/Applications"));
                let path = PathBuf::from(name);
                return (system && path.is_dir()).then_some(path);
            }
            self.applications
                .iter()
                .map(|dir| dir.join(name))
                .find(|path| path.is_dir())
        })
    }

    pub fn data_directory(&self, browser: &Browser) -> Option<PathBuf> {
        browser.data_path.map(|path| self.support.join(path))
    }

    fn arc_sidebar(&self) -> PathBuf {
        self.support.join("Arc/StorableSidebar.json")
    }

    /// A profile's folder, kept inside the browser's data folder.
    pub fn profile_directory(&self, browser: &Browser, profile_id: &str) -> Result<PathBuf> {
        let root = self.data_directory(browser).ok_or_else(|| {
            Failure::new(
                "unsupported",
                format!("{} has no profiles on disk", browser.name),
            )
        })?;
        let base = root
            .canonicalize()
            .map_err(|_| Failure::new("notFound", "Unknown profile"))?;
        let dir = root
            .join(profile_id)
            .canonicalize()
            .map_err(|_| Failure::new("notFound", format!("Profile {profile_id} not found")))?;
        if dir != base && !dir.starts_with(&base) {
            return Err(Failure::new("notFound", "Unknown profile"));
        }
        Ok(dir)
    }

    /// The installed apps onboarding can offer: `[{id, name, appPath}]` in its order.
    pub fn installed(&self) -> Vec<Value> {
        ONBOARDING_ORDER
            .iter()
            .filter_map(|id| find(id))
            .filter_map(|b| {
                let app = self.app(b)?;
                Some(json!({"id": b.id, "name": b.name, "appPath": app.to_string_lossy()}))
            })
            .collect()
    }

    /// The browsers with something to import, as the import window lists them (BrowserSource), Dia's tabs after Dia.
    pub fn list(&self) -> Vec<Value> {
        let mut out: Vec<Value> = BROWSERS.iter().filter_map(|b| self.source(b)).collect();
        if let Some(app) = find("dia").and_then(|dia| self.app(dia)) {
            let at = out
                .iter()
                .position(|s| s["id"] == "dia")
                .map_or(out.len(), |i| i + 1);
            out.insert(
                at,
                json!({
                    "id": DIA_TABS_ID,
                    "name": "Dia: open and pinned tabs (via Dia)",
                    "family": "automation",
                    "appPath": app.to_string_lossy(),
                    "requiresExport": false,
                    "needsKeychain": false,
                    "needsFullDiskAccess": false,
                    "profiles": [],
                }),
            );
        }
        out
    }

    /// One browser as the list shows it, or None when it has nothing here.
    pub fn source(&self, browser: &Browser) -> Option<Value> {
        let app = self.app(browser);
        let profiles = match browser.family {
            Family::Safari => {
                app.as_ref()?;
                Vec::new()
            }
            Family::Firefox => self.firefox_profiles(browser),
            Family::Chromium | Family::Arc => self.chromium_profiles(browser),
            Family::Automation => return None,
        };
        let denied = browser.family != Family::Safari
            && profiles.is_empty()
            && self.data_directory(browser).is_some_and(|root| {
                access_denied(&root)
                    && ["Local State", "Default", "profiles.ini"]
                        .iter()
                        .any(|name| root.join(name).exists())
            });
        if browser.family != Family::Safari && profiles.is_empty() && !denied {
            return None;
        }
        let mut source = json!({
            "id": browser.id,
            "name": browser.name,
            "family": browser.family.name(),
            "requiresExport": browser.family == Family::Safari,
            "needsKeychain": browser.family.chromium_based(),
            "needsFullDiskAccess": denied,
            "profiles": profiles,
        });
        if let Some(app) = app {
            source["appPath"] = json!(app.to_string_lossy());
        }
        Some(source)
    }

    fn shared_profiles(&self, browser: &Browser, root: &Path) -> Vec<Value> {
        let sidebar = self.arc_sidebar();
        let options = DiscoveryOptions {
            firefox: browser.family == Family::Firefox,
            root_is_profile: browser.root_is_profile,
            root_id: ".",
            chromium_cookies: true,
            arc_sidebar: (browser.family == Family::Arc).then_some(sidebar.as_path()),
        };
        match crate::profiles(root, &options) {
            Value::Array(list) => list,
            _ => Vec::new(),
        }
    }

    fn chromium_profiles(&self, browser: &Browser) -> Vec<Value> {
        let Some(root) = self.data_directory(browser) else {
            return Vec::new();
        };
        let mut profiles = self.shared_profiles(browser, &root);
        for profile in &mut profiles {
            let path = PathBuf::from(profile["path"].as_str().unwrap_or(""));
            let picture = path.join("Google Profile Picture.png");
            if picture.is_file() {
                profile["avatarPath"] = json!(picture.to_string_lossy());
            }
            let has_extensions = crate::extensions(&path)
                .ok()
                .and_then(|list| list.as_array().map(|l| !l.is_empty()))
                .unwrap_or(false);
            if has_extensions && let Some(available) = profile["available"].as_array_mut() {
                available.push(json!("extensions"));
            }
        }
        profiles
    }

    /// Firefox's profiles, by their path in the data folder (an import names one that way).
    fn firefox_profiles(&self, browser: &Browser) -> Vec<Value> {
        let Some(root) = self.data_directory(browser) else {
            return Vec::new();
        };
        let base = root.canonicalize().unwrap_or_else(|_| root.clone());
        self.shared_profiles(browser, &root)
            .into_iter()
            .filter_map(|mut profile| {
                let path = Path::new(profile["path"].as_str()?);
                let relative = path.strip_prefix(&base).ok()?;
                if relative.as_os_str().is_empty() {
                    return None;
                }
                let id = relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                profile["id"] = json!(id);
                Some(profile)
            })
            .collect()
    }

    /// One profile's data for the kinds asked, as an ImportResult: `{browserId, profileId, profile?, bookmarks?,
    /// history, historyCount, tabs, tabGroups, spaces, favorites, extensions, failed, warnings}`. `progress` hears each
    /// kind start (true) and end (false). Kinds whose data is sealed (passwords, cookies, cards) aren't read here.
    pub fn import(
        &self,
        browser_id: &str,
        profile_id: &str,
        kinds: &[&str],
        space_ids: Option<&[String]>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(&str, bool),
    ) -> Result<Value> {
        let browser = find(browser_id)
            .ok_or_else(|| Failure::new("notFound", format!("Unknown browser {browser_id}")))?;
        if browser.family == Family::Safari {
            return Err(Failure::new(
                "unsupported",
                "Safari imports come from its export archive",
            ));
        }
        let dir = self.profile_directory(browser, profile_id)?;
        let mut result = json!({
            "browserId": browser_id, "profileId": profile_id, "history": [], "historyCount": 0, "tabs": [],
            "tabGroups": [], "credentials": [], "cookieCount": 0, "addressCount": 0, "cardCount": 0, "spaces": [],
            "favorites": [], "extensions": [], "failed": [], "warnings": [],
        });
        if let Some(info) = self.source(browser).and_then(|s| {
            s["profiles"]
                .as_array()?
                .iter()
                .find(|p| p["id"] == profile_id)
                .cloned()
        }) {
            result["profile"] = json!({"name": info["name"], "color": info.get("color")});
        }
        let cancel = Cancel(cancel);
        let mut sidebar: Option<Value> = None;
        for kind in KIND_ORDER.iter().filter(|k| kinds.contains(k)) {
            cancel.check()?;
            progress(kind, true);
            let read = self.read_kind(
                browser,
                &dir,
                profile_id,
                kind,
                kinds,
                space_ids,
                cancel,
                &mut sidebar,
                &mut result,
            );
            match read {
                Ok(()) => {}
                Err(failure) if failure.code == "cancelled" => return Err(failure),
                Err(failure) if failure.code == "notFound" => {
                    push(
                        &mut result["warnings"],
                        warning(kind, "empty", &failure.message),
                    );
                }
                Err(failure) => {
                    push(&mut result["failed"], json!(kind));
                    push(
                        &mut result["warnings"],
                        warning(kind, failure.code, &failure.message),
                    );
                }
            }
            progress(kind, false);
        }
        Ok(result)
    }

    #[allow(clippy::too_many_arguments)]
    fn read_kind(
        &self,
        browser: &Browser,
        dir: &Path,
        profile_id: &str,
        kind: &str,
        kinds: &[&str],
        space_ids: Option<&[String]>,
        cancel: Cancel<'_>,
        sidebar: &mut Option<Value>,
        result: &mut Value,
    ) -> Result<()> {
        let firefox = browser.family == Family::Firefox;
        let arc = browser.family == Family::Arc;
        let mut arc_sidebar = || -> Result<Value> {
            if let Some(found) = sidebar {
                return Ok(found.clone());
            }
            let file = self.arc_sidebar();
            if !file.is_file() {
                return Err(Failure::new("notFound", "No Arc sidebar data"));
            }
            let parsed = crate::arc_sidebar(&file)?;
            *sidebar = Some(parsed.clone());
            Ok(parsed)
        };
        match kind {
            "bookmarks" => {
                result["bookmarks"] = if firefox {
                    crate::firefox_bookmarks(dir, cancel)?
                } else {
                    crate::chromium_bookmarks(dir)?
                };
            }
            "history" => {
                let (entries, count) = crate::history(
                    dir,
                    firefox,
                    &HistoryOptions::default(),
                    &mut |_| {},
                    cancel,
                )?;
                result["history"] = entries;
                result["historyCount"] = json!(count);
            }
            "tabs" if arc => {
                let spaces = arc_spaces(&arc_sidebar()?, profile_id, space_ids, kinds);
                result["tabs"] = Value::Array(
                    spaces
                        .iter()
                        .flat_map(|s| s["tabs"].as_array().cloned().unwrap_or_default())
                        .collect(),
                );
                result["spaces"] = Value::Array(spaces);
            }
            "spaces" | "pinnedTabs" if arc => {
                result["spaces"] =
                    Value::Array(arc_spaces(&arc_sidebar()?, profile_id, space_ids, kinds));
            }
            "favorites" if arc => {
                result["favorites"] = arc_sidebar()?["favorites"]
                    .get(profile_id)
                    .cloned()
                    .unwrap_or_else(|| json!([]));
            }
            "tabs" if browser.id == "zen" => {
                let spaces = crate::zen_spaces(dir, profile_id)?;
                if spaces.as_array().is_some_and(|s| !s.is_empty()) {
                    result["tabs"] = Value::Array(
                        spaces
                            .as_array()
                            .into_iter()
                            .flatten()
                            .flat_map(|s| s["tabs"].as_array().cloned().unwrap_or_default())
                            .collect(),
                    );
                    result["spaces"] = spaces;
                } else {
                    let tabs = crate::firefox_tabs(dir, cancel)?;
                    result["tabs"] = tabs["tabs"].clone();
                    result["tabGroups"] = tabs["groups"].clone();
                }
            }
            "tabs" => {
                let tabs = if firefox {
                    crate::firefox_tabs(dir, cancel)?
                } else {
                    crate::chromium_tabs(dir, cancel, None, true)?
                };
                result["tabs"] = tabs["tabs"].clone();
                result["tabGroups"] = tabs["groups"].clone();
            }
            "extensions" if !firefox => result["extensions"] = crate::extensions(dir)?,
            _ => {
                return Err(Failure::new(
                    "unsupported",
                    format!("{} has no {kind} to import", browser.name),
                ));
            }
        }
        Ok(())
    }
}

/// The kinds in the order they're read (ImportKind.allCases).
pub const KIND_ORDER: &[&str] = &[
    "bookmarks",
    "history",
    "tabs",
    "passwords",
    "cookies",
    "autofill",
    "extensions",
    "spaces",
    "pinnedTabs",
    "favorites",
];

/// A profile's Arc spaces (those asked, all when none are), without the pins or tabs not asked for.
fn arc_spaces(
    sidebar: &Value,
    profile_id: &str,
    space_ids: Option<&[String]>,
    kinds: &[&str],
) -> Vec<Value> {
    sidebar["spaces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["profileId"] == profile_id)
        .filter(|s| space_ids.is_none_or(|ids| ids.iter().any(|id| s["id"].as_str() == Some(id))))
        .map(|space| {
            let mut s = space.clone();
            if !kinds.contains(&"pinnedTabs") {
                s["pinned"] = json!([]);
            }
            if !kinds.contains(&"tabs") {
                s["tabs"] = json!([]);
            }
            s
        })
        .collect()
}

fn push(list: &mut Value, item: Value) {
    if let Some(list) = list.as_array_mut() {
        list.push(item);
    }
}

fn warning(kind: &str, code: &str, message: &str) -> Value {
    json!({"kind": kind, "code": code, "message": message})
}

/// A data folder macOS keeps from this app (Full Disk Access).
fn access_denied(dir: &Path) -> bool {
    dir.exists()
        && std::fs::read_dir(dir).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> PathBuf {
        Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo manifest directory"))
            .join("../../import/fixtures/home/Library")
    }

    /// The fixtures' Application Support, with apps for Chrome, Arc and Firefox in a scratch Applications folder.
    fn places(apps: &[&str]) -> (tempfile::TempDir, Places) {
        let dir = tempfile::tempdir().unwrap();
        for app in apps {
            std::fs::create_dir_all(dir.path().join(app)).unwrap();
        }
        let places = Places {
            support: fixtures().join("Application Support"),
            applications: vec![dir.path().to_owned()],
        };
        (dir, places)
    }

    fn ids(list: &[Value]) -> Vec<&str> {
        list.iter().map(|b| b["id"].as_str().unwrap()).collect()
    }

    #[test]
    fn lists_the_browsers_with_profiles_and_dias_tabs_after_dia() {
        let (_dir, places) = places(&["Dia.app", "Safari.app"]);
        let list = places.list();
        assert_eq!(
            ids(&list),
            [
                "chrome",
                "arc",
                "dia",
                DIA_TABS_ID,
                "safari",
                "firefox",
                "brave",
                "helium",
                "opera"
            ]
        );
        let chrome = &list[0];
        assert_eq!(chrome["family"], "chromium");
        assert_eq!(chrome["needsKeychain"], true);
        assert!(chrome["profiles"].as_array().unwrap().len() >= 2);
        let safari = list.iter().find(|b| b["id"] == "safari").unwrap();
        assert_eq!(safari["requiresExport"], true);
        // Firefox profiles are named by their path in the data folder.
        let firefox = list.iter().find(|b| b["id"] == "firefox").unwrap();
        assert!(
            firefox["profiles"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["id"].as_str().unwrap().starts_with("Profiles/"))
        );
    }

    #[test]
    fn firefox_profile_ids_resolve_to_the_discovered_directories() {
        let (_dir, places) = places(&[]);
        let browser = find("firefox").unwrap();
        let profiles = places.firefox_profiles(browser);
        assert!(!profiles.is_empty());
        for profile in profiles {
            let id = profile["id"].as_str().unwrap();
            assert!(id.starts_with("Profiles/"));
            assert_eq!(
                places.profile_directory(browser, id).unwrap(),
                Path::new(profile["path"].as_str().unwrap())
            );
        }
    }

    #[test]
    fn installed_apps_follow_onboardings_order() {
        let (_dir, places) = places(&["Google Chrome.app", "Arc.app", "Zen Browser.app"]);
        assert_eq!(ids(&places.installed()), ["arc", "chrome", "zen"]);
    }

    #[test]
    fn imports_a_chromium_profiles_bookmarks_and_history() {
        let (_dir, places) = places(&[]);
        let cancel = AtomicBool::new(false);
        let mut heard = Vec::new();
        let result = places
            .import(
                "chrome",
                "Default",
                &["history", "bookmarks"],
                None,
                &cancel,
                &mut |kind, start| heard.push((kind.to_owned(), start)),
            )
            .unwrap();
        assert_eq!(result["bookmarks"]["type"], "folder");
        assert!(result["historyCount"].as_i64().unwrap() > 0);
        assert_eq!(
            heard,
            [
                ("bookmarks".to_owned(), true),
                ("bookmarks".to_owned(), false),
                ("history".to_owned(), true),
                ("history".to_owned(), false)
            ]
        );
        assert_eq!(result["failed"], json!([]));
    }

    #[test]
    fn imports_arcs_chosen_spaces_and_favorites() {
        let (_dir, places) = places(&[]);
        let cancel = AtomicBool::new(false);
        let arc = places.source(find("arc").unwrap()).unwrap();
        let profile = arc["profiles"][0]["id"].as_str().unwrap().to_owned();
        let spaces = arc["profiles"][0]["spaces"].as_array().unwrap();
        let first = spaces[0]["id"].as_str().unwrap().to_owned();
        let result = places
            .import(
                "arc",
                &profile,
                &["tabs", "spaces", "pinnedTabs", "favorites"],
                Some(std::slice::from_ref(&first)),
                &cancel,
                &mut |_, _| {},
            )
            .unwrap();
        assert_eq!(result["spaces"].as_array().unwrap().len(), 1);
        assert_eq!(result["spaces"][0]["id"], first.as_str());
    }

    #[test]
    fn a_profile_outside_the_data_folder_is_unknown() {
        let (_dir, places) = places(&[]);
        let chrome = find("chrome").unwrap();
        assert!(places.profile_directory(chrome, "../Arc").is_err());
        assert!(places.profile_directory(chrome, "Default").is_ok());
    }

    #[test]
    fn sealed_kinds_and_safari_are_not_read_here() {
        let (_dir, places) = places(&[]);
        let cancel = AtomicBool::new(false);
        let result = places
            .import(
                "chrome",
                "Default",
                &["passwords"],
                None,
                &cancel,
                &mut |_, _| {},
            )
            .unwrap();
        assert_eq!(result["failed"], json!(["passwords"]));
        assert!(
            places
                .import("safari", "", &["bookmarks"], None, &cancel, &mut |_, _| {})
                .is_err()
        );
    }
}
