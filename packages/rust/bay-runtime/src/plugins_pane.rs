//! Settings › Plugins (components/settings/panes/Plugins.tsx, lib/plugins): the plugins folder's list as bay-plugins
//! reads it, joined with plugins.json (which are on and their settings), what each says it can do, and the changes the
//! pane makes to plugins.json.

use serde_json::{Map, Value, json};

/// The plugins' saved state in the data folder (pluginService.ts DOC).
pub const PLUGINS_DOC: &str = "plugins.json";

/// A plugin in the folder, with whether it's on.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: Option<String>,
    pub enabled: bool,
    pub manifest: Value,
}

/// A folder in the plugins folder that isn't a plugin this Bay reads, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub folder: String,
    pub error: String,
}

fn parse(saved: Option<&str>) -> Map<String, Value> {
    saved
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// The plugins and problems in bay-plugins' list (`{"plugins": [manifest…], "problems": [{folder, error}]}`), each
/// plugin on as plugins.json says (off when it doesn't).
pub fn entries(list: &Value, saved: Option<&str>) -> (Vec<PluginEntry>, Vec<Problem>) {
    let saved = parse(saved);
    let enabled = saved.get("enabled");
    let plugins = list
        .get("plugins")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|m| {
            let id = text(m, "id");
            PluginEntry {
                enabled: enabled
                    .and_then(|e| e.get(&id))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                name: text(m, "name"),
                version: text(m, "version"),
                description: text(m, "description"),
                author: m.get("author").and_then(Value::as_str).map(str::to_owned),
                manifest: m.clone(),
                id,
            }
        })
        .collect();
    let problems = list
        .get("problems")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|p| Problem {
            folder: text(p, "folder"),
            error: text(p, "error"),
        })
        .collect();
    (plugins, problems)
}

/// What a plugin's row says under its name (statusText), for a plugin that is on and running, or off.
pub fn status_text(entry: &PluginEntry) -> String {
    match (entry.enabled, entry.description.is_empty()) {
        (false, true) => "Off".to_owned(),
        (true, true) => "On".to_owned(),
        _ => entry.description.clone(),
    }
}

fn count(n: usize, one: &str) -> String {
    if n == 1 {
        format!("a {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// What a plugin may do and adds, as sentences for the person (pluginSummary).
pub fn summary(manifest: &Value) -> Vec<String> {
    let list = |v: Option<&Value>| v.and_then(Value::as_array).map_or(0, Vec::len);
    let permissions = manifest.get("permissions");
    let contributes = manifest.get("contributes");
    let mut lines = Vec::new();
    let hosts: Vec<String> = permissions
        .and_then(|p| p.get("hosts"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|h| {
            h.trim_start_matches("https://")
                .trim_start_matches("http://")
                .to_owned()
        })
        .collect();
    if !hosts.is_empty() {
        lines.push(format!(
            "Send requests to {}, without your cookies",
            hosts.join(", ")
        ));
    }
    let flag = |k: &str| permissions.and_then(|p| p.get(k)).and_then(Value::as_bool) == Some(true);
    if flag("tabs") {
        lines.push("See the address and title of the page you run its commands on (never a private window's)".to_owned());
    }
    if flag("links") {
        lines.push("Choose where links from other apps open".to_owned());
    }
    let secret = manifest
        .get("settings")
        .and_then(Value::as_array)
        .is_some_and(|s| {
            s.iter()
                .any(|s| s.get("type").and_then(Value::as_str) == Some("secret"))
        });
    if secret {
        lines.push("Keep what you give it in the Keychain".to_owned());
    }
    let adds: Vec<String> = [
        ("commands", "command"),
        ("toolbar", "toolbar button"),
        ("tabMenu", "tab menu item"),
        ("sidebarViews", "sidebar view"),
        ("liveSources", "live folder source"),
        ("themes", "theme"),
    ]
    .iter()
    .filter_map(|(key, one)| {
        let n = list(contributes.and_then(|c| c.get(*key)));
        (n > 0).then(|| count(n, one))
    })
    .collect();
    if !adds.is_empty() {
        lines.push(format!("Add {}", adds.join(", ")));
    }
    if lines.is_empty() {
        lines.push(
            "Nothing beyond its own page: it asks for no permissions and adds nothing".to_owned(),
        );
    }
    lines
}

/// plugins.json with a plugin turned on or off.
pub fn with_enabled(saved: Option<&str>, id: &str, on: bool) -> String {
    let mut map = parse(saved);
    let enabled = map
        .entry("enabled")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(e) = enabled {
        e.insert(id.to_owned(), json!(on));
    }
    Value::Object(map).to_string()
}

/// plugins.json with one of a plugin's settings saved.
pub fn with_setting(saved: Option<&str>, id: &str, key: &str, value: Value) -> String {
    let mut map = parse(saved);
    let settings = map
        .entry("settings")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(s) = settings {
        let own = s
            .entry(id.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(own) = own {
            own.insert(key.to_owned(), value);
        }
    }
    Value::Object(map).to_string()
}

/// A plugin's setting: what was saved, else its manifest's default.
pub fn setting_value(saved: Option<&str>, id: &str, setting: &Value) -> Value {
    let key = text(setting, "key");
    parse(saved)
        .get("settings")
        .and_then(|s| s.get(id))
        .and_then(|s| s.get(&key))
        .cloned()
        .unwrap_or_else(|| setting.get("default").cloned().unwrap_or(Value::Null))
}

/// plugins.json without anything of a removed plugin (deletePluginEverywhere).
pub fn without_plugin(saved: Option<&str>, id: &str) -> String {
    let mut map = parse(saved);
    for key in ["enabled", "settings", "secrets", "storage"] {
        if let Some(Value::Object(m)) = map.get_mut(key) {
            m.remove(id);
        }
    }
    Value::Object(map).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Value {
        json!({
            "plugins": [
                {"id": "notes", "name": "Notes", "version": "1.0", "description": "Jot things down.", "author": "Ann",
                 "permissions": {"hosts": ["https://api.notes.dev"], "tabs": true, "links": false},
                 "settings": [{"key": "token", "title": "Token", "type": "secret", "default": null},
                              {"key": "dark", "title": "Dark", "type": "toggle", "default": false}],
                 "contributes": {"commands": [{}, {}], "toolbar": [{}], "tabMenu": [], "sidebarViews": [], "liveSources": [], "themes": []}},
                {"id": "bare", "name": "Bare", "version": "0.1", "description": "",
                 "permissions": {"hosts": [], "tabs": false, "links": false}, "settings": [],
                 "contributes": {"commands": [], "toolbar": [], "tabMenu": [], "sidebarViews": [], "liveSources": [], "themes": []}}
            ],
            "problems": [{"folder": "junk", "error": "The folder has no manifest.json"}]
        })
    }

    #[test]
    fn joins_the_list_with_what_is_on() {
        let saved = r#"{"enabled": {"notes": true}}"#;
        let (plugins, problems) = entries(&list(), Some(saved));
        assert_eq!(plugins.len(), 2);
        assert!(plugins[0].enabled && !plugins[1].enabled);
        assert_eq!(plugins[0].author.as_deref(), Some("Ann"));
        assert_eq!(
            problems,
            [Problem {
                folder: "junk".into(),
                error: "The folder has no manifest.json".into()
            }]
        );
        assert_eq!(status_text(&plugins[0]), "Jot things down.");
        assert_eq!(status_text(&plugins[1]), "Off");
    }

    #[test]
    fn says_what_a_plugin_can_do() {
        let (plugins, _) = entries(&list(), None);
        assert_eq!(
            summary(&plugins[0].manifest),
            [
                "Send requests to api.notes.dev, without your cookies",
                "See the address and title of the page you run its commands on (never a private window's)",
                "Keep what you give it in the Keychain",
                "Add 2 commands, a toolbar button",
            ]
        );
        assert_eq!(
            summary(&plugins[1].manifest),
            ["Nothing beyond its own page: it asks for no permissions and adds nothing"]
        );
    }

    #[test]
    fn saves_switches_and_settings_and_forgets_removed_plugins() {
        let on = with_enabled(None, "notes", true);
        let (plugins, _) = entries(&list(), Some(&on));
        assert!(plugins[0].enabled);
        let dark = json!({"key": "dark", "type": "toggle", "default": false});
        assert_eq!(setting_value(Some(&on), "notes", &dark), json!(false));
        let set = with_setting(Some(&on), "notes", "dark", json!(true));
        assert_eq!(setting_value(Some(&set), "notes", &dark), json!(true));
        let gone = without_plugin(Some(&set), "notes");
        assert_eq!(setting_value(Some(&gone), "notes", &dark), json!(false));
        assert!(!entries(&list(), Some(&gone)).0[0].enabled);
    }
}
