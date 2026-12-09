//! The browsers the GPUI app imports from on macOS (packages/import/ios/Core/Discovery.swift and Importer.swift, and
//! the onboarding's app list in apps/browser/src/components/onboarding/browsers.ts): where each keeps its data and
//! Keychain item, and the profiles found there. Finding an app is a look in the Applications folders, not
//! LaunchServices.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::DiscoveryOptions;
use crate::desktop::{self, Source};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Chromium,
    Firefox,
    Safari,
    Arc,
}

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Self::Chromium => "chromium",
            Self::Firefox => "firefox",
            Self::Safari => "safari",
            Self::Arc => "arc",
        }
    }

    fn chromium_based(self) -> bool {
        matches!(self, Self::Chromium | Self::Arc)
    }
}

/// A browser: its app's names, where its profiles live under Application Support, and its Keychain item.
#[derive(Clone, Copy, Debug)]
pub struct Browser {
    pub id: &'static str,
    pub name: &'static str,
    pub family: Family,
    /// Its app's bundle names in an Applications folder, or absolute paths.
    pub apps: &'static [&'static str],
    pub data_path: Option<&'static str>,
    /// The Keychain item (service, account) whose secret seals its passwords, cookies and cards.
    pub keychain: Option<(&'static str, &'static str)>,
    /// Opera keeps its main profile in the data folder itself.
    pub root_is_profile: bool,
}

/// A Chromium browser whose Keychain item is "<keychain> Safe Storage", account `keychain`.
const fn chromium(
    id: &'static str,
    name: &'static str,
    apps: &'static [&'static str],
    data_path: &'static str,
    keychain: (&'static str, &'static str),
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
        ("Chrome Safe Storage", "Chrome"),
    ),
    Browser {
        family: Family::Arc,
        ..chromium(
            "arc",
            "Arc",
            &["Arc.app"],
            "Arc/User Data",
            ("Arc Safe Storage", "Arc"),
        )
    },
    chromium(
        "dia",
        "Dia",
        &["Dia.app"],
        "Dia/User Data",
        ("Dia Safe Storage", "Dia"),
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
        ("Microsoft Edge Safe Storage", "Microsoft Edge"),
    ),
    chromium(
        "brave",
        "Brave",
        &["Brave Browser.app"],
        "BraveSoftware/Brave-Browser",
        ("Brave Safe Storage", "Brave"),
    ),
    chromium(
        "helium",
        "Helium",
        &["Helium.app"],
        "net.imput.helium",
        ("Helium Storage Key", "Helium"),
    ),
    Browser {
        root_is_profile: true,
        ..chromium(
            "opera",
            "Opera",
            &["Opera.app"],
            "com.operasoftware.Opera",
            ("Opera Safe Storage", "Opera"),
        )
    },
    Browser {
        root_is_profile: true,
        ..chromium(
            "operaGX",
            "Opera GX",
            &["Opera GX.app"],
            "com.operasoftware.OperaGX",
            ("Opera Safe Storage", "Opera"),
        )
    },
    chromium(
        "vivaldi",
        "Vivaldi",
        &["Vivaldi.app"],
        "Vivaldi",
        ("Vivaldi Safe Storage", "Vivaldi"),
    ),
    chromium(
        "island",
        "Island",
        &["Island.app"],
        "Island",
        ("Island Safe Storage", "Island"),
    ),
    chromium(
        "chromeBeta",
        "Google Chrome Beta",
        &["Google Chrome Beta.app"],
        "Google/Chrome Beta",
        ("Chrome Safe Storage", "Chrome"),
    ),
    chromium(
        "chromeDev",
        "Google Chrome Dev",
        &["Google Chrome Dev.app"],
        "Google/Chrome Dev",
        ("Chrome Safe Storage", "Chrome"),
    ),
    chromium(
        "chromeCanary",
        "Google Chrome Canary",
        &["Google Chrome Canary.app"],
        "Google/Chrome Canary",
        ("Chrome Safe Storage", "Chrome"),
    ),
    chromium(
        "chromium",
        "Chromium",
        &["Chromium.app"],
        "Chromium",
        ("Chromium Safe Storage", "Chromium"),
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

    /// A browser's profile by id, as the import reads it (desktop::read).
    pub fn resolve(&self, id: &str, profile: &str) -> crate::failure::Result<(Source, Value)> {
        let gone = || crate::Failure::new("notFound", "The browser profile is no longer available");
        let browser = find(id)
            .filter(|b| b.family != Family::Safari)
            .ok_or_else(gone)?;
        let root = self.data_directory(browser).ok_or_else(gone)?;
        let profiles = match browser.family {
            Family::Firefox => self.firefox_profiles(browser),
            _ => self.chromium_profiles(browser),
        };
        let found = profiles
            .into_iter()
            .find(|p| p["id"].as_str() == Some(profile) && p["path"].is_string())
            .ok_or_else(gone)?;
        Ok((Self::desktop_source(browser, root), found))
    }

    /// Browser `id`'s data folder, as the import unlocks it.
    pub fn import_source(&self, id: &str) -> Option<Source> {
        let browser = find(id).filter(|b| b.family != Family::Safari)?;
        Some(Self::desktop_source(browser, self.data_directory(browser)?))
    }

    fn desktop_source(browser: &Browser, root: PathBuf) -> Source {
        Source {
            id: browser.id.into(),
            name: browser.name.into(),
            root,
            family: match browser.family {
                Family::Firefox => desktop::Family::Firefox,
                Family::Arc => desktop::Family::Arc,
                Family::Chromium | Family::Safari => desktop::Family::Chromium,
            },
            root_is_profile: browser.root_is_profile,
            root_id: ".",
            product: browser.id,
        }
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
            let has_extensions = !crate::extensions::list(&path, false).is_empty();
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
                let path = PathBuf::from(profile["path"].as_str()?);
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
                if crate::extensions::has_addons(&path)
                    && let Some(available) = profile["available"].as_array_mut()
                {
                    available.push(json!("extensions"));
                }
                Some(profile)
            })
            .collect()
    }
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
    fn a_profile_resolves_by_its_listed_id_with_its_keychain_item() {
        let (_dir, places) = places(&[]);
        let (source, profile) = places
            .resolve("firefox", "Profiles/abcd1234.default-release")
            .unwrap();
        assert_eq!(source.family, desktop::Family::Firefox);
        assert!(
            profile["path"]
                .as_str()
                .unwrap()
                .ends_with("abcd1234.default-release")
        );
        let (chrome, _) = places.resolve("chrome", "Default").unwrap();
        assert_eq!(
            find(chrome.product).unwrap().keychain,
            Some(("Chrome Safe Storage", "Chrome"))
        );
        assert!(places.resolve("chrome", "Nope").is_err());
        assert!(places.resolve("safari", "").is_err());
        assert_eq!(
            places.import_source("arc").unwrap().family,
            desktop::Family::Arc
        );
    }

    #[test]
    fn installed_apps_follow_onboardings_order() {
        let (_dir, places) = places(&["Google Chrome.app", "Arc.app", "Zen Browser.app"]);
        assert_eq!(ids(&places.installed()), ["arc", "chrome", "zen"]);
    }
}
