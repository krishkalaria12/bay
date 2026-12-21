//! A browser's profiles, read from its data folder: Chromium's (`Local State` and its profile folders) and Firefox's
//! (`profiles.ini` and `installs.ini`), each with what it has to import, and Arc's spaces.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use crate::dto::{BookmarkNode, Profile, SpaceSummary, rgb_hex, to_value};
use crate::sessions::{chromium_session_file, firefox_session_file};

/// What a host's profile listing differs in.
pub struct DiscoveryOptions<'a> {
    pub firefox: bool,
    /// Opera keeps its main profile in the data folder itself.
    pub root_is_profile: bool,
    /// The id the data folder gets as a profile (each host names it as it always has).
    pub root_id: &'a str,
    /// Whether Chromium cookies can be imported here (only macOS has the source browser's key for them).
    pub chromium_cookies: bool,
    /// Arc's sidebar, for its spaces and favorites.
    pub arc_sidebar: Option<&'a Path>,
}

fn relative_directory(root: &Path, relative: &Path) -> Option<PathBuf> {
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|p| !matches!(p, Component::Normal(_)))
    {
        return None;
    }
    let base = root.canonicalize().ok()?;
    let resolved = root.join(relative).canonicalize().ok()?;
    (resolved != base && resolved.starts_with(&base) && resolved.is_dir()).then_some(resolved)
}

pub(crate) fn available_kinds(
    profile: &Path,
    firefox: bool,
    chromium_cookies: bool,
) -> Vec<String> {
    let has = |names: &[&str]| names.iter().any(|n| profile.join(n).is_file());
    let mut kinds = Vec::new();
    let mut add = |kind: &str, present: bool| {
        if present {
            kinds.push(kind.to_owned());
        }
    };
    if firefox {
        add("bookmarks", has(&["places.sqlite"]));
        add("history", has(&["places.sqlite"]));
        add("passwords", has(&["logins.json"]));
        add("tabs", firefox_session_file(profile).is_some());
        add("cookies", has(&["cookies.sqlite"]));
    } else {
        add("bookmarks", has(&["Bookmarks", "AccountBookmarks"]));
        add("history", has(&["History"]));
        add("passwords", has(&["Login Data", "Login Data For Account"]));
        add("tabs", chromium_session_file(profile).is_some());
        add(
            "cookies",
            chromium_cookies && has(&["Network/Cookies", "Cookies"]),
        );
        add("autofill", has(&["Web Data"]));
    }
    kinds
}

/// What a profile has to import.
pub fn available(profile: &Path, firefox: bool, chromium_cookies: bool) -> Value {
    to_value(available_kinds(profile, firefox, chromium_cookies))
}

fn is_chromium_profile(path: &Path) -> bool {
    [
        "Preferences",
        "Secure Preferences",
        "Bookmarks",
        "AccountBookmarks",
        "History",
        "Login Data",
        "Login Data For Account",
        "Web Data",
    ]
    .iter()
    .any(|name| path.join(name).is_file())
}

fn sk_color(raw: i64) -> Option<String> {
    let c = raw as u32;
    (c != 0xFF00_0000).then(|| rgb_hex((c >> 16) as u8, (c >> 8) as u8, c as u8))
}

fn numbered(value: &str, prefix: &str) -> bool {
    value
        .strip_prefix(prefix)
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LocalState {
    profile: LocalProfile,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LocalProfile {
    info_cache: BTreeMap<String, Value>,
    profiles_order: Vec<String>,
    last_used: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ProfileMeta {
    name: String,
    user_name: String,
    profile_highlight_color: Option<i64>,
    default_avatar_fill_color: Option<i64>,
}

fn chromium_profiles(root: &Path, options: &DiscoveryOptions<'_>) -> Vec<Profile> {
    let state: LocalState = std::fs::read_to_string(root.join("Local State"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let info = state.profile.info_cache;
    let mut ids: Vec<String> = Vec::new();
    let mut push = |id: String| {
        if !ids.contains(&id) {
            ids.push(id);
        }
    };
    for id in state.profile.profiles_order {
        push(id);
    }
    for (id, val) in &info {
        if val.is_object() {
            push(id.clone());
        }
    }
    let mut folders: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n == "Default" || numbered(n, "Profile "))
        .collect();
    folders.sort();
    folders.into_iter().for_each(&mut push);
    if options.root_is_profile {
        let mut side: Vec<String> = std::fs::read_dir(root.join("_side_profiles"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| format!("_side_profiles/{}", e.file_name().to_string_lossy()))
            .collect();
        side.sort();
        side.into_iter().for_each(&mut push);
    }

    let mut paths: Vec<(String, PathBuf)> = Vec::new();
    let root_profile = options.root_is_profile && is_chromium_profile(root);
    if root_profile && let Ok(path) = root.canonicalize() {
        paths.push((options.root_id.to_owned(), path));
    }
    let mut seen: HashSet<PathBuf> = paths.iter().map(|(_, p)| p.clone()).collect();
    let mut by_id: HashMap<String, PathBuf> = paths.iter().cloned().collect();
    for id in ids {
        if id.contains('\0') {
            continue;
        }
        let Some(path) =
            relative_directory(root, Path::new(&id)).filter(|p| is_chromium_profile(p))
        else {
            continue;
        };
        by_id.entry(id.clone()).or_insert_with(|| path.clone());
        if seen.insert(path.clone()) {
            paths.push((id, path));
        }
    }
    let last_used = if by_id.contains_key(&state.profile.last_used) {
        state.profile.last_used
    } else if by_id.contains_key("Default") {
        "Default".into()
    } else if root_profile {
        options.root_id.into()
    } else {
        String::new()
    };
    let default = by_id.get(&last_used);

    paths
        .into_iter()
        .map(|(id, path)| {
            let meta: ProfileMeta = info
                .get(&id)
                .or_else(|| {
                    (id == options.root_id)
                        .then(|| info.get("Default"))
                        .flatten()
                })
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let name = if !meta.name.is_empty() {
                meta.name
            } else if id == options.root_id {
                "Default".into()
            } else {
                id.clone()
            };
            let color = meta
                .profile_highlight_color
                .or(meta.default_avatar_fill_color)
                .and_then(sk_color);
            Profile {
                id,
                name,
                path: path.to_string_lossy().into_owned(),
                email: (!meta.user_name.is_empty()).then_some(meta.user_name),
                color,
                avatar_path: None,
                is_default: default == Some(&path),
                available: available_kinds(&path, false, options.chromium_cookies),
                spaces: None,
            }
        })
        .collect()
}

type Ini = BTreeMap<String, BTreeMap<String, String>>;

fn ini(path: &Path) -> Ini {
    let mut sections = Ini::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return sections;
    };
    let mut section = String::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            section = rest.strip_suffix(']').map_or("", str::trim).to_owned();
        } else if let (false, Some((k, v))) = (section.is_empty(), line.split_once('=')) {
            sections
                .entry(section.clone())
                .or_default()
                .insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }
    sections
}

fn registered(root: &Path, text: &str, absolute: bool) -> Option<PathBuf> {
    if text.is_empty() || text.contains('\0') {
        return None;
    }
    let path = Path::new(text);
    if !absolute {
        return relative_directory(root, path);
    }
    (path.is_absolute() && path.is_dir())
        .then(|| path.canonicalize().ok())
        .flatten()
}

fn firefox_profiles(root: &Path) -> Vec<Profile> {
    let sections = ini(&root.join("profiles.ini"));
    let installs = ini(&root.join("installs.ini"));
    let install_defaults: HashSet<PathBuf> = sections
        .iter()
        .filter(|(name, _)| name.starts_with("Install"))
        .chain(installs.iter())
        .filter_map(|(_, vals)| vals.get("Default"))
        .filter_map(|t| registered(root, t, Path::new(t).is_absolute()))
        .collect();
    let mut ordered: Vec<_> = sections
        .iter()
        .filter(|(name, _)| numbered(name, "Profile"))
        .collect();
    ordered.sort_by_key(|(name, _)| name["Profile".len()..].parse::<u64>().unwrap_or(u64::MAX));
    let (mut found, mut profile_defaults, mut seen) = (Vec::new(), HashSet::new(), HashSet::new());
    for (id, vals) in ordered {
        let get = |k: &str| vals.get(k).map(String::as_str).unwrap_or("");
        let relative = get("IsRelative");
        if !matches!(relative, "" | "0" | "1") {
            continue;
        }
        let Some(path) = registered(root, get("Path"), relative == "0") else {
            continue;
        };
        if get("Default") == "1" {
            profile_defaults.insert(path.clone());
        }
        if seen.insert(path.clone()) {
            let name = match get("Name") {
                "" => id.clone(),
                n => n.to_owned(),
            };
            found.push((id.clone(), name, path));
        }
    }
    let defaults = if found.iter().any(|(_, _, p)| install_defaults.contains(p)) {
        install_defaults
    } else {
        profile_defaults
    };
    found
        .into_iter()
        .map(|(id, name, path)| Profile {
            id,
            name,
            path: path.to_string_lossy().into_owned(),
            email: None,
            color: None,
            avatar_path: None,
            is_default: defaults.contains(&path),
            available: available_kinds(&path, true, false),
            spaces: None,
        })
        .collect()
}

fn attach_arc(profiles: &mut [Profile], sidebar_path: &Path) {
    let Ok(sidebar) = crate::arc::arc_sidebar_data(sidebar_path) else {
        return;
    };
    for profile in profiles {
        let summaries: Vec<SpaceSummary> = sidebar
            .spaces
            .iter()
            .filter(|s| s.profile_id == profile.id)
            .map(|s| SpaceSummary {
                id: s.id.clone(),
                name: s.name.clone(),
                color: s.color.clone(),
                emoji: s.emoji.clone(),
                icon: s.icon.clone(),
                pinned_count: s.pinned.iter().map(BookmarkNode::link_count).sum(),
                tab_count: s.tabs.len(),
            })
            .collect();
        profile.available.retain(|k| k != "tabs");
        if !summaries.is_empty() {
            profile
                .available
                .extend(["spaces", "pinnedTabs", "tabs"].map(str::to_owned));
            profile.spaces = Some(summaries);
        }
        if sidebar
            .favorites
            .get(&profile.id)
            .is_some_and(|favs| !favs.is_empty())
        {
            profile.available.push("favorites".into());
        }
    }
}

pub(crate) fn discover_profiles(root: &Path, options: &DiscoveryOptions<'_>) -> Vec<Profile> {
    let mut profiles = if options.firefox {
        firefox_profiles(root)
    } else {
        chromium_profiles(root, options)
    };
    if let Some(sidebar) = options.arc_sidebar {
        attach_arc(&mut profiles, sidebar);
    }
    profiles.sort_by_key(|p| !p.is_default);
    profiles
}

/// A browser's profiles in its data folder, the default first.
pub fn profiles(root: &Path, options: &DiscoveryOptions<'_>) -> Value {
    to_value(discover_profiles(root, options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn options(firefox: bool) -> DiscoveryOptions<'static> {
        DiscoveryOptions {
            firefox,
            root_is_profile: false,
            root_id: "Root",
            chromium_cookies: false,
            arc_sidebar: None,
        }
    }

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn ids(profiles: &Value) -> Vec<&str> {
        profiles
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn chromium_profiles_follow_local_state_and_stay_in_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Chrome");
        put(&root.join("Default/Preferences"), "{}");
        put(&root.join("Profile 1/History"), "");
        std::fs::create_dir_all(root.join("Profile 2")).unwrap();
        put(&dir.path().join("elsewhere/Preferences"), "{}");
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("elsewhere"), root.join("Profile 3")).unwrap();
        put(
            &root.join("Local State"),
            &json!({"profile": {"last_used": "Profile 1", "info_cache": {
                "Profile 1": {"name": "Work", "user_name": "w@example.test", "profile_highlight_color": -16776961},
                "../elsewhere": {},
            }}})
            .to_string(),
        );
        let found = profiles(&root, &options(false));
        assert_eq!(ids(&found), ["Profile 1", "Default"]);
        assert_eq!(found[0]["email"], "w@example.test");
        assert_eq!(found[0]["color"], "#0000FF");
        assert_eq!(found[0]["isDefault"], true);
        assert_eq!(found[1]["name"], "Default");
    }

    #[test]
    fn a_root_profile_needs_profile_data() {
        let dir = tempfile::tempdir().unwrap();
        let opera = DiscoveryOptions {
            root_is_profile: true,
            ..options(false)
        };
        put(&dir.path().join("Local State"), "{}");
        assert_eq!(profiles(dir.path(), &opera), json!([]));
        put(&dir.path().join("Bookmarks"), "{}");
        put(&dir.path().join("_side_profiles/abc/Preferences"), "{}");
        let found = profiles(dir.path(), &opera);
        assert_eq!(ids(&found), ["Root", "_side_profiles/abc"]);
        assert_eq!(found[0]["isDefault"], true);
    }

    #[test]
    fn firefox_install_defaults_win_unless_stale() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("a.default")).unwrap();
        std::fs::create_dir_all(root.join("b.release")).unwrap();
        put(&root.join("b.release/places.sqlite"), "");
        let registry = "\u{feff}[Profile0]\nName=Main\nIsRelative=1\nPath=a.default\nDefault=1\n\
                        [Profile1]\nName=Release\nPath=b.release\n[Profile2]\nPath=../x\n[Profile3]\nIsRelative=no\nPath=a.default\n";
        put(
            &root.join("profiles.ini"),
            &format!("{registry}[InstallX]\nDefault=b.release\n"),
        );
        let found = profiles(root, &options(true));
        assert_eq!(ids(&found), ["Profile1", "Profile0"]);
        assert_eq!(found[0]["available"], json!(["bookmarks", "history"]));
        put(
            &root.join("profiles.ini"),
            &format!("{registry}[InstallX]\nDefault=missing\n"),
        );
        assert_eq!(
            ids(&profiles(root, &options(true))),
            ["Profile0", "Profile1"]
        );
    }

    #[test]
    fn tabs_need_a_session_file_and_chromium_cookies_the_option() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path();
        std::fs::create_dir_all(profile.join("Sessions")).unwrap();
        put(&profile.join("Cookies"), "");
        assert_eq!(available(profile, false, false), json!([]));
        put(&profile.join("Sessions/Session_13300000000000000"), "");
        assert_eq!(available(profile, false, true), json!(["tabs", "cookies"]));
    }
}
