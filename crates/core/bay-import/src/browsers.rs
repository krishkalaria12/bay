//! Unified browser registry (macOS, Windows, Linux) and macOS Application Support discovery.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::DiscoveryOptions;
use crate::desktop::Source;
use crate::discovery::discover_profiles;
use crate::dto::{BrowserSource, InstalledApp, to_value};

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

    pub(crate) fn chromium_based(self) -> bool {
        matches!(self, Self::Chromium | Self::Arc)
    }
}

/// A browser definition shared across macOS, Windows, and Linux.
#[derive(Clone, Copy, Debug)]
pub struct Browser {
    pub id: &'static str,
    pub name: &'static str,
    pub family: Family,
    /// macOS app bundle names in an Applications folder, or absolute paths.
    pub apps: &'static [&'static str],
    /// macOS folder under Application Support.
    pub data_path: Option<&'static str>,
    /// macOS Keychain item (service, account).
    pub keychain: Option<(&'static str, &'static str)>,
    /// Opera keeps its main profile in the data folder itself.
    pub root_is_profile: bool,
    /// Product identity shared across channels/packaging (Keychain, Linux Safe Storage, Zen spaces).
    pub(crate) product: &'static str,
    /// Windows folder under `%LOCALAPPDATA%` (has `User Data` inside).
    pub(crate) win_local: Option<&'static str>,
    /// Windows folder under `%APPDATA%`.
    pub(crate) win_roaming: Option<&'static str>,
    /// Linux folder under XDG config / Flatpak `config/` (Chromium browsers).
    pub(crate) linux_xdg: Option<&'static str>,
}

const fn browser(
    id: &'static str,
    name: &'static str,
    family: Family,
    apps: &'static [&'static str],
    data_path: Option<&'static str>,
    keychain: Option<(&'static str, &'static str)>,
) -> Browser {
    Browser {
        id,
        name,
        family,
        apps,
        data_path,
        keychain,
        root_is_profile: false,
        product: id,
        win_local: None,
        win_roaming: None,
        linux_xdg: None,
    }
}

const SAFARI_APPS: &[&str] = &[
    "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app",
    "Safari.app",
];

/// Every browser, in the import window's order.
pub const BROWSERS: &[Browser] = &[
    Browser {
        win_local: Some("Google/Chrome"),
        linux_xdg: Some("google-chrome"),
        ..browser(
            "chrome",
            "Google Chrome",
            Family::Chromium,
            &["Google Chrome.app"],
            Some("Google/Chrome"),
            Some(("Chrome Safe Storage", "Chrome")),
        )
    },
    browser(
        "arc",
        "Arc",
        Family::Arc,
        &["Arc.app"],
        Some("Arc/User Data"),
        Some(("Arc Safe Storage", "Arc")),
    ),
    browser(
        "dia",
        "Dia",
        Family::Chromium,
        &["Dia.app"],
        Some("Dia/User Data"),
        Some(("Dia Safe Storage", "Dia")),
    ),
    browser("safari", "Safari", Family::Safari, SAFARI_APPS, None, None),
    Browser {
        win_roaming: Some("Mozilla/Firefox"),
        ..browser(
            "firefox",
            "Firefox",
            Family::Firefox,
            &["Firefox.app"],
            Some("Firefox"),
            None,
        )
    },
    Browser {
        win_roaming: Some("zen"),
        ..browser(
            "zen",
            "Zen",
            Family::Firefox,
            &["Zen.app", "Zen Browser.app"],
            Some("zen"),
            None,
        )
    },
    Browser {
        win_local: Some("Microsoft/Edge"),
        linux_xdg: Some("microsoft-edge"),
        ..browser(
            "edge",
            "Microsoft Edge",
            Family::Chromium,
            &["Microsoft Edge.app"],
            Some("Microsoft Edge"),
            Some(("Microsoft Edge Safe Storage", "Microsoft Edge")),
        )
    },
    Browser {
        win_local: Some("BraveSoftware/Brave-Browser"),
        linux_xdg: Some("BraveSoftware/Brave-Browser"),
        ..browser(
            "brave",
            "Brave",
            Family::Chromium,
            &["Brave Browser.app"],
            Some("BraveSoftware/Brave-Browser"),
            Some(("Brave Safe Storage", "Brave")),
        )
    },
    Browser {
        linux_xdg: Some("net.imput.helium"),
        ..browser(
            "helium",
            "Helium",
            Family::Chromium,
            &["Helium.app"],
            Some("net.imput.helium"),
            Some(("Helium Storage Key", "Helium")),
        )
    },
    Browser {
        root_is_profile: true,
        win_roaming: Some("Opera Software/Opera Stable"),
        linux_xdg: Some("opera"),
        ..browser(
            "opera",
            "Opera",
            Family::Chromium,
            &["Opera.app"],
            Some("com.operasoftware.Opera"),
            Some(("Opera Safe Storage", "Opera")),
        )
    },
    Browser {
        root_is_profile: true,
        product: "opera",
        win_roaming: Some("Opera Software/Opera GX Stable"),
        ..browser(
            "operaGX",
            "Opera GX",
            Family::Chromium,
            &["Opera GX.app"],
            Some("com.operasoftware.OperaGX"),
            Some(("Opera Safe Storage", "Opera")),
        )
    },
    Browser {
        win_local: Some("Vivaldi"),
        linux_xdg: Some("vivaldi"),
        ..browser(
            "vivaldi",
            "Vivaldi",
            Family::Chromium,
            &["Vivaldi.app"],
            Some("Vivaldi"),
            Some(("Vivaldi Safe Storage", "Vivaldi")),
        )
    },
    browser(
        "island",
        "Island",
        Family::Chromium,
        &["Island.app"],
        Some("Island"),
        Some(("Island Safe Storage", "Island")),
    ),
    Browser {
        product: "chrome",
        win_local: Some("Google/Chrome Beta"),
        linux_xdg: Some("google-chrome-beta"),
        ..browser(
            "chromeBeta",
            "Google Chrome Beta",
            Family::Chromium,
            &["Google Chrome Beta.app"],
            Some("Google/Chrome Beta"),
            Some(("Chrome Safe Storage", "Chrome")),
        )
    },
    Browser {
        product: "chrome",
        win_local: Some("Google/Chrome Dev"),
        linux_xdg: Some("google-chrome-unstable"),
        ..browser(
            "chromeDev",
            "Google Chrome Dev",
            Family::Chromium,
            &["Google Chrome Dev.app"],
            Some("Google/Chrome Dev"),
            Some(("Chrome Safe Storage", "Chrome")),
        )
    },
    Browser {
        product: "chrome",
        win_local: Some("Google/Chrome SxS"),
        linux_xdg: Some("google-chrome-canary"),
        ..browser(
            "chromeCanary",
            "Google Chrome Canary",
            Family::Chromium,
            &["Google Chrome Canary.app"],
            Some("Google/Chrome Canary"),
            Some(("Chrome Safe Storage", "Chrome")),
        )
    },
    Browser {
        win_local: Some("Chromium"),
        linux_xdg: Some("chromium"),
        ..browser(
            "chromium",
            "Chromium",
            Family::Chromium,
            &["Chromium.app"],
            Some("Chromium"),
            Some(("Chromium Safe Storage", "Chromium")),
        )
    },
];

/// The browsers onboarding offers to leave, in its order.
pub const ONBOARDING_ORDER: &[&str] = &[
    "arc", "dia", "chrome", "brave", "edge", "firefox", "zen", "helium", "vivaldi", "opera",
    "operaGX", "island", "chromium", "safari",
];

/// Dia's tabs, read through Dia itself.
pub const DIA_TABS_ID: &str = "diaTabs";

pub fn find(id: &str) -> Option<&'static Browser> {
    BROWSERS.iter().find(|b| b.id == id)
}

/// Where to look on macOS: Application Support and Applications folders.
#[derive(Clone, Debug)]
pub struct Places {
    pub support: PathBuf,
    pub applications: Vec<PathBuf>,
}

impl Places {
    pub fn home(home: &Path) -> Self {
        Self {
            support: home.join("Library/Application Support"),
            applications: vec![PathBuf::from("/Applications"), home.join("Applications")],
        }
    }

    pub fn app(&self, browser: &Browser) -> Option<PathBuf> {
        let has_system = self
            .applications
            .iter()
            .any(|dir| dir == Path::new("/Applications"));
        browser.apps.iter().find_map(|name| {
            if name.starts_with('/') {
                let p = PathBuf::from(name);
                return (has_system && p.is_dir()).then_some(p);
            }
            self.applications
                .iter()
                .map(|dir| dir.join(name))
                .find(|p| p.is_dir())
        })
    }

    pub fn data_directory(&self, browser: &Browser) -> Option<PathBuf> {
        browser.data_path.map(|p| self.support.join(p))
    }

    pub fn installed(&self) -> Vec<Value> {
        ONBOARDING_ORDER
            .iter()
            .filter_map(|id| find(id))
            .filter_map(|b| {
                Some(to_value(InstalledApp {
                    id: b.id,
                    name: b.name,
                    app_path: self.app(b)?.to_string_lossy().into_owned(),
                }))
            })
            .collect()
    }

    pub fn list(&self) -> Vec<Value> {
        let mut out: Vec<Value> = BROWSERS.iter().filter_map(|b| self.source(b)).collect();
        if let Some(app) = find("dia").and_then(|dia| self.app(dia)) {
            let at = out
                .iter()
                .position(|s| s["id"] == "dia")
                .map_or(out.len(), |i| i + 1);
            out.insert(
                at,
                to_value(BrowserSource {
                    id: DIA_TABS_ID.into(),
                    name: "Dia: open and pinned tabs (via Dia)".into(),
                    family: "automation",
                    app_path: Some(app.to_string_lossy().into_owned()),
                    requires_export: false,
                    needs_keychain: false,
                    needs_full_disk_access: Some(false),
                    profiles: Vec::new(),
                }),
            );
        }
        out
    }

    pub fn source(&self, browser: &Browser) -> Option<Value> {
        let app = self.app(browser);
        let profiles = match browser.family {
            Family::Safari => {
                app.as_ref()?;
                Vec::new()
            }
            _ => self.profiles_for(browser),
        };
        let denied = browser.family != Family::Safari
            && profiles.is_empty()
            && self.data_directory(browser).is_some_and(|root| {
                root.exists()
                    && std::fs::read_dir(&root)
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
                    && ["Local State", "Default", "profiles.ini"]
                        .iter()
                        .any(|n| root.join(n).exists())
            });
        if browser.family != Family::Safari && profiles.is_empty() && !denied {
            return None;
        }
        Some(to_value(BrowserSource {
            id: browser.id.into(),
            name: browser.name.into(),
            family: browser.family.name(),
            app_path: app.map(|p| p.to_string_lossy().into_owned()),
            requires_export: browser.family == Family::Safari,
            needs_keychain: browser.family.chromium_based(),
            needs_full_disk_access: Some(denied),
            profiles,
        }))
    }

    pub fn resolve(&self, id: &str, profile: &str) -> crate::failure::Result<(Source, Value)> {
        let gone = || crate::Failure::new("notFound", "The browser profile is no longer available");
        let browser = find(id)
            .filter(|b| b.family != Family::Safari)
            .ok_or_else(gone)?;
        let root = self.data_directory(browser).ok_or_else(gone)?;
        let found = self
            .profiles_for(browser)
            .into_iter()
            .find(|p| p["id"].as_str() == Some(profile) && p["path"].is_string())
            .ok_or_else(gone)?;
        Ok((Self::desktop_source(browser, root), found))
    }

    pub fn import_source(&self, id: &str) -> Option<Source> {
        let browser = find(id).filter(|b| b.family != Family::Safari)?;
        Some(Self::desktop_source(browser, self.data_directory(browser)?))
    }

    fn desktop_source(browser: &Browser, root: PathBuf) -> Source {
        Source {
            id: browser.id.into(),
            name: browser.name.into(),
            root,
            family: browser.family,
            root_is_profile: browser.root_is_profile,
            root_id: ".",
            product: browser.product,
        }
    }

    fn profiles_for(&self, browser: &Browser) -> Vec<Value> {
        let Some(root) = self.data_directory(browser) else {
            return Vec::new();
        };
        let sidebar = self.support.join("Arc/StorableSidebar.json");
        let firefox = browser.family == Family::Firefox;
        let options = DiscoveryOptions {
            firefox,
            root_is_profile: browser.root_is_profile,
            root_id: ".",
            chromium_cookies: true,
            arc_sidebar: (browser.family == Family::Arc).then_some(sidebar.as_path()),
        };
        let base = firefox.then(|| root.canonicalize().unwrap_or_else(|_| root.clone()));
        discover_profiles(&root, &options)
            .into_iter()
            .filter_map(|mut p| {
                let path = PathBuf::from(&p.path);
                if let Some(base) = &base {
                    let rel = path.strip_prefix(base).ok()?;
                    if rel.as_os_str().is_empty() {
                        return None;
                    }
                    p.id = rel
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/");
                    if crate::extensions::has_addons(&path) {
                        p.available.push("extensions".into());
                    }
                } else {
                    let pic = path.join("Google Profile Picture.png");
                    if pic.is_file() {
                        p.avatar_path = Some(pic.to_string_lossy().into_owned());
                    }
                    if !crate::extensions::list(&path, false).is_empty() {
                        p.available.push("extensions".into());
                    }
                }
                Some(to_value(p))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../packages/import/fixtures/home/Library")
    }

    fn places(apps: &[&str]) -> (tempfile::TempDir, Places) {
        let dir = tempfile::tempdir().unwrap();
        for app in apps {
            std::fs::create_dir_all(dir.path().join(app)).unwrap();
        }
        let applications = vec![dir.path().to_owned()];
        (
            dir,
            Places {
                support: fixtures().join("Application Support"),
                applications,
            },
        )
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
        assert_eq!(list[0]["family"], "chromium");
        assert_eq!(list[0]["needsKeychain"], true);
        assert!(list[0]["profiles"].as_array().unwrap().len() >= 2);
        let safari = list.iter().find(|b| b["id"] == "safari").unwrap();
        assert_eq!(safari["requiresExport"], true);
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
        assert_eq!(source.family, Family::Firefox);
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
        assert_eq!(places.import_source("arc").unwrap().family, Family::Arc);
    }

    #[test]
    fn installed_apps_follow_onboardings_order() {
        let (_dir, places) = places(&["Google Chrome.app", "Arc.app", "Zen Browser.app"]);
        assert_eq!(ids(&places.installed()), ["arc", "chrome", "zen"]);
    }
}
