//! What a plugin may do and adds, as sentences for the person (lib/plugins/pluginActions.ts pluginSummary): Settings ›
//! Plugins' details and Add Plugin…'s question.

use serde_json::Value;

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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn says_what_a_plugin_can_do() {
        let notes = json!({
            "permissions": {"hosts": ["https://api.notes.dev"], "tabs": true, "links": false},
            "settings": [{"key": "token", "type": "secret"}, {"key": "dark", "type": "toggle"}],
            "contributes": {"commands": [{}, {}], "toolbar": [{}], "themes": []}
        });
        assert_eq!(
            summary(&notes),
            [
                "Send requests to api.notes.dev, without your cookies",
                "See the address and title of the page you run its commands on (never a private window's)",
                "Keep what you give it in the Keychain",
                "Add 2 commands, a toolbar button",
            ]
        );
        let bare = json!({"permissions": {"hosts": []}, "settings": [], "contributes": {}});
        assert_eq!(
            summary(&bare),
            ["Nothing beyond its own page: it asks for no permissions and adds nothing"]
        );
    }
}
