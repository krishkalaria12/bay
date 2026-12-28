//! What a plugin may do and adds, as sentences for the person (lib/plugins/pluginActions.ts pluginSummary): Settings ›
//! Plugins' details and Add Plugin…'s question.

use bay_plugins::styles::StyleProperty;
use serde_json::Value;

fn count(n: usize, one: &str) -> String {
    if n == 1 {
        format!("a {one}")
    } else {
        format!("{n} {one}s")
    }
}

fn style_access(property: StyleProperty) -> String {
    format!(
        "Change how Bay draws: {}",
        crate::mods::property_name(property)
    )
}

/// What a plugin may do and adds, as sentences for the person (pluginSummary).
pub fn summary(manifest: &Value) -> Vec<String> {
    let list = |v: Option<&Value>| v.and_then(Value::as_array).map_or(0, Vec::len);
    let permissions = manifest.get("permissions");
    let contributes = manifest.get("contributes");
    let mut lines = Vec::new();
    if let Some(styles) = contributes.and_then(|c| c.get("styles")) {
        return StyleProperty::ALL
            .iter()
            .filter(|p| {
                styles
                    .get(p.target())
                    .is_some_and(|t| t.get(p.name()).is_some())
            })
            .map(|p| style_access(*p))
            .collect();
    }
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
        lines.push("See the address and title of the page you run its commands on (never an Incognito window’s)".to_owned());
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
                    "including Incognito windows"
                } else {
                    "excluding Incognito windows"
                }
            ),
            Scope::Origin { origin } => origin,
            Scope::Root { name, access } => format!("{access:?} in named root {name}"),
            Scope::Executable { path, .. } => path,
            Scope::Named { name } => name,
            Scope::Clipboard { access } => format!("{access:?}"),
        };
        use bay_plugins::capabilities::CapabilityKind;
        match capability.kind {
            CapabilityKind::PageOrigin => return format!("Read and change pages on {scope}. Installation enables Chromium extension developer mode for this profile"),
            CapabilityKind::PageWorld if scope=="MAIN" => return "Run scripts in MAIN where the website can observe and change their behavior".into(),
            CapabilityKind::UiReplace if scope=="root" => return "Replace the entire browser window. Press Ctrl + Alt + Shift + Esc to restore Bay".into(),
            _=>{}
        }
        return format!("{}: {scope}", capability.kind.description());
    }
    if let Some(path) = claim.strip_prefix(bay_plugins::grants::STYLE_CLAIM) {
        let known = StyleProperty::ALL.iter().find(|p| p.path() == path);
        return known.map_or_else(|| format!("Change {path}"), |p| style_access(*p));
    }
    if claim == "v1.tabs" {
        return "See the command page’s address and title".into();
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
const ROOT_START_DOC: &str = "plugin-root-starting.json";

/// Keep browser shortcuts, including the recovery chord, outside the plugin namespace.
pub fn valid_shortcut(name: &str) -> bool {
    name.strip_prefix("ctrl-alt-shift-")
        .is_some_and(|key| matches!(key.as_bytes(), [b'a'..=b'z']))
}

fn read_flag(dir: &bay_state::DataDir, name: &str) -> Result<bool, String> {
    match dir.read(name).map_err(|e| e.to_string())? {
        None => Ok(false),
        Some(text) => serde_json::from_str(&text).map_err(|e| e.to_string()),
    }
}

fn write_flag(dir: Option<&bay_state::DataDir>, name: &str, value: bool) -> Result<(), String> {
    dir.ok_or_else(|| "Plugin data folder unavailable".to_owned())?
        .write(name, if value { "true" } else { "false" })
        .map_err(|e| e.to_string())
}

#[derive(Debug, PartialEq, Eq)]
enum RootStartup {
    Idle,
    Armed,
    Stable,
}

#[derive(Debug)]
pub struct SafeMode {
    generation: u64,
    startup: RootStartup,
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
            .and_then(|dir| {
                Ok((
                    read_flag(dir, SAFE_MODE_DOC)?,
                    read_flag(dir, ROOT_START_DOC)?,
                ))
            });
        let error = match &saved {
            Ok((false, true)) => Some("Safe Mode is on because Bay stopped while starting a plugin window. Disable the problem plugin before resuming.".to_owned()),
            Err(e) => Some(format!("Safe Mode is on because Bay couldn’t read its setting. {e}")),
            _ => None,
        };
        Self {
            enabled: forced || !matches!(saved, Ok((false, false))),
            forced,
            error,
            generation: 0,
            startup: RootStartup::Idle,
        }
    }

    /// Persist the marker before replacing stock chrome. Repeated renders share one startup timer.
    pub fn arm_root(&mut self, dir: Option<&bay_state::DataDir>) -> Result<Option<u64>, String> {
        if self.enabled {
            return Err("Plugin Safe Mode is on".into());
        }
        if self.startup != RootStartup::Idle {
            return Ok(None);
        }
        write_flag(dir, ROOT_START_DOC, true)?;
        self.generation += 1;
        self.startup = RootStartup::Armed;
        Ok(Some(self.generation))
    }

    pub fn root_ready(&mut self, generation: u64, dir: Option<&bay_state::DataDir>) {
        if generation == self.generation {
            self.clean_exit(dir);
        }
    }

    /// Only disarm this session's marker. A recovered session needs explicit consent to resume.
    pub fn clean_exit(&mut self, dir: Option<&bay_state::DataDir>) {
        if self.startup == RootStartup::Armed {
            match write_flag(dir, ROOT_START_DOC, false) {
                Ok(()) => self.startup = RootStartup::Stable,
                Err(e) => {
                    self.error = Some(format!("Bay couldn’t clear plugin startup recovery. {e}"))
                }
            }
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
        self.startup = RootStartup::Idle;
        let result = if enabled {
            write_flag(dir, SAFE_MODE_DOC, true)
        } else {
            write_flag(dir, ROOT_START_DOC, false)
                .and_then(|()| write_flag(dir, SAFE_MODE_DOC, false))
        };
        self.enabled = enabled || result.is_err();
        self.error = result.err().map(|e| {
            format!("Plugins remain paused for this session. Bay couldn’t save the Safe Mode setting. {e}")
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::DataDir;

    #[test]
    fn interrupted_root_stays_paused_until_explicit_resume() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let mut mode = SafeMode::load(Some(&dir), None);
        assert!(mode.arm_root(Some(&dir)).unwrap().is_some());
        assert_eq!(mode.arm_root(Some(&dir)).unwrap(), None);
        let mut recovered = SafeMode::load(Some(&dir), Some("0"));
        assert!(recovered.enabled() && recovered.error().is_some());
        assert!(recovered.arm_root(Some(&dir)).is_err());
        recovered.clean_exit(Some(&dir));
        assert!(SafeMode::load(Some(&dir), None).enabled());
        recovered.set(false, Some(&dir));
        assert!(!SafeMode::load(Some(&dir), None).enabled());
    }

    #[test]
    fn failed_marker_clear_keeps_recovery_until_a_successful_write() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let mut mode = SafeMode::load(Some(&dir), None);
        let token = mode.arm_root(Some(&dir)).unwrap().unwrap();
        mode.root_ready(token, None);
        assert!(mode.error().is_some());
        let mut recovered = SafeMode::load(Some(&dir), Some("false"));
        recovered.set(false, None);
        assert!(recovered.enabled());
        assert!(SafeMode::load(Some(&dir), None).enabled());
        mode.clean_exit(Some(&dir));
        assert!(!SafeMode::load(Some(&dir), None).enabled());
    }

    #[test]
    fn stale_root_timer_cannot_disarm_new_session() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        let mut mode = SafeMode::load(Some(&dir), None);
        assert!(mode.arm_root(None).is_err());
        let old = mode.arm_root(Some(&dir)).unwrap().unwrap();
        mode.set(true, Some(&dir));
        mode.set(false, Some(&dir));
        let new = mode.arm_root(Some(&dir)).unwrap().unwrap();
        mode.root_ready(old, Some(&dir));
        assert!(SafeMode::load(Some(&dir), None).enabled());
        mode.root_ready(new, Some(&dir));
        assert_eq!(mode.arm_root(Some(&dir)).unwrap(), None);
        let mut next = SafeMode::load(Some(&dir), None);
        assert!(!next.enabled());
        next.arm_root(Some(&dir)).unwrap();
        next.clean_exit(Some(&dir));
        assert!(!SafeMode::load(Some(&dir), None).enabled());
        dir.write(ROOT_START_DOC, "broken").unwrap();
        assert!(SafeMode::load(Some(&dir), None).enabled());
    }

    #[test]
    fn shortcuts_exclude_browser_and_recovery_bindings() {
        assert!(valid_shortcut("ctrl-alt-shift-a"));
        assert!(!valid_shortcut("ctrl-alt-shift-9"));
        for name in [
            "ctrl-alt-shift-escape",
            "cmd-q",
            "ctrl-alt-shift-AA",
            "ctrl-alt-shift-",
            "ctrl-alt-shift-a b",
        ] {
            assert!(!valid_shortcut(name));
        }
    }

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
    fn window_and_page_consent_explain_host_effects() {
        let lines = summary(&serde_json::json!({"manifestVersion":2,"capabilities":[
            {"kind":"page.origin","scope":{"type":"origin","origin":"https://example.org"}},
            {"kind":"page.world","scope":{"type":"named","name":"MAIN"}},
            {"kind":"ui.replace","scope":{"type":"named","name":"root"}}
        ]}))
        .join(" ");
        for effect in [
            "https://example.org",
            "developer mode",
            "website can observe",
            "Ctrl + Alt + Shift + Esc",
        ] {
            assert!(lines.contains(effect), "{lines}");
        }
    }

    #[test]
    fn a_mod_says_what_it_draws_and_never_that_it_runs() {
        let lines = summary(
            &serde_json::json!({"manifestVersion":2,"kind":"mod","capabilities":[],
            "contributes":{"styles":{"sidebar.tab":{"radius":4},"sidebar.essential":{"iconSize":"large"}}}}),
        );
        assert_eq!(
            lines,
            [
                "Change how Bay draws: Sidebar row corners",
                "Change how Bay draws: Pinned tile icons",
            ]
        );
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
            lines
                .iter()
                .any(|line| line.contains("signed-in")
                    && line.contains("excluding Incognito windows"))
        );
        assert!(!lines.iter().any(|line| line.contains("cannot run")));
    }
}
