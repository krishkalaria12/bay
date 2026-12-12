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
        lines.push("Run JavaScript in a separate plugin process".into());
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
    if claim == "process.trust.v1" {
        return "Run programs outside the plugin sandbox with your file and network access".into();
    }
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

/// Kept outside plugins.json so a broken plugin document cannot prevent recovery.
const SAFE_MODE_DOC: &str = "plugin-safe-mode.json";

#[derive(Debug)]
pub struct SafeMode {
    enabled: bool,
    forced: bool,
    error: Option<String>,
}

impl SafeMode {
    pub fn load(dir: Option<&bay_state::DataDir>, env: Option<&str>) -> Self {
        let forced = env.is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        });
        let saved = dir
            .ok_or_else(|| "Plugin data folder unavailable".to_owned())
            .and_then(|dir| dir.read(SAFE_MODE_DOC).map_err(|e| e.to_string()))
            .and_then(|text| match text {
                None => Ok(false),
                Some(text) => serde_json::from_str::<bool>(&text).map_err(|e| e.to_string()),
            });
        Self {
            enabled: forced || saved.as_ref().copied().unwrap_or(true),
            forced,
            error: saved
                .err()
                .map(|e| format!("Safe Mode is on because Bay couldn't read its setting. {e}")),
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn forced(&self) -> bool {
        self.forced
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Enter immediately even on a full disk. Only resume after saving the change.
    pub fn set(&mut self, enabled: bool, dir: Option<&bay_state::DataDir>) {
        if self.forced {
            return;
        }
        let result = dir
            .ok_or_else(|| "Plugin data folder unavailable".to_owned())
            .and_then(|dir| {
                dir.write(SAFE_MODE_DOC, if enabled { "true" } else { "false" })
                    .map_err(|e| e.to_string())
            });
        self.enabled = enabled || result.is_err();
        self.error = result.err().map(|e| {
            format!("Plugins remain paused for this session. Bay couldn't save the Safe Mode setting. {e}")
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::DataDir;

    #[test]
    fn safe_mode_survives_restart_without_rewriting_plugin_preferences() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        dir.write(crate::plugin_host::DOC, "damaged").unwrap();
        let mut mode = SafeMode::load(Some(&dir), None);
        assert!(!mode.enabled());
        mode.set(true, Some(&dir));
        let mut restored = SafeMode::load(Some(&dir), Some("0"));
        assert!(restored.enabled());
        restored.set(false, Some(&dir));
        assert!(!SafeMode::load(Some(&dir), None).enabled());
        assert_eq!(
            dir.read(crate::plugin_host::DOC).unwrap().as_deref(),
            Some("damaged")
        );
    }

    #[test]
    fn process_override_cannot_be_disabled_or_persisted_by_the_ui() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let mut mode = SafeMode::load(Some(&dir), Some("1"));
        mode.set(false, Some(&dir));
        assert!(mode.enabled() && mode.forced());
        assert_eq!(dir.read(SAFE_MODE_DOC).unwrap(), None);
        assert!(!SafeMode::load(Some(&dir), None).enabled());
    }

    #[test]
    fn unreadable_recovery_state_and_failed_writes_pause_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        dir.write(SAFE_MODE_DOC, "{").unwrap();
        let mut mode = SafeMode::load(Some(&dir), None);
        assert!(mode.enabled() && mode.error().is_some());
        mode.set(false, Some(&dir));
        assert!(!mode.enabled() && mode.error().is_none());
        mode.set(true, None);
        assert!(mode.enabled() && mode.error().is_some());
        mode.set(false, None);
        assert!(mode.enabled() && mode.error().is_some());
    }

    #[test]
    fn page_control_consent_explains_signed_in_access() {
        let lines = summary(&serde_json::json!({
            "manifestVersion": 2,
            "capabilities": [{"kind":"page.control","scope":{
                "type":"browser","profile":"current","window":"current","private":false
            }}]
        }));
        assert!(
            lines.iter().any(
                |line| line.contains("signed-in") && line.contains("excluding private windows")
            )
        );
        assert!(!lines.iter().any(|line| line.contains("cannot run")));
    }
}
