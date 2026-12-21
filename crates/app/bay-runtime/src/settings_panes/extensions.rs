//! Settings › Extensions (Extensions.tsx, @bay/chromium extensions.ts): a space's installed extensions as
//! nn_extensions_list answers them, and their details.

use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::{lossy_bool, lossy_string, lossy_strings, non_empty_opt, parse_array};

/// The Chrome Web Store's extensions, which Open Web Store opens.
pub const WEB_STORE: &str = "https://chromewebstore.google.com/category/extensions";

fn default_true() -> bool {
    true
}
fn is_from_store<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(String::deserialize(d).is_ok_and(|s| s == "FROM_STORE"))
}
fn opt_bool<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    Ok(Option::<bool>::deserialize(d).ok().flatten())
}
fn bool_or_true<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(bool::deserialize(d).unwrap_or(true))
}

/// An installed extension (InstalledExtension), as the pane shows it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Extension {
    #[serde(deserialize_with = "lossy_string")]
    pub id: String,
    #[serde(deserialize_with = "lossy_string")]
    pub name: String,
    #[serde(deserialize_with = "lossy_string")]
    pub version: String,
    #[serde(deserialize_with = "lossy_string")]
    pub description: String,
    #[serde(deserialize_with = "lossy_bool")]
    pub enabled: bool,
    /// Its icon, a data: address.
    #[serde(deserialize_with = "lossy_string")]
    pub icon: String,
    #[serde(deserialize_with = "lossy_strings")]
    pub permissions: Vec<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub site_access: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub options_url: Option<String>,
    #[serde(deserialize_with = "lossy_bool")]
    pub pinned: bool,
    #[serde(deserialize_with = "lossy_bool")]
    pub incognito: bool,
    /// Chrome lets it run in private windows; None when it didn't say.
    #[serde(deserialize_with = "opt_bool")]
    pub incognito_allowed: Option<bool>,
    #[serde(default = "default_true", deserialize_with = "bool_or_true")]
    pub may_modify: bool,
    #[serde(deserialize_with = "lossy_strings")]
    pub errors: Vec<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub path: Option<String>,
    #[serde(rename = "location", deserialize_with = "is_from_store")]
    pub from_web_store: bool,
    /// Its manifest's toolbar action (the list NNCoreServices reads adds these): whether it has one, its popup page,
    /// title and icon (a data: address), its side panel's page, and whether its pages run split in private windows.
    #[serde(deserialize_with = "opt_bool")]
    pub has_action: Option<bool>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub popup: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub action_title: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub action_icon: Option<String>,
    #[serde(deserialize_with = "non_empty_opt")]
    pub side_panel: Option<String>,
    #[serde(deserialize_with = "lossy_bool")]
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
        parse_array(answer, "extensions")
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
