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
    if manifest.get("manifestVersion").and_then(Value::as_u64) == Some(2) {
        lines.push("This package uses v2 declarations. This Bay cannot run it yet.".into());
        if let Some(capabilities) = manifest.get("capabilities").and_then(Value::as_array) {
            for capability in capabilities {
                lines.push(format!("Request {}", access_line(&capability.to_string())));
            }
        }
    }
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

/// A canonical grant claim as a sentence in the consent diff.
pub fn access_line(claim: &str) -> String {
    use bay_plugins::capabilities::{Capability, Scope};
    if let Ok(capability) = serde_json::from_str::<Capability>(claim) {
        let scope = match capability.scope {
            Scope::Browser {
                profile,
                window,
                private,
            } => format!(
                "profile {profile}, window {window}, {}",
                if private {
                    "including private windows"
                } else {
                    "excluding private windows"
                }
            ),
            Scope::Origin { origin } => origin,
            Scope::Root { name, access } => format!("{access:?} in named root {name}"),
            Scope::Executable { path, .. } => path,
            Scope::Named { name } => name,
            Scope::Clipboard { access } => format!("{access:?}"),
        };
        return format!("{}: {scope}", capability.kind.description());
    }
    if claim == "v1.tabs" {
        return "See the command page's address and title".into();
    }
    if claim == "v1.links" {
        return "Choose where external links open".into();
    }
    if let Ok(value) = serde_json::from_str::<Value>(claim) {
        if let Some(host) = value.get("v1.network").and_then(Value::as_str) {
            return format!("Send requests to {host}");
        }
        if let Some(secret) = value.get("v1.secret").and_then(Value::as_str) {
            return format!("Read the secret setting {secret}");
        }
    }
    claim.into()
}
