//! Settings › Extensions (Extensions.tsx, @bay/chromium extensions.ts): a space's installed extensions as
//! nn_extensions_list answers them, and their details.

use serde_json::Value;

use super::{flag, optional_text, text, texts};

/// The Chrome Web Store's extensions, which Open Web Store opens.
pub const WEB_STORE: &str = "https://chromewebstore.google.com/category/extensions";

/// An installed extension (InstalledExtension), as the pane shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub enabled: bool,
    /// Its icon, a data: address.
    pub icon: String,
    pub permissions: Vec<String>,
    pub site_access: Option<String>,
    pub options_url: Option<String>,
    pub pinned: bool,
    pub incognito: bool,
    /// Chrome lets it run in private windows; None when it didn't say.
    pub incognito_allowed: Option<bool>,
    pub may_modify: bool,
    pub errors: Vec<String>,
    pub path: Option<String>,
    pub from_web_store: bool,
    /// Its manifest's toolbar action (the list NNCoreServices reads adds these): whether it has one, its popup page,
    /// title and icon (a data: address), its side panel's page, and whether its pages run split in private windows.
    pub has_action: Option<bool>,
    pub popup: Option<String>,
    pub action_title: Option<String>,
    pub action_icon: Option<String>,
    pub side_panel: Option<String>,
    pub incognito_split: bool,
}

/// Where its site access can be set (SITE_ACCESS): the pane's value and title, and Chrome's name for it.
pub const SITE_ACCESS: [(&str, &str, &str); 3] = [
    ("allSites", "On all sites", "ON_ALL_SITES"),
    ("specificSites", "On specific sites", "ON_SPECIFIC_SITES"),
    ("onClick", "On click", "ON_CLICK"),
];

impl Extension {
    /// The list nn_extensions_list answers; None for an error.
    pub fn parse_list(answer: &Value) -> Option<Vec<Self>> {
        let list = answer.get("extensions")?.as_array()?;
        Some(
            list.iter()
                .filter(|e| e.is_object())
                .map(|e| Self {
                    id: text(e, "id"),
                    name: text(e, "name"),
                    version: text(e, "version"),
                    description: text(e, "description"),
                    enabled: flag(e, "enabled"),
                    icon: text(e, "icon"),
                    permissions: texts(e, "permissions"),
                    site_access: optional_text(e, "siteAccess"),
                    options_url: optional_text(e, "optionsUrl"),
                    pinned: flag(e, "pinned"),
                    incognito: flag(e, "incognito"),
                    incognito_allowed: e.get("incognitoAllowed").and_then(Value::as_bool),
                    may_modify: e.get("mayModify").and_then(Value::as_bool).unwrap_or(true),
                    errors: texts(e, "errors"),
                    path: optional_text(e, "path"),
                    from_web_store: text(e, "location") == "FROM_STORE",
                    has_action: e.get("hasAction").and_then(Value::as_bool),
                    popup: optional_text(e, "popup"),
                    action_title: optional_text(e, "actionTitle"),
                    action_icon: optional_text(e, "actionIcon"),
                    side_panel: optional_text(e, "sidePanel"),
                    incognito_split: flag(e, "incognitoSplit"),
                })
                .collect(),
        )
    }

    /// Beside its name in the list: its version, and Developer for one not from the store.
    pub fn version_note(&self) -> String {
        format!(
            "  {}{}",
            self.version,
            if self.from_web_store {
                ""
            } else {
                " · Developer"
            }
        )
    }

    /// The list row's line: the first error of one turned off by it, else its description.
    pub fn row_description(&self) -> &str {
        match self.errors.first() {
            Some(error) if !self.enabled => error,
            _ => &self.description,
        }
    }

    /// The details' line under its name.
    pub fn detail_line(&self) -> String {
        format!(
            "Version {}{}",
            self.version,
            if self.from_web_store {
                " · Chrome Web Store"
            } else {
                " · Unpacked"
            }
        )
    }

    /// Its site access as the pop-up's value (siteAccessOf).
    pub fn site_access_choice(&self) -> &'static str {
        match self.site_access.as_deref() {
            Some("ON_CLICK") => "onClick",
            Some("ON_SPECIFIC_SITES") => "specificSites",
            _ => "allSites",
        }
    }

    /// Its store page, for one from the store.
    pub fn web_store_url(&self) -> Option<String> {
        self.from_web_store
            .then(|| format!("https://chromewebstore.google.com/detail/{}", self.id))
    }

    /// Allow in Private Windows' line.
    pub fn incognito_description(&self) -> &'static str {
        if self.incognito_allowed == Some(false) {
            "This extension doesn't support private windows."
        } else {
            "Extensions can read and record your browsing in private windows."
        }
    }

    /// Whether Allow in Private Windows can be changed.
    pub fn incognito_editable(&self) -> bool {
        self.may_modify && self.incognito_allowed != Some(false)
    }

    /// The first five errors, a line each.
    pub fn errors_text(&self) -> Option<String> {
        (!self.errors.is_empty()).then(|| {
            self.errors
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        })
    }
}

/// What Remove Extension's question says: a store extension's data goes with it, an unpacked one's folder stays.
pub fn remove_message(from_web_store: bool) -> &'static str {
    if from_web_store {
        "Its data and settings will be removed too."
    } else {
        "The extension's folder stays on your Mac."
    }
}

/// Chrome's name for a site-access choice, for nn_extensions_configure.
pub fn site_access_value(choice: &str) -> &'static str {
    SITE_ACCESS
        .iter()
        .find(|(v, _, _)| *v == choice)
        .map_or("ON_ALL_SITES", |(_, _, chrome)| *chrome)
}

/// The image bytes of a data: address's base64 (an extension's icon).
pub fn data_url_bytes(url: &str) -> Option<(String, &str)> {
    let rest = url.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let mime = meta.strip_suffix(";base64")?;
    Some((mime.to_owned(), data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_extensions() {
        let list = Extension::parse_list(&json!({"extensions": [
            {"id": "abc", "name": "Dark Reader", "version": "4.9", "description": "Dark", "enabled": true,
             "location": "FROM_STORE", "siteAccess": "ON_CLICK", "incognitoAllowed": true, "mayModify": true,
             "permissions": ["storage"], "errors": []},
            {"id": "dev", "name": "Mine", "version": "0.1", "description": "Mine", "enabled": false,
             "location": "UNPACKED", "path": "/tmp/x", "errors": ["Bad manifest"], "incognitoAllowed": false}
        ]}))
        .unwrap();
        let (store, dev) = (&list[0], &list[1]);
        assert_eq!(store.version_note(), "  4.9");
        assert_eq!(dev.version_note(), "  0.1 · Developer");
        assert_eq!(store.row_description(), "Dark");
        assert_eq!(dev.row_description(), "Bad manifest");
        assert_eq!(store.detail_line(), "Version 4.9 · Chrome Web Store");
        assert_eq!(dev.detail_line(), "Version 0.1 · Unpacked");
        assert_eq!(store.site_access_choice(), "onClick");
        assert_eq!(dev.site_access_choice(), "allSites");
        assert_eq!(
            store.web_store_url().unwrap(),
            "https://chromewebstore.google.com/detail/abc"
        );
        assert!(dev.web_store_url().is_none());
        assert!(!dev.incognito_editable());
        assert!(dev.incognito_description().contains("doesn't support"));
        assert_eq!(dev.errors_text().as_deref(), Some("Bad manifest"));
        assert!(Extension::parse_list(&json!({"error": "x"})).is_none());
        assert_eq!(site_access_value("specificSites"), "ON_SPECIFIC_SITES");
        assert!(remove_message(false).contains("folder stays"));
    }

    #[test]
    fn data_urls() {
        assert_eq!(
            data_url_bytes("data:image/png;base64,AAAA"),
            Some(("image/png".to_owned(), "AAAA"))
        );
        assert!(data_url_bytes("chrome://extension-icon/x").is_none());
    }
}
