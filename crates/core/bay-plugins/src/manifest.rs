//! A plugin's `manifest.json`: what it is, what it may reach, the settings it asks for and what it adds to Bay. The
//! hosts hand the app the manifest as [`check`] returns it, with every default filled in, so the app reads one shape.

use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The manifest format this Bay reads.
pub const MANIFEST_VERSION: u64 = 1;
/// Opt-in declarations for the portable runtime. These packages cannot execute in v1.
pub use crate::capabilities_generated::{API_VERSION, NEXT_MANIFEST_VERSION};

fn legacy_version(version: &u64) -> bool {
    *version == MANIFEST_VERSION
}

/// How many of each thing a plugin can add.
const MAX_ITEMS: usize = 20;
const MAX_HOSTS: usize = 20;
const MAX_KEYWORDS: usize = 10;
const MAX_THEME_COLORS: usize = 3;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    // Preserve the exact v1 JSON shape consumed by native hosts.
    #[serde(skip_serializing_if = "legacy_version")]
    pub manifest_version: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_version: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<std::collections::BTreeSet<crate::capabilities::Capability>>,
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// The script the sandbox runs, relative to the plugin's folder.
    pub main: String,
    pub permissions: Permissions,
    pub settings: Vec<Setting>,
    pub contributes: Contributes,
}

fn de_needs<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    match Option::<String>::deserialize(d)?.as_deref().map(str::trim) {
        None | Some("") => Ok(false),
        Some("page") => Ok(true),
        Some(other) => Err(serde::de::Error::custom(format!(
            "needs \"{other}\" should be \"page\""
        ))),
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Permissions {
    /// Origins the plugin may fetch from through Bay: `https://host`, `https://*.host`, an optional port.
    pub hosts: Vec<String>,
    /// The address and title of the page a command runs on.
    pub tabs: bool,
    /// Deciding where links from other apps open.
    pub links: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Setting {
    pub key: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// "text", "secret" (kept in the system's keychain), "toggle" or "choice".
    #[serde(rename = "type")]
    pub kind: String,
    /// The value before the person sets one; null for a secret.
    pub default: Value,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<SettingOption>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SettingOption {
    pub value: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Contributes {
    pub commands: Vec<Command>,
    pub toolbar: Vec<ToolbarButton>,
    pub tab_menu: Vec<MenuItem>,
    pub sidebar_views: Vec<SidebarView>,
    pub live_sources: Vec<LiveSource>,
    pub themes: Vec<Theme>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Command {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub keywords: Vec<String>,
    /// Offered only on a web page.
    #[serde(
        rename(serialize = "page", deserialize = "needs"),
        deserialize_with = "de_needs"
    )]
    pub page: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct ToolbarButton {
    pub id: String,
    pub title: String,
    pub icon: String,
    /// What a click does: run a command, or open a sidebar view. Exactly one is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MenuItem {
    pub id: String,
    pub title: String,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SidebarView {
    pub id: String,
    pub title: String,
    pub icon: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LiveSource {
    pub id: String,
    pub name: String,
    /// The live folder kind it fills: "pullRequests" or "documents".
    pub kind: String,
    /// The site its items come from, for the folder's icon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Theme {
    pub id: String,
    pub name: String,
    /// One to three colours, "#RRGGBB".
    pub colors: Vec<String>,
}

impl Manifest {
    /// Never send a v2 plugin through the legacy bridge.
    pub fn legacy_runtime(&self) -> Result<(), String> {
        if self.manifest_version == MANIFEST_VERSION && self.api_version.is_none() {
            Ok(())
        } else {
            Err("unsupported_api: the legacy bridge requires manifestVersion 1; v2 requires the portable runtime".into())
        }
    }
}

/// Why a manifest was refused, in a sentence for Settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal(pub String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn refuse<T>(message: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal(message.into()))
}

/// A plugin's id: its folder's name and part of its sandbox's address.
pub fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();

    (2..=40).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        && !id.ends_with('-')
}

/// The id of something a plugin adds (a command, a button, a setting's key…).
pub fn valid_item_id(id: &str) -> bool {
    let bytes = id.as_bytes();

    (1..=40).contains(&bytes.len())
        && bytes[0].is_ascii_alphabetic()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
}

/// A symbol's name, as the app's icons take them ("hand.wave", "tray.full").
pub(crate) fn valid_icon(icon: &str) -> bool {
    (1..=60).contains(&icon.len())
        && icon
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.')
}

fn valid_color(color: &str) -> bool {
    color.len() == 7 && color.starts_with('#') && color[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// A host pattern as Bay keeps it, or None if it isn't one: lowercase, scheme and host (with `*.` for subdomains)
/// and a port when given. Plain http only for this computer.
pub fn host_pattern(pattern: &str) -> Option<String> {
    let lower = pattern.trim().to_ascii_lowercase();
    let (scheme, rest) = lower.split_once("://")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);

    if rest.is_empty() || rest.contains(['/', '?', '#', '@', '\\']) {
        return None;
    }

    let (host, port) = match rest.strip_prefix("[::1]") {
        Some(port) => ("[::1]", port),
        None => rest.find(':').map_or((rest, ""), |i| rest.split_at(i)),
    };
    let port = match port {
        "" => None,
        port => Some(
            port.strip_prefix(':')?
                .parse::<u16>()
                .ok()
                .filter(|p| *p > 0)?,
        ),
    };
    let bare = host.strip_prefix("*.").unwrap_or(host);
    let local = matches!(bare, "localhost" | "127.0.0.1" | "[::1]");

    if bare.is_empty()
        || bare.contains('*')
        || (host.starts_with("*.") && local)
        || !(local
            || bare.split('.').count() >= 2
                && bare.split('.').all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
    {
        return None;
    }

    match scheme {
        "https" => {}
        "http" if local => {}
        _ => return None,
    }

    Some(match port {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct RawManifest {
    manifest_version: Option<u64>,
    api_version: Option<u64>,
    capabilities: Option<Value>,
    id: String,
    name: String,
    version: String,
    description: String,
    author: Option<String>,
    main: String,
    permissions: Option<Permissions>,
    settings: Vec<Setting>,
    contributes: Contributes,
}

fn clean_str(s: &mut String, what: &str, key: &str, max: usize) -> Result<bool, Refusal> {
    let trimmed = s.trim();
    if trimmed.chars().count() > max || trimmed.chars().any(char::is_control) {
        return refuse(format!(
            "{what}'s {key} is longer than {max} characters or has control characters"
        ));
    }
    if trimmed.len() != s.len() {
        *s = trimmed.to_owned();
    }
    Ok(!s.is_empty())
}

fn req_str(s: &mut String, what: &str, key: &str, max: usize) -> Result<(), Refusal> {
    if !clean_str(s, what, key, max)? {
        return refuse(format!("{what} has no {key}"));
    }
    Ok(())
}

fn clean_opt(s: &mut Option<String>, what: &str, key: &str, max: usize) -> Result<(), Refusal> {
    if let Some(val) = s
        && !clean_str(val, what, key, max)?
    {
        *s = None;
    }
    Ok(())
}

fn check_id(s: &mut String, what: &str) -> Result<(), Refusal> {
    req_str(s, what, "id", 40)?;
    if !valid_item_id(s) {
        return refuse(format!(
            "{what}'s id \"{s}\" should be letters, digits, - or _"
        ));
    }
    Ok(())
}

fn check_icon(s: &mut String, what: &str, fallback: &str) -> Result<(), Refusal> {
    if !clean_str(s, what, "icon", 60)? {
        *s = fallback.to_owned();
    }
    if !valid_icon(s) {
        return refuse(format!("{what}'s icon \"{s}\" isn't a symbol name"));
    }
    Ok(())
}

fn check_len<T>(list: &[T], what: &str, key: &str, max: usize) -> Result<(), Refusal> {
    if list.len() > max {
        return refuse(format!("{what} has more than {max} {key}"));
    }
    Ok(())
}

/// Each id once in a list.
fn unique<'a>(ids: impl IntoIterator<Item = &'a String>, what: &str) -> Result<(), Refusal> {
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            return refuse(format!("Two {what} have the id \"{id}\""));
        }
    }
    Ok(())
}

/// A relative path inside the plugin's folder, made of plain names.
pub fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 512
        && !path.starts_with("__bay/")
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.starts_with('.')
                && !part.contains(['\\', ':', '\0'])
        })
}

/// The manifest in `text`, checked and with its defaults filled in.
pub fn check(text: &str) -> Result<Manifest, Refusal> {
    let mut raw: RawManifest = serde_json::from_str(text).map_err(|e| {
        Refusal(format!(
            "manifest.json isn't valid: {}",
            e.to_string().replace('`', "\"")
        ))
    })?;

    let manifest_version = match raw.manifest_version {
        Some(v @ (MANIFEST_VERSION | NEXT_MANIFEST_VERSION)) => v,
        Some(other) => {
            return refuse(format!(
                "Unsupported manifestVersion {other}; use 1 or 2, or update Bay"
            ));
        }
        None => return refuse("The manifest has no manifestVersion"),
    };
    let (api_version, capabilities) = if manifest_version == NEXT_MANIFEST_VERSION {
        if raw.api_version != Some(API_VERSION) {
            return refuse(
                "Unsupported or missing apiVersion; manifestVersion 2 requires apiVersion 1. Update Bay for newer APIs",
            );
        }
        if raw.permissions.is_some() {
            return refuse("manifestVersion 2 uses capabilities instead of permissions");
        }
        let caps: BTreeSet<_> = raw
            .capabilities
            .as_ref()
            .map(crate::capabilities::parse)
            .transpose()?
            .unwrap_or_default();
        (Some(API_VERSION), Some(caps))
    } else {
        if raw.api_version.is_some() || raw.capabilities.is_some() {
            return refuse("apiVersion and capabilities require manifestVersion 2");
        }
        (None, None)
    };

    req_str(&mut raw.id, "The manifest", "id", 40)?;
    if !valid_id(&raw.id) {
        return refuse(format!(
            "The id \"{}\" should be 2–40 lowercase letters, digits and dashes, starting with a letter",
            raw.id
        ));
    }
    if !clean_str(&mut raw.main, "The manifest", "main", 512)? {
        raw.main = "main.js".into();
    }
    if !valid_path(&raw.main) || !raw.main.ends_with(".js") {
        return refuse(format!(
            "main \"{}\" isn't a .js file in the plugin's folder",
            raw.main
        ));
    }
    req_str(&mut raw.name, "The manifest", "name", 60)?;
    req_str(&mut raw.version, "The manifest", "version", 20)?;
    clean_str(&mut raw.description, "The manifest", "description", 300)?;
    clean_opt(&mut raw.author, "The manifest", "author", 100)?;

    let mut permissions = raw.permissions.unwrap_or_default();
    check_len(&permissions.hosts, "permissions", "hosts", MAX_HOSTS)?;
    let mut hosts = Vec::new();
    for host in permissions.hosts {
        let pattern = host_pattern(&host).ok_or_else(|| {
            Refusal(format!(
                "The host \"{host}\" should look like https://api.example.com or https://*.example.com"
            ))
        })?;
        if !hosts.contains(&pattern) {
            hosts.push(pattern);
        }
    }
    permissions.hosts = hosts;

    check_len(&raw.settings, "The manifest", "settings", MAX_ITEMS)?;
    for (i, s) in raw.settings.iter_mut().enumerate() {
        check_setting(s, i)?;
    }
    unique(raw.settings.iter().map(|s| &s.key), "settings")?;

    check_contributes(&mut raw.contributes)?;

    Ok(Manifest {
        manifest_version,
        api_version,
        capabilities,
        id: raw.id,
        name: raw.name,
        version: raw.version,
        description: raw.description,
        author: raw.author,
        main: raw.main,
        permissions,
        settings: raw.settings,
        contributes: raw.contributes,
    })
}

fn check_setting(s: &mut Setting, index: usize) -> Result<(), Refusal> {
    let slot = format!("Setting {}", index + 1);
    req_str(&mut s.key, &slot, "key", 40)?;
    if !valid_item_id(&s.key) {
        return refuse(format!(
            "The setting key \"{}\" should be letters, digits, - or _",
            s.key
        ));
    }
    let what = format!("The setting \"{}\"", s.key);
    req_str(&mut s.kind, &what, "type", 10)?;
    req_str(&mut s.title, &what, "title", 60)?;
    clean_opt(&mut s.description, &what, "description", 300)?;

    if s.kind != "choice" {
        s.options.clear();
    }
    s.default = match s.kind.as_str() {
        "text" => match s.default.take() {
            Value::Null => Value::String(String::new()),
            Value::String(t) if t.chars().count() <= 4096 => Value::String(t),
            _ => return refuse(format!("{what}'s default isn't text")),
        },
        "secret" => {
            if !s.default.is_null() {
                return refuse(format!("{what} is a secret, so it can't have a default"));
            }
            Value::Null
        }
        "toggle" => match s.default.take() {
            Value::Null => Value::Bool(false),
            Value::Bool(on) => Value::Bool(on),
            _ => return refuse(format!("{what}'s default isn't true or false")),
        },
        "choice" => {
            check_len(&s.options, &what, "options", MAX_ITEMS)?;
            for (i, o) in s.options.iter_mut().enumerate() {
                let ow = format!("{what}'s option {}", i + 1);
                req_str(&mut o.value, &ow, "value", 100)?;
                req_str(&mut o.title, &ow, "title", 60)?;
            }
            if s.options.is_empty() {
                return refuse(format!("{what} is a choice with no options"));
            }
            unique(s.options.iter().map(|o| &o.value), "options")?;
            match s.default.take() {
                Value::Null => Value::String(s.options[0].value.clone()),
                Value::String(c) if s.options.iter().any(|o| o.value == c) => Value::String(c),
                _ => return refuse(format!("{what}'s default isn't one of its options")),
            }
        }
        other => {
            return refuse(format!(
                "{what}'s type \"{other}\" should be text, secret, toggle or choice"
            ));
        }
    };
    Ok(())
}

fn check_contributes(c: &mut Contributes) -> Result<(), Refusal> {
    check_len(&c.commands, "contributes", "commands", MAX_ITEMS)?;
    for (i, cmd) in c.commands.iter_mut().enumerate() {
        let w = format!("Command {}", i + 1);
        check_len(&cmd.keywords, &w, "keywords", MAX_KEYWORDS)?;
        for kw in &mut cmd.keywords {
            let k = kw.trim();
            if k.is_empty() || k.chars().count() > 40 {
                return refuse(format!("{w}'s keywords should be short text"));
            }
            *kw = k.to_owned();
        }
        check_id(&mut cmd.id, &w)?;
        req_str(&mut cmd.title, &w, "title", 60)?;
        check_icon(&mut cmd.icon, &w, "puzzlepiece.extension")?;
    }
    unique(c.commands.iter().map(|x| &x.id), "commands")?;
    let has_cmd = |id: &str, w: &str| {
        c.commands
            .iter()
            .any(|x| x.id == id)
            .then_some(())
            .ok_or_else(|| {
                Refusal(format!(
                    "{w} runs the command \"{id}\", which the plugin doesn't add"
                ))
            })
    };

    check_len(&c.sidebar_views, "contributes", "sidebarViews", MAX_ITEMS)?;
    for (i, v) in c.sidebar_views.iter_mut().enumerate() {
        let w = format!("Sidebar view {}", i + 1);
        check_id(&mut v.id, &w)?;
        req_str(&mut v.title, &w, "title", 60)?;
        check_icon(&mut v.icon, &w, "sidebar.right")?;
    }
    unique(c.sidebar_views.iter().map(|v| &v.id), "sidebar views")?;

    check_len(&c.toolbar, "contributes", "toolbar", MAX_ITEMS)?;
    for (i, b) in c.toolbar.iter_mut().enumerate() {
        let w = format!("Toolbar button {}", i + 1);
        clean_opt(&mut b.command, &w, "command", 40)?;
        clean_opt(&mut b.view, &w, "view", 40)?;
        if b.command.is_some() == b.view.is_some() {
            return refuse(format!("{w} needs a command or a view, not both"));
        }
        if let Some(cmd) = &b.command {
            has_cmd(cmd, &w)?;
        }
        if let Some(view) = &b.view
            && !c.sidebar_views.iter().any(|v| &v.id == view)
        {
            return refuse(format!(
                "{w} opens the view \"{view}\", which the plugin doesn't add"
            ));
        }
        check_id(&mut b.id, &w)?;
        req_str(&mut b.title, &w, "title", 60)?;
        check_icon(&mut b.icon, &w, "puzzlepiece.extension")?;
    }
    unique(c.toolbar.iter().map(|b| &b.id), "toolbar buttons")?;

    check_len(&c.tab_menu, "contributes", "tabMenu", MAX_ITEMS)?;
    for (i, m) in c.tab_menu.iter_mut().enumerate() {
        let w = format!("Tab menu item {}", i + 1);
        req_str(&mut m.command, &w, "command", 40)?;
        has_cmd(&m.command, &w)?;
        check_id(&mut m.id, &w)?;
        req_str(&mut m.title, &w, "title", 60)?;
    }
    unique(c.tab_menu.iter().map(|m| &m.id), "tab menu items")?;

    check_len(&c.live_sources, "contributes", "liveSources", MAX_ITEMS)?;
    for (i, s) in c.live_sources.iter_mut().enumerate() {
        let w = format!("Live source {}", i + 1);
        req_str(&mut s.kind, &w, "kind", 20)?;
        if !matches!(s.kind.as_str(), "pullRequests" | "documents") {
            return refuse(format!("{w}'s kind should be pullRequests or documents"));
        }
        clean_opt(&mut s.site, &w, "site", 200)?;
        if let Some(site) = &mut s.site {
            *site = host_pattern(site)
                .filter(|p| !p.contains('*'))
                .ok_or_else(|| {
                    Refusal(format!("{w}'s site should look like https://example.com"))
                })?;
        }
        check_id(&mut s.id, &w)?;
        req_str(&mut s.name, &w, "name", 60)?;
    }
    unique(c.live_sources.iter().map(|s| &s.id), "live sources")?;

    check_len(&c.themes, "contributes", "themes", MAX_ITEMS)?;
    for (i, t) in c.themes.iter_mut().enumerate() {
        let w = format!("Theme {}", i + 1);
        check_len(&t.colors, &w, "colors", MAX_THEME_COLORS)?;
        if t.colors.is_empty() {
            return refuse(format!("{w} has no colours"));
        }
        for color in &mut t.colors {
            if !valid_color(color) {
                return refuse(format!("{w}'s colours should look like #3A6073"));
            }
            color.make_ascii_uppercase();
        }
        check_id(&mut t.id, &w)?;
        req_str(&mut t.name, &w, "name", 60)?;
    }
    unique(c.themes.iter().map(|t| &t.id), "themes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest(extra: Value) -> String {
        let mut base =
            json!({ "manifestVersion": 1, "id": "hello", "name": "Hello", "version": "1.0.0" });
        base.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        base.to_string()
    }

    #[test]
    fn ids_versions_and_unknown_fields_are_checked() {
        for (extra, expect) in [
            (json!({ "id": "Hello" }), "lowercase"),
            (json!({ "id": "a" }), "2–40"),
            (json!({ "manifestVersion": 2 }), "requires apiVersion 1"),
            (json!({ "nmae": "x" }), "unknown field \"nmae\""),
            (json!({ "main": "../escape.js" }), "isn't a .js file"),
            (json!({ "main": "__bay/runtime.js" }), "isn't a .js file"),
        ] {
            let error = check(&manifest(extra.clone())).unwrap_err().0;
            assert!(error.contains(expect), "{extra}: {error}");
        }
    }

    #[test]
    fn host_patterns_are_https_except_on_this_computer() {
        assert_eq!(
            host_pattern("https://API.example.com/").as_deref(),
            Some("https://api.example.com")
        );
        assert_eq!(
            host_pattern("https://*.example.com:8443").as_deref(),
            Some("https://*.example.com:8443")
        );
        assert_eq!(
            host_pattern("http://localhost:3000").as_deref(),
            Some("http://localhost:3000")
        );
        for bad in [
            "http://example.com",
            "https://*",
            "https://*.com.",
            "https://example",
            "https://example.com/path",
            "https://user@example.com",
            "https://ex*ample.com",
            "ftp://example.com",
            "https://example.com:0",
            "https://*.localhost",
        ] {
            assert_eq!(host_pattern(bad), None, "{bad}");
        }
    }

    #[test]
    fn settings_have_defaults_and_secrets_have_none() {
        let m = check(&manifest(json!({ "settings": [
            { "key": "token", "title": "Token", "type": "secret" },
            { "key": "team", "title": "Team", "type": "text" },
            { "key": "compact", "title": "Compact", "type": "toggle" },
            { "key": "mode", "title": "Mode", "type": "choice", "options": [{ "value": "a", "title": "A" }, { "value": "b", "title": "B" }], "default": "b" },
        ] })))
        .unwrap();

        let defaults: Vec<_> = m.settings.iter().map(|s| s.default.clone()).collect();
        assert_eq!(
            defaults,
            vec![Value::Null, json!(""), json!(false), json!("b")]
        );

        let secret = check(&manifest(
            json!({ "settings": [{ "key": "t", "title": "T", "type": "secret", "default": "x" }] }),
        ));
        assert!(secret.unwrap_err().0.contains("can't have a default"));
        let twice = check(&manifest(
            json!({ "settings": [{ "key": "t", "title": "T", "type": "text" }, { "key": "t", "title": "U", "type": "text" }] }),
        ));
        assert!(twice.unwrap_err().0.contains("Two settings"));
    }

    #[test]
    fn buttons_and_menu_items_name_what_the_plugin_adds() {
        let ok = check(&manifest(json!({ "contributes": {
            "commands": [{ "id": "hi", "title": "Say Hi", "needs": "page", "keywords": ["hello"] }],
            "sidebarViews": [{ "id": "inbox", "title": "Inbox", "icon": "tray" }],
            "toolbar": [{ "id": "a", "title": "Hi", "command": "hi" }, { "id": "b", "title": "Inbox", "view": "inbox" }],
            "tabMenu": [{ "id": "m", "title": "Say Hi", "command": "hi" }],
            "liveSources": [{ "id": "issues", "name": "Issues", "kind": "pullRequests", "site": "https://example.com" }],
            "themes": [{ "id": "dusk", "name": "Dusk", "colors": ["#3a6073", "#F3904F"] }],
        } })))
        .unwrap();
        assert!(ok.contributes.commands[0].page);
        assert_eq!(ok.contributes.toolbar[0].icon, "puzzlepiece.extension");
        assert_eq!(ok.contributes.themes[0].colors, vec!["#3A6073", "#F3904F"]);

        for (contributes, expect) in [
            (
                json!({ "toolbar": [{ "id": "a", "title": "Hi", "command": "nope" }] }),
                "doesn't add",
            ),
            (
                json!({ "toolbar": [{ "id": "a", "title": "Hi" }] }),
                "a command or a view",
            ),
            (
                json!({ "tabMenu": [{ "id": "m", "title": "Hi", "command": "nope" }] }),
                "doesn't add",
            ),
            (
                json!({ "liveSources": [{ "id": "s", "name": "S", "kind": "mail" }] }),
                "pullRequests or documents",
            ),
            (
                json!({ "themes": [{ "id": "t", "name": "T", "colors": ["red"] }] }),
                "#3A6073",
            ),
            (
                json!({ "themes": [{ "id": "t", "name": "T", "colors": ["#000000", "#000000", "#000000", "#000000"] }] }),
                "more than 3",
            ),
            (
                json!({ "commands": [{ "id": "a", "title": "A", "icon": "Bad Icon" }] }),
                "symbol name",
            ),
        ] {
            let error = check(&manifest(json!({ "contributes": contributes.clone() })))
                .unwrap_err()
                .0;
            assert!(error.contains(expect), "{contributes}: {error}");
        }
    }

    #[test]
    fn paths_stay_inside_the_folder() {
        assert!(valid_path("main.js"));
        assert!(valid_path("lib/util.js"));
        for bad in [
            "",
            "/main.js",
            "../x.js",
            "a/../b.js",
            "a//b.js",
            ".hidden.js",
            "a\\b.js",
            "__bay/runtime.js",
            "c:x.js",
        ] {
            assert!(!valid_path(bad), "{bad}");
        }
    }

    #[test]
    fn seeded_plugin_names_and_paths_cannot_escape_their_folder() {
        const SEED: u64 = 0x91a6_2026_1208;
        let mut state = SEED;
        for case in 0..64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let name = format!("plugin-{state:x}");
            assert!(valid_id(&name), "seed={SEED:#x} case={case} name={name}");
            assert!(
                valid_path(&format!("assets/{name}/main.js")),
                "seed={SEED:#x} case={case}"
            );
            for bad in [
                format!(".{name}"),
                format!("../{name}"),
                format!("{name}/../entry.js"),
                format!("/{name}"),
                format!("{name}\\entry.js"),
                format!("{name}:entry.js"),
                format!("{name}\0.js"),
            ] {
                assert!(!valid_id(&bad), "seed={SEED:#x} case={case} id={bad:?}");
                assert!(!valid_path(&bad), "seed={SEED:#x} case={case} path={bad:?}");
            }
        }
    }
}
