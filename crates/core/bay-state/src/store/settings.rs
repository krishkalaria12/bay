//! The settings as the app loads them (store/settings.ts `restoreSettings`, and browserStore.ts hydrate's checks):
//! the defaults under what was saved, older builds' names moved to today's, and values that can't be used replaced.

use serde_json::{Map, Value, json};

use super::Settings;
use super::engines::registrable_domain;
use super::link_rules::{normalize_external_link_rules, normalize_link_destination};

/// A rule's site as typed (a host, an address or a domain), as its registrable domain; None for anything else.
pub fn site_from_input(input: &str) -> Option<String> {
    let text = input.trim().to_lowercase();
    if text.is_empty() {
        return None;
    }
    let has_scheme = text.find("://").is_some_and(|at| {
        at > 0
            && text[..at]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-_".contains(c))
    });
    let address = if has_scheme {
        text.clone()
    } else {
        format!("https://{text}")
    };
    let host = url::Url::parse(&address).ok()?.host_str()?.to_owned();
    let ok = host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && host.chars().any(|c| c.is_ascii_alphanumeric())
        && !host.starts_with('.')
        && !host.contains("..");
    ok.then(|| registrable_domain(&host))
}

/// A site kept awake, as its host: web pages only, with a dot (or localhost), no wildcards or sign-in.
pub fn normalize_awake_site(input: &str) -> Option<String> {
    let value = input.trim();
    if value.is_empty() || value.contains(char::is_whitespace) || value.contains('*') {
        return None;
    }
    let address = if value.contains("://") {
        value.to_owned()
    } else {
        format!("https://{value}")
    };
    let url = url::Url::parse(&address).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let host = url.host_str()?.to_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host).to_owned();
    (!host.is_empty() && (host.contains('.') || host == "localhost" || host.starts_with('[')))
        .then_some(host)
}

pub const SYNCED_SETTINGS: [&str; 45] = [
    "warnBeforeQuitting",
    "warnBeforeClosingWindow",
    "searchEngine",
    "searchShortcutMode",
    "customSearchUrl",
    "customSearchEngines",
    "searchSuggestions",
    "calculatorEnabled",
    "commandBarPreference",
    "tabLayout",
    "hideToolbarWhileScrolling",
    "newTabPosition",
    "warnBeforeClosingLastTab",
    "warnBeforeMovingTabsToSpace",
    "tabReorderHaptics",
    "extendWebsiteColor",
    "cmdClickCreatesTabGroup",
    "optShiftClickOpensInGroup",
    "autoGroupMeetingTabs",
    "tidyTabTitles",
    "tidyTabs",
    "cleanUpInactiveTabsAfterHours",
    "awakeSites",
    "tidyDownloads",
    "mutedSites",
    "autoPictureInPicture",
    "noAutoPictureInPictureSites",
    "previewFolders",
    "previewGmail",
    "previewGithub",
    "showFullUrl",
    "bookmarksBar",
    "appearance",
    "density",
    "addressBar",
    "sidebarPosition",
    "shortcuts",
    // Engine choice: only a Mac reads these; Windows and Linux keep every page in Chromium.
    "engineMode",
    "defaultEngine",
    "siteEngines",
    "streamingInWebKit",
    "protectedVideoFallback",
    "engineSwitchKeepsPage",
    "engineSwitchCarriesSignIns",
    "webKitFraudWarnings",
];

/// Every managed key resets to its platform default. Unlisted keys survive restore,
/// but are neither remotely writable nor eligible for sync.
pub struct SettingDescriptor {
    name: &'static str,
    pub default: &'static Value,
    pub synced: bool,
}

impl Settings {
    pub fn descriptor(name: &str) -> Option<SettingDescriptor> {
        let (name, default) = Self::defaults().get_key_value(name)?;
        Some(SettingDescriptor {
            name,
            default,
            synced: SYNCED_SETTINGS.contains(&name.as_str()),
        })
    }
}

/// Iterate in document order. The last valid spelling of a domain wins.
fn engine_rules(value: &Value, restoring: bool) -> Option<Value> {
    let mut rules = Map::new();
    for (site, choice) in value.as_object()? {
        let domain = site_from_input(site)
            .filter(|_| matches!(choice.as_str(), Some("chromium" | "webkit")));
        if let Some(domain) = domain {
            rules.insert(domain, choice.clone());
        } else if !restoring {
            return None;
        }
    }
    Some(Value::Object(rules))
}

impl SettingDescriptor {
    pub fn decode(&self, value: &Value) -> Option<Value> {
        let valid = match self.name {
            "siteEngines" => return engine_rules(value, false),
            "engineMode" => matches!(value.as_str(), Some("automatic" | "chromium" | "webkit")),
            "defaultEngine" => matches!(value.as_str(), Some("chromium" | "webkit")),
            "protectedVideoFallback" => matches!(value.as_str(), Some("ask" | "move" | "stay")),
            "cleanUpInactiveTabsAfterHours" | "littleBayPutAwayAfterHours" => {
                value.is_null()
                    || value
                        .as_f64()
                        .is_some_and(|h| super::PositiveHours::try_from(h).is_ok())
            }
            "interfaceScale" => matches!(value.as_str(), Some("100" | "110" | "125")),
            "density" => matches!(value.as_str(), Some("comfortable" | "compact")),
            "searchShortcutMode" => matches!(value.as_str(), Some("arc" | "duckduckgo")),
            "appearance" => matches!(value.as_str(), Some("auto" | "light" | "dark")),
            "tabLayout" => matches!(value.as_str(), Some("sidebar" | "top")),
            "addressBar" => matches!(value.as_str(), Some("sidebar" | "toolbar")),
            "sidebarPosition" => matches!(value.as_str(), Some("left" | "right")),
            "newTabPosition" => matches!(value.as_str(), Some("top" | "bottom")),
            "bookmarksBar" => matches!(value.as_str(), Some("always" | "newTab" | "never")),
            "commandBarPreference" => matches!(value.as_str(), Some("website" | "search")),
            "littleBayShortcut" => {
                value.is_null() || value.get("key").is_some_and(Value::is_string)
            }
            "externalLinkDefault" => value.is_null() || normalize_link_destination(value).is_some(),
            "littleBaySize" => value.as_array().is_some_and(|a| {
                a.len() == 2 && a.iter().all(|n| n.as_f64().is_some_and(|x| x > 0.0))
            }),
            "awakeSites" | "mutedSites" | "noAutoPictureInPictureSites" => value
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string)),
            _ => std::mem::discriminant(value) == std::mem::discriminant(self.default),
        };
        valid.then(|| value.clone())
    }
}

const LEGACY_SHORTCUTS: [(&str, &str); 9] = [
    ("newSmallYahu", "newLittleBay"),
    ("newHarbor", "newLittleBay"),
    ("toggleOpenLinksInSmallYahu", "toggleOpenLinksInLittleBay"),
    ("toggleOpenLinksInHarbor", "toggleOpenLinksInLittleBay"),
    ("moveTabToProfile", "moveTabToSpace"),
    ("switchProfile", "switchSpace"),
    ("nextProfile", "nextSpace"),
    ("previousProfile", "previousSpace"),
    ("openProfileMenu", "openSpaceMenu"),
];

impl Settings {
    /// The interface uses its own scale, local to this device and independent of website zoom.
    pub fn interface_scale(&self) -> f32 {
        match self.str("interfaceScale") {
            Some("110") => 1.1,
            Some("125") => 1.25,
            _ => 1.,
        }
    }

    /// The saved settings as the app loads them.
    pub fn restore(saved: Map<String, Value>) -> Self {
        let mut current = saved;
        let take = |c: &mut Map<String, Value>, k: &str| c.shift_remove(k);
        let default_profile = take(&mut current, "defaultProfileId");
        let warn_profile = take(&mut current, "warnBeforeMovingTabsToProfile");
        let harbor = take(&mut current, "openLinksInHarbor");
        let harbor_size = take(&mut current, "harborSize");
        let small_yahu = take(&mut current, "openLinksInSmallYahu");
        let small_yahu_size = take(&mut current, "smallYahuSize");
        take(&mut current, "pageEngine");
        take(&mut current, "websiteEngines");
        let mut settings = Self::defaults().clone();
        for (k, v) in &current {
            let decoded = match (k.as_str(), Self::descriptor(k)) {
                ("siteEngines", _) => engine_rules(v, true),
                // check_loaded salvages usable entries in mixed lists.
                ("awakeSites", _) | (_, None) => Some(v.clone()),
                (_, Some(setting)) => setting.decode(v),
            };
            if let Some(value) = decoded {
                settings.insert(k.clone(), value);
            }
        }
        if !current.contains_key("defaultSpaceId")
            && let Some(id) = default_profile.filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        {
            settings.insert("defaultSpaceId".into(), id);
        }
        if !current.contains_key("warnBeforeMovingTabsToSpace")
            && let Some(warn) = warn_profile.filter(Value::is_boolean)
        {
            settings.insert("warnBeforeMovingTabsToSpace".into(), warn);
        }
        if !current.contains_key("openLinksInLittleBay")
            && let Some(open) = harbor.or(small_yahu).filter(Value::is_boolean)
        {
            settings.insert("openLinksInLittleBay".into(), open);
        }
        let size = harbor_size.or(small_yahu_size);
        let valid = size.as_ref().and_then(Value::as_array).is_some_and(|a| {
            a.len() == 2
                && a.iter()
                    .all(|n| n.as_f64().is_some_and(|n| n.is_finite() && n > 0.0))
        });
        if !current.contains_key("littleBaySize") && valid {
            settings.insert("littleBaySize".into(), size.unwrap_or_default());
        }
        let mut shortcuts = settings
            .get("shortcuts")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (legacy, name) in LEGACY_SHORTCUTS {
            if let Some(binding) = shortcuts
                .shift_remove(legacy)
                .filter(|b| !b.is_null() && b != &json!(""))
                && shortcuts
                    .get(name)
                    .is_none_or(|b| b.is_null() || b == &json!(""))
            {
                shortcuts.insert(name.to_owned(), binding);
            }
        }
        settings.insert("shortcuts".into(), Value::Object(shortcuts));
        let mut restored = Self(settings);
        restored.check_loaded();
        restored
    }

    /// Normalize lists and link destinations after applying the managed defaults.
    fn check_loaded(&mut self) {
        // The rules that are fine to use, each id once, as saved but with their pattern trimmed.
        let usable = normalize_external_link_rules(self.value("externalLinkRules"));
        let mut kept: Vec<Value> = Vec::new();
        for rule in self
            .value("externalLinkRules")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let id = rule.get("id").and_then(Value::as_str);
            let fine = id.is_some_and(|id| usable.iter().any(|x| x.id == id));
            if !fine
                || kept
                    .iter()
                    .any(|k| k.get("id").and_then(Value::as_str) == id)
            {
                continue;
            }
            let mut rule = rule.clone();
            if let Some(pattern) = rule
                .get("pattern")
                .and_then(Value::as_str)
                .map(|p| p.trim().to_owned())
            {
                rule["pattern"] = json!(pattern);
            }
            kept.push(rule);
        }
        self.set("externalLinkRules", kept);
        let saved = self.0.get("awakeSites").filter(|v| v.is_array());
        let source = saved.or_else(|| Self::defaults().get("awakeSites"));
        let mut unique: Vec<String> = Vec::new();
        for site in source
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(normalize_awake_site)
        {
            if !unique.contains(&site) {
                unique.push(site);
            }
        }
        self.set("awakeSites", unique);
        let destination = self
            .0
            .get("externalLinkDefault")
            .and_then(normalize_link_destination);
        let value = destination.map_or(Value::Null, |d| link_destination_value(&d));
        self.0.insert("externalLinkDefault".into(), value);
        super::adaptive_dark::normalize(self);
    }
}

pub(crate) fn link_destination_value(d: &super::LinkDestination) -> Value {
    use super::LinkDestination as D;
    match d {
        D::Space {
            space_id,
            sync_profile_id: Some(sync),
        } => json!({ "kind": "space", "spaceId": space_id, "syncProfileId": sync }),
        D::Space {
            space_id,
            sync_profile_id: None,
        } => json!({ "kind": "space", "spaceId": space_id }),
        D::LittleBay => json!({ "kind": "littleBay" }),
        D::MostRecentSpace => json!({ "kind": "mostRecentSpace" }),
        D::NewWindow => json!({ "kind": "newWindow" }),
    }
}

/// A custom search engine as Settings › Search edits it: name, shortcut and address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EngineInput {
    pub name: String,
    pub keyword: String,
    pub url: String,
}

impl super::Browser {
    /// Makes an engine the default (setSearchEngine), if there is one by that id.
    pub fn set_search_engine(&mut self, id: &str) {
        if self.settings.search_engines().iter().any(|e| e.id == id) {
            self.update_settings([("searchEngine".to_owned(), json!(id))]);
        }
    }

    fn custom_engines(&self) -> Vec<Value> {
        self.settings
            .value("customSearchEngines")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    fn engine_record(input: &EngineInput, id: &str) -> Value {
        json!({
            "id": id,
            "name": input.name.trim(),
            "keyword": input.keyword.trim().to_lowercase(),
            "url": input.url.trim(),
        })
    }

    /// Adds a custom engine (addCustomEngine): its id, or why it can't be saved.
    pub fn add_custom_engine(&mut self, input: &EngineInput) -> Result<String, String> {
        let engines = self.settings.search_engines();
        if let Some(error) = bay_core::input::engines::validate_engine(
            &input.name,
            &input.keyword,
            &input.url,
            &engines,
            None,
        ) {
            return Err(error);
        }
        let id = self.new_id("engine");
        let mut list = self.custom_engines();
        list.push(Self::engine_record(input, &id));
        self.update_settings([("customSearchEngines".to_owned(), Value::Array(list))]);
        Ok(id)
    }

    /// Changes a custom engine (updateCustomEngine); why not, when it can't.
    pub fn update_custom_engine(&mut self, id: &str, input: &EngineInput) -> Result<(), String> {
        let mut list = self.custom_engines();
        let Some(at) = list
            .iter()
            .position(|e| e.get("id").and_then(Value::as_str) == Some(id))
        else {
            return Err("This search engine no longer exists.".to_owned());
        };
        let engines = self.settings.search_engines();
        if let Some(error) = bay_core::input::engines::validate_engine(
            &input.name,
            &input.keyword,
            &input.url,
            &engines,
            Some(id),
        ) {
            return Err(error);
        }
        list[at] = Self::engine_record(input, id);
        self.update_settings([("customSearchEngines".to_owned(), Value::Array(list))]);
        Ok(())
    }

    /// Removes a custom engine (removeCustomEngine); the default goes back to the app's when it was this one.
    pub fn remove_custom_engine(&mut self, id: &str) {
        let list: Vec<Value> = self
            .custom_engines()
            .into_iter()
            .filter(|e| e.get("id").and_then(Value::as_str) != Some(id))
            .collect();
        let mut patch = vec![("customSearchEngines".to_owned(), Value::Array(list))];
        if self.settings.str("searchEngine") == Some(id) {
            let default = Settings::defaults()
                .get("searchEngine")
                .cloned()
                .unwrap_or(json!("google"));
            patch.push(("searchEngine".to_owned(), default));
        }
        self.update_settings(patch);
    }
}
