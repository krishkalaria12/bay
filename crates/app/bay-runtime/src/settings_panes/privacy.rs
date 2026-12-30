//! Settings › Privacy (Privacy.tsx, OwnFilters.tsx, SecureDns.tsx, lib/secureDns.ts): the content blocker's
//! categories and lists, site permissions, apps allowed to open links, zoom levels and Secure DNS.

use serde_json::Value;

use super::{flag, grouped, optional_text, text, texts, without_scheme};
use crate::settings_nav::Setting;

/// A filter-list category: its switch's setting (none: only in Advanced), and its title in Advanced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Category {
    pub id: &'static str,
    pub toggle: Option<Setting>,
    pub section: &'static str,
}

/// The categories, in the order Advanced lists them (CATEGORIES).
pub const CATEGORIES: [Category; 6] = [
    Category {
        id: "ads",
        toggle: Some(Setting::BlockAds),
        section: "Ad blockers",
    },
    Category {
        id: "trackers",
        toggle: Some(Setting::BlockTrackers),
        section: "Trackers",
    },
    Category {
        id: "cookies",
        toggle: None,
        section: "Cookie banners",
    },
    Category {
        id: "annoyances",
        toggle: None,
        section: "Annoyances",
    },
    Category {
        id: "security",
        toggle: None,
        section: "Malware and scams",
    },
    Category {
        id: "regional",
        toggle: None,
        section: "Regional blockers",
    },
];

/// The person's own rules, a list of their own (MY_FILTERS_ID).
pub const MY_FILTERS_ID: &str = "my-filters";

/// A filter list (FilterList).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FilterList {
    pub id: String,
    pub title: String,
    pub category: String,
    pub enabled: bool,
    pub default_on: bool,
    pub filters: u64,
    /// A list the person added by its address.
    pub url: Option<String>,
}

/// The content blocker as the settings show it (ContentBlockerState).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Blocker {
    pub enabled: bool,
    pub version: String,
    pub lists: Vec<FilterList>,
    pub allowed_hosts: Vec<String>,
    pub allowed_pages: Vec<String>,
    pub network_filters: u64,
    pub cosmetic_filters: u64,
    /// What was saved couldn't be read: the blocker runs on its defaults, and changes last until Bay quits.
    pub unreadable: bool,
    /// The last change couldn't be saved.
    pub unsaved: bool,
}

fn count(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.).max(0.) as u64
}

impl Blocker {
    /// The blocker's state as NNCoreContentBlocker answers it; None for an error or something else.
    pub fn parse(v: &Value) -> Option<Self> {
        if v.get("error").is_some() || !v.is_object() {
            return None;
        }
        let lists = v
            .get("lists")
            .and_then(Value::as_array)
            .map(|lists| {
                lists
                    .iter()
                    .map(|l| FilterList {
                        id: text(l, "id"),
                        title: text(l, "title"),
                        category: text(l, "category"),
                        enabled: flag(l, "enabled"),
                        default_on: flag(l, "defaultOn"),
                        filters: count(l, "filters"),
                        url: optional_text(l, "url"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let stats = v.get("stats").cloned().unwrap_or(Value::Null);
        Some(Self {
            enabled: flag(v, "enabled"),
            version: text(v, "version"),
            lists,
            allowed_hosts: texts(v, "allowedHosts"),
            allowed_pages: texts(v, "allowedPages"),
            network_filters: count(&stats, "networkFilters"),
            cosmetic_filters: count(&stats, "cosmeticFilters"),
            unreadable: flag(v, "unreadable"),
            unsaved: flag(v, "unsaved"),
        })
    }

    pub fn list_on(&self, list: &FilterList) -> bool {
        list.enabled && (self.enabled || list.category == "security")
    }

    /// Selecting a security list leaves the ordinary blocker switch alone.
    pub fn enabling_list_turns_on_blocker(&self, id: &str) -> bool {
        !self.enabled && !self.lists_in("security").any(|list| list.id == id)
    }

    pub fn category_on(&self, category: &str) -> bool {
        self.lists_in(category).any(|list| self.list_on(list))
    }

    /// The lists of a category.
    pub fn lists_in<'a>(&'a self, category: &'a str) -> impl Iterator<Item = &'a FilterList> + 'a {
        self.lists.iter().filter(move |l| l.category == category)
    }

    /// Turning a category on or off (setCategory): the lists to change, in order, then the blocker's own switch when it
    /// changes. On turns on its default lists and those already on; off turns off those on.
    pub fn category_change(&self, category: &str, on: bool) -> (Vec<(String, bool)>, Option<bool>) {
        let lists = self
            .lists_in(category)
            .filter(|l| {
                if on {
                    l.default_on || l.enabled
                } else {
                    l.enabled
                }
            })
            .map(|l| (l.id.clone(), on))
            .collect();
        if category == "security" {
            return (lists, None);
        }
        let any_on = CATEGORIES.iter().filter(|c| c.id != "security").any(|c| {
            if c.id == category {
                on
            } else {
                self.category_on(c.id)
            }
        });
        (lists, (any_on != self.enabled).then_some(any_on))
    }

    /// The lists the person added by address (OwnFilters' custom).
    pub fn own_lists(&self) -> impl Iterator<Item = &FilterList> {
        self.lists
            .iter()
            .filter(|l| l.category == "custom" && l.url.is_some())
    }

    pub fn my_filters(&self) -> Option<&FilterList> {
        self.lists.iter().find(|l| l.id == MY_FILTERS_ID)
    }

    /// The line under the panes: how many rules are loaded.
    pub fn rules_loaded(&self) -> String {
        format!(
            "{} network and {} cosmetic rules loaded.",
            grouped(self.network_filters),
            grouped(self.cosmetic_filters)
        )
    }

    /// Advanced's footnote: whose blocker, and its version.
    pub fn footnote(&self) -> String {
        if self.version.is_empty() {
            return String::new();
        }
        format!(
            "Blocking by Bay’s own content blocker ({}). Its lists update on their own.",
            self.version
        )
    }
}

/// "1 filter", "12,345 filters" (filtersText).
pub fn filters_text(n: u64) -> String {
    format!(
        "{} {}",
        grouped(n),
        if n == 1 { "filter" } else { "filters" }
    )
}

/// A list's line in Advanced.
pub fn list_description(list: &FilterList) -> String {
    if list.default_on {
        format!("{} · On by default", filters_text(list.filters))
    } else {
        filters_text(list.filters)
    }
}

/// My filters' line: how many, or what it is.
pub fn my_filters_description(mine: Option<&FilterList>) -> String {
    match mine.filter(|l| l.enabled) {
        Some(l) => filters_text(l.filters),
        None => "Your own rules, in the same syntax as the lists.".to_owned(),
    }
}

/// My Filters' Import…: the imported rules on a line after the field's, blank parts dropped.
pub fn join_filters(current: &str, imported: &str) -> String {
    [current, imported]
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Add List's address check: http or https and no spaces.
pub fn valid_list_url(url: &str) -> bool {
    let url = url.trim();
    let rest = url
        .get(..8)
        .filter(|p| p.eq_ignore_ascii_case("https://"))
        .map(|_| &url[8..])
        .or_else(|| {
            url.get(..7)
                .filter(|p| p.eq_ignore_ascii_case("http://"))
                .map(|_| &url[7..])
        });
    rest.is_some_and(|r| !r.is_empty() && !r.contains(char::is_whitespace))
}

// MARK: Site permissions

/// The site settings a site's sheet lists, with their titles (SETTING_LABELS).
pub const SITE_SETTINGS: [(&str, &str); 17] = [
    ("popups", "Pop-ups and redirects"),
    ("camera", "Camera"),
    ("microphone", "Microphone"),
    ("location", "Location"),
    ("notifications", "Notifications"),
    ("sound", "Sound"),
    ("autoplay", "Autoplay"),
    ("javascript", "JavaScript"),
    ("images", "Images"),
    ("clipboard", "Clipboard"),
    ("automaticDownloads", "Automatic downloads"),
    ("cookies", "Cookies"),
    ("midi", "MIDI devices"),
    ("windowManagement", "Window management"),
    ("localFonts", "Fonts"),
    ("storageAccess", "Embedded content"),
    ("fileSystem", "File editing"),
];

/// A site setting's choices (VALUE_OPTIONS).
pub const SITE_VALUES: [(&str, &str); 4] = [
    ("default", "Default"),
    ("allow", "Allow"),
    ("block", "Block"),
    ("ask", "Ask"),
];

/// A row of a site's sheet: the setting, its title, the choice its pop-up shows, and what the default is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteSettingRow {
    pub kind: &'static str,
    pub title: &'static str,
    pub chosen: String,
    pub description: Option<String>,
}

/// The rows of a site's sheet, for the settings the engine has for it (nn_site_settings_get's `settings`).
pub fn site_setting_rows(settings: &Value) -> Vec<SiteSettingRow> {
    SITE_SETTINGS
        .iter()
        .filter_map(|(kind, title)| {
            let s = settings.get(*kind).filter(|s| s.is_object())?;
            let value = text(s, "value");
            let default = flag(s, "isDefault");
            Some(SiteSettingRow {
                kind,
                title,
                chosen: if default {
                    "default".to_owned()
                } else {
                    value.clone()
                },
                description: default.then(|| format!("Default ({value})")),
            })
        })
        .collect()
}

/// What Clear Site Data says it did (nn_site_data_clear's answer).
pub fn cleared_text(answer: &Value) -> String {
    if answer.get("error").is_some_and(|error| !error.is_null()) {
        return "Couldn’t clear site data. Try again.".to_owned();
    }
    match answer.get("cookies").and_then(Value::as_f64) {
        Some(n) => {
            let n = n as u64;
            format!(
                "Cleared {n} cookie{} and site data.",
                if n == 1 { "" } else { "s" }
            )
        }
        None => "Site data cleared.".to_owned(),
    }
}

/// An app a site may open without asking (ExternalAppAllowance).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppAllowance {
    pub origin: String,
    pub scheme: String,
    pub app: Option<String>,
    pub icon: Option<String>,
}

impl AppAllowance {
    pub fn parse_list(answer: &Value) -> Vec<Self> {
        answer
            .get("allowances")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|a| Self {
                        origin: text(a, "origin"),
                        scheme: text(a, "scheme"),
                        app: optional_text(a, "app"),
                        icon: optional_text(a, "icon"),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn title(&self) -> &str {
        without_scheme(&self.origin)
    }

    pub fn description(&self) -> String {
        format!(
            "Opens {}: links in {}",
            self.scheme,
            self.app
                .as_deref()
                .unwrap_or("an app that’s no longer installed")
        )
    }
}

/// The hosts with a zoom level, sorted, with the level as a percentage: nn_zoom_list's levels are Chrome's (steps of
/// 1.2), shown as factors as NNCoreServices rounds them.
pub fn zoom_rows(answer: &Value) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = answer
        .get("levels")
        .and_then(Value::as_object)
        .map(|levels| {
            levels
                .iter()
                .filter_map(|(host, level)| {
                    let factor = (1.2f64.powf(level.as_f64()?) * 100.).round() / 100.;
                    Some((host.clone(), format!("{}%", (factor * 100.).round() as i64)))
                })
                .collect()
        })
        .unwrap_or_default();
    rows.sort();
    rows
}

/// The origins with site settings (nn_site_settings_origins).
pub fn origins(answer: &Value) -> Vec<String> {
    texts(answer, "origins")
}

// MARK: Secure DNS

/// The providers Secure DNS offers (DNS_PROVIDERS): id, title, template.
pub const DNS_PROVIDERS: [(&str, &str, &str); 4] = [
    (
        "cloudflare",
        "Cloudflare (1.1.1.1)",
        "https://chrome.cloudflare-dns.com/dns-query",
    ),
    ("quad9", "Quad9", "https://dns.quad9.net/dns-query"),
    (
        "google",
        "Google Public DNS",
        "https://dns.google/dns-query{?dns}",
    ),
    ("mullvad", "Mullvad", "https://dns.mullvad.net/dns-query"),
];

const NEXTDNS_PREFIX: &str = "https://dns.nextdns.io/";

/// Secure DNS as Chrome keeps it (dns_over_https.mode and .templates).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecureDns {
    pub mode: String,
    pub templates: String,
    pub managed: bool,
}

impl SecureDns {
    /// From the two nn_prefs_get answers; a mode Chrome doesn't name reads as automatic.
    pub fn from_prefs(mode: &Value, templates: &Value) -> Self {
        let m = mode.get("value").and_then(Value::as_str).unwrap_or("");
        Self {
            mode: if matches!(m, "off" | "automatic" | "secure") {
                m.to_owned()
            } else {
                "automatic".to_owned()
            },
            templates: text(templates, "value"),
            managed: flag(mode, "managed") || flag(templates, "managed"),
        }
    }

    /// Which choice the saved setting is (choiceOf).
    pub fn choice(&self) -> String {
        if self.mode != "secure" {
            return self.mode.clone();
        }
        let t = self.templates.trim();
        if let Some((id, _, _)) = DNS_PROVIDERS.iter().find(|(_, _, tpl)| *tpl == t) {
            return (*id).to_owned();
        }
        if nextdns_id(t).is_some() {
            "nextdns".to_owned()
        } else {
            "custom".to_owned()
        }
    }

    /// The row's line: what the mode does, and a custom provider's address.
    pub fn description(&self) -> String {
        if self.managed {
            return "Set by your organization.".to_owned();
        }
        let what = match self.mode.as_str() {
            "off" => "Looks up sites with your network’s DNS server, unencrypted.",
            "secure" => {
                "Every lookup goes encrypted to this provider. If it can’t be reached, sites don’t load."
            }
            _ => {
                "Uses encrypted DNS when your network’s DNS server offers it, and plain DNS otherwise."
            }
        };
        if self.choice() == "custom" {
            format!("{what} {}", self.templates)
        } else {
            what.to_owned()
        }
    }
}

/// The pop-up's choices (OPTIONS): value, title, and whether a separator comes before it.
pub fn dns_options() -> Vec<(&'static str, &'static str, bool)> {
    let mut options = vec![("automatic", "Automatic", false), ("off", "Off", false)];
    options.extend(
        DNS_PROVIDERS
            .iter()
            .enumerate()
            .map(|(i, (id, title, _))| (*id, *title, i == 0)),
    );
    options.push(("nextdns", "NextDNS…", false));
    options.push(("custom", "Custom…", true));
    options
}

/// A provider's template, for a provider's choice.
pub fn provider_template(choice: &str) -> Option<&'static str> {
    DNS_PROVIDERS
        .iter()
        .find(|(id, _, _)| *id == choice)
        .map(|(_, _, t)| *t)
}

/// A NextDNS template's configuration ID (NEXTDNS).
pub fn nextdns_id(template: &str) -> Option<&str> {
    let prefix = template.get(..NEXTDNS_PREFIX.len())?;
    let id = &template[NEXTDNS_PREFIX.len()..];
    (prefix.eq_ignore_ascii_case(NEXTDNS_PREFIX) && valid_nextdns_id(id)).then_some(id)
}

fn valid_nextdns_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// A DoH URI template Chrome takes: https, with a host, and {?dns} if it has a variable at all (validTemplate).
pub fn valid_template(text: &str) -> bool {
    let t = text.trim();
    let Some(rest) = t
        .get(..8)
        .filter(|p| p.eq_ignore_ascii_case("https://"))
        .map(|_| &t[8..])
    else {
        return false;
    };
    let host_ok = rest
        .chars()
        .next()
        .is_some_and(|c| !c.is_whitespace() && !matches!(c, '/' | '{' | '}'));
    host_ok && (!t.contains('{') || t.contains("{?dns}"))
}

/// The template sheet's entry turned into a template, or what's wrong with it (TemplateSheet save).
pub fn template_from_entry(nextdns: bool, entry: &str) -> Result<String, &'static str> {
    let entry = entry.trim();
    if nextdns {
        return if valid_nextdns_id(entry) {
            Ok(format!("{NEXTDNS_PREFIX}{entry}"))
        } else {
            Err("Enter your configuration ID, like abc123.")
        };
    }
    if valid_template(entry) {
        Ok(entry.to_owned())
    } else {
        Err("Enter an https:// address, with {?dns} if it takes the query.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn imported_filters_follow_the_fields_on_their_own_line() {
        assert_eq!(
            join_filters("||a.com^", "||b.com^\n"),
            "||a.com^\n||b.com^\n"
        );
        assert_eq!(join_filters("  \n", "||b.com^"), "||b.com^");
        assert_eq!(join_filters("||a.com^", " "), "||a.com^");
    }

    fn blocker() -> Blocker {
        Blocker::parse(&json!({
            "enabled": true, "version": "1.2",
            "lists": [
                {"id": "easylist", "title": "EasyList", "category": "ads", "enabled": true, "defaultOn": true, "filters": 70000},
                {"id": "adguard", "title": "AdGuard", "category": "ads", "enabled": false, "defaultOn": false, "filters": 1},
                {"id": "easyprivacy", "title": "EasyPrivacy", "category": "trackers", "enabled": false, "defaultOn": true, "filters": 2},
                {"id": "mine", "title": "Mine", "category": "custom", "enabled": true, "defaultOn": false, "filters": 3, "url": "https://x.test/l.txt"},
                {"id": "my-filters", "title": "My filters", "category": "custom", "enabled": true, "defaultOn": false, "filters": 4}
            ],
            "allowedHosts": ["a.test"], "allowedPages": [],
            "stats": {"networkFilters": 12345, "cosmeticFilters": 6}
        }))
        .unwrap()
    }

    #[test]
    fn reads_the_blocker() {
        let b = blocker();
        assert!(b.category_on("ads"));
        assert!(!b.category_on("trackers"));
        assert_eq!(b.own_lists().count(), 1);
        assert_eq!(b.my_filters().map(|l| l.filters), Some(4));
        assert_eq!(
            b.rules_loaded(),
            "12,345 network and 6 cosmetic rules loaded."
        );
        assert!(b.footnote().contains("(1.2)"));
        assert!(Blocker::parse(&json!({"error": "x"})).is_none());
        assert!(!b.unreadable, "an engine that doesn't say so read them");
        assert!(
            Blocker::parse(&json!({"unreadable": true}))
                .unwrap()
                .unreadable
        );
    }

    #[test]
    fn security_lists_are_independent_of_ordinary_blocking() {
        let mut b = blocker();
        b.lists.push(FilterList {
            id: "curben-phishing".into(),
            category: "security".into(),
            enabled: true,
            ..Default::default()
        });
        assert_eq!(b.category_change("ads", false).1, Some(false));
        b.enabled = false;
        assert!(b.category_on("security"));
        assert!(!b.category_on("ads"));
        assert!(!b.enabling_list_turns_on_blocker("curben-phishing"));
        assert!(b.enabling_list_turns_on_blocker("easylist"));
        assert_eq!(b.category_change("security", true).1, None);
        b.lists.last_mut().unwrap().enabled = false;
        b.enabled = true;
        assert!(!b.category_on("security"));
    }

    #[test]
    fn category_changes() {
        let b = blocker();
        // On: its default lists and those on.
        assert_eq!(
            b.category_change("trackers", true),
            (vec![("easyprivacy".into(), true)], None)
        );
        // Off, with no other category on: the blocker goes off too.
        assert_eq!(
            b.category_change("ads", false),
            (vec![("easylist".into(), false)], Some(false))
        );
        let mut off = b.clone();
        off.enabled = false;
        assert_eq!(off.category_change("trackers", true).1, Some(true));
    }

    #[test]
    fn words() {
        assert_eq!(filters_text(1), "1 filter");
        assert_eq!(filters_text(70000), "70,000 filters");
        let b = blocker();
        assert_eq!(
            list_description(&b.lists[0]),
            "70,000 filters · On by default"
        );
        assert_eq!(my_filters_description(b.my_filters()), "4 filters");
        assert_eq!(
            my_filters_description(None),
            "Your own rules, in the same syntax as the lists."
        );
        assert!(valid_list_url("https://example.com/f.txt"));
        assert!(valid_list_url(" HTTP://x "));
        assert!(!valid_list_url("ftp://x"));
        assert!(!valid_list_url("https://a b"));
        assert!(!valid_list_url("https://"));
    }

    #[test]
    fn site_settings() {
        let rows = site_setting_rows(&json!({
            "camera": {"value": "ask", "isDefault": true},
            "popups": {"value": "allow", "isDefault": false},
        }));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, "popups");
        assert_eq!(rows[0].chosen, "allow");
        assert_eq!(rows[0].description, None);
        assert_eq!(rows[1].chosen, "default");
        assert_eq!(rows[1].description.as_deref(), Some("Default (ask)"));
        assert_eq!(
            cleared_text(&json!({"cookies": 1})),
            "Cleared 1 cookie and site data."
        );
        assert_eq!(
            cleared_text(&json!({"cookies": 3})),
            "Cleared 3 cookies and site data."
        );
        assert_eq!(
            cleared_text(&json!({"cookies": false})),
            "Site data cleared."
        );
        for error in [json!({"code": "failed"}), json!("no answer")] {
            assert_eq!(
                cleared_text(&json!({"error": error})),
                "Couldn’t clear site data. Try again."
            );
        }
    }

    #[test]
    fn apps_and_zoom() {
        let apps = AppAllowance::parse_list(&json!({"allowances": [
            {"origin": "https://zoom.us", "scheme": "zoommtg", "app": "zoom.us"},
            {"origin": "https://x.test", "scheme": "x"}
        ]}));
        assert_eq!(apps[0].title(), "zoom.us");
        assert_eq!(apps[0].description(), "Opens zoommtg: links in zoom.us");
        assert_eq!(
            apps[1].description(),
            "Opens x: links in an app that’s no longer installed"
        );
        let zoom = zoom_rows(&json!({"levels": {"b.test": 1.0, "a.test": -1.0}}));
        assert_eq!(
            zoom,
            vec![
                ("a.test".into(), "83%".into()),
                ("b.test".into(), "120%".into())
            ]
        );
    }

    #[test]
    fn secure_dns() {
        let dns = |mode: &str, t: &str| {
            SecureDns::from_prefs(&json!({"value": mode}), &json!({"value": t}))
        };
        assert_eq!(dns("automatic", "").choice(), "automatic");
        assert_eq!(dns("bogus", "").mode, "automatic");
        assert_eq!(
            dns("secure", "https://dns.quad9.net/dns-query").choice(),
            "quad9"
        );
        assert_eq!(
            dns("secure", "https://dns.nextdns.io/abc123").choice(),
            "nextdns"
        );
        let custom = dns("secure", "https://dns.example/q{?dns}");
        assert_eq!(custom.choice(), "custom");
        assert!(
            custom
                .description()
                .ends_with(" https://dns.example/q{?dns}")
        );
        assert!(
            SecureDns::from_prefs(&json!({"value": "off", "managed": true}), &json!({}))
                .description()
                .contains("organization")
        );
        assert!(valid_template("https://dns.example/dns-query"));
        assert!(valid_template("https://dns.example/q{?dns}"));
        assert!(!valid_template("https://dns.example/q{x}"));
        assert!(!valid_template("http://dns.example"));
        assert!(!valid_template("https:///x"));
        assert_eq!(
            template_from_entry(true, " abc123 "),
            Ok("https://dns.nextdns.io/abc123".into())
        );
        assert!(template_from_entry(true, "a-b").is_err());
        assert!(template_from_entry(false, "nope").is_err());
        assert_eq!(dns_options().len(), 8);
        assert_eq!(
            provider_template("google"),
            Some("https://dns.google/dns-query{?dns}")
        );
    }
}
