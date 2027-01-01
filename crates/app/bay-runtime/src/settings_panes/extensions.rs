//! Settings › Extensions (Extensions.tsx, @bay/chromium extensions.ts): a space's installed extensions as
//! nn_extensions_list answers them, and their details.

use bay_engine_api::calls::SiteAccess;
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

/// What its site access can be set to, with the pane's titles.
pub const SITE_ACCESS: [(SiteAccess, &str); 3] = [
    (SiteAccess::AllSites, "On all sites"),
    (SiteAccess::SpecificSites, "On specific sites"),
    (SiteAccess::OnClick, "On click"),
];

/// A site access by the name Chrome has for it (developerPrivate's HostAccess), which an extension's list and the bay
/// command use.
pub fn site_access_named(chrome: &str) -> Option<SiteAccess> {
    match chrome {
        "ON_ALL_SITES" => Some(SiteAccess::AllSites),
        "ON_SPECIFIC_SITES" => Some(SiteAccess::SpecificSites),
        "ON_CLICK" => Some(SiteAccess::OnClick),
        _ => None,
    }
}

impl Extension {
    /// The list the host glue reads (the engine's, with what each manifest's action says); None for an error.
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

    /// Its site access as the pop-up shows it (siteAccessOf).
    pub fn site_access_choice(&self) -> SiteAccess {
        let access = self.site_access.as_deref().and_then(site_access_named);
        access.unwrap_or(SiteAccess::AllSites)
    }

    /// Its store page, for one from the store.
    pub fn web_store_url(&self) -> Option<String> {
        self.from_web_store
            .then(|| format!("https://chromewebstore.google.com/detail/{}", self.id))
    }

    /// Allow in Private Windows' line.
    pub fn incognito_description(&self) -> &'static str {
        if self.incognito_allowed == Some(false) {
            "This extension doesn’t support Incognito windows."
        } else {
            "Extensions can read and record your browsing in Incognito windows."
        }
    }

    /// Whether Allow in Private Windows can be changed.
    pub fn incognito_editable(&self) -> bool {
        self.may_modify && self.incognito_allowed != Some(false)
    }

    /// The first five errors, a line each.
    pub fn errors_text(&self) -> Option<String> {
        (!self.errors.is_empty()).then(|| self.errors[..self.errors.len().min(5)].join("\n"))
    }
}

/// What Remove Extension's question says: a store extension's data goes with it, an unpacked one's folder stays.
pub fn remove_message(from_web_store: bool) -> &'static str {
    if from_web_store {
        "Its data and settings will be removed too."
    } else {
        "The extension’s folder stays on your Mac."
    }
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
    use bay_engine_api::Service;
    use bay_engine_api::calls::ExtensionsConfigure;

    #[test]
    fn site_access_is_read_by_chromes_names_and_set_by_the_engines() {
        let shown = |access: Option<&str>| {
            Extension {
                site_access: access.map(str::to_owned),
                ..Default::default()
            }
            .site_access_choice()
        };
        assert_eq!(shown(Some("ON_CLICK")), SiteAccess::OnClick);
        assert_eq!(shown(Some("ON_SPECIFIC_SITES")), SiteAccess::SpecificSites);
        assert_eq!(shown(None), SiteAccess::AllSites);
        for (access, sent) in [
            (SiteAccess::AllSites, "allSites"),
            (SiteAccess::SpecificSites, "specificSites"),
            (SiteAccess::OnClick, "onClick"),
        ] {
            assert_eq!(SiteAccess::named(sent), Some(access));
            let configure = ExtensionsConfigure {
                site_access: Some(access),
                ..Default::default()
            };
            assert_eq!(configure.to("").args["siteAccess"], sent);
        }
    }
}
