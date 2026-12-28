//! What the plugin service decides without running anything (lib/plugins/pluginService.ts, pluginStore.ts,
//! pluginContext.ts): plugins.json's shape, how buttons, views and live sources are keyed, the page a command may see,
//! and what a plugin's row says.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use bay_plugins::protocol::{LinkDecision, web_address};
use bay_state::Browser;
use bay_state::store::{LinkDestination, is_incognito_space};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The plugins' saved state in the data folder.
pub const DOC: &str = "plugins.json";

/// plugins.json: which plugins are on, their settings, which secrets are set (never their values) and what each keeps.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Saved {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub muted: BTreeMap<String, BTreeSet<String>>,
    /// Keep names until cleanup succeeds, including after a locked keychain or restart.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub removing: BTreeSet<String>,
    #[serde(default)]
    pub enabled: BTreeMap<String, bool>,
    #[serde(default)]
    pub settings: BTreeMap<String, BTreeMap<String, Value>>,
    #[serde(default)]
    pub secrets: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub storage: BTreeMap<String, Map<String, Value>>,
}

impl Saved {
    /// The document, or a new one when it isn't there. Invalid state must not be replaced with an empty document.
    pub fn read(text: Option<&str>) -> Result<Self, serde_json::Error> {
        let Some(text) = text else {
            return Ok(Self::default());
        };
        let fields: Map<String, Value> = serde_json::from_str(text)?;
        serde_json::from_value(Value::Object(fields))
    }

    pub fn begin_removal(&mut self, id: &str, keys: &BTreeSet<String>) {
        self.enabled.insert(id.to_owned(), false);
        self.removing.insert(id.to_owned());
        for key in keys {
            self.mark_secret(id, key, true);
        }
    }

    /// The removals that stopped after the plugin's folder went: no row is left to ask for them again.
    pub fn half_removed(&self, root: &Path) -> Vec<String> {
        self.removing
            .iter()
            .filter(|id| matches!(root.join(id).try_exists(), Ok(false)))
            .cloned()
            .collect()
    }

    /// Everything of a plugin, gone.
    pub fn forget(&mut self, id: &str) {
        self.muted.remove(id);
        self.removing.remove(id);
        self.enabled.remove(id);
        self.settings.remove(id);
        self.secrets.remove(id);
        self.storage.remove(id);
    }

    /// Whether a secret setting has a value.
    pub fn secret_set(&self, id: &str, key: &str) -> bool {
        self.secrets
            .get(id)
            .is_some_and(|keys| keys.iter().any(|k| k == key))
    }

    /// Notes that a secret is set or forgotten; the keys stay sorted.
    pub fn mark_secret(&mut self, id: &str, key: &str, set: bool) {
        let keys = self.secrets.entry(id.to_owned()).or_default();
        keys.retain(|k| k != key);
        if set {
            keys.push(key.to_owned());
            keys.sort();
        }
    }
}

/// Native events belong to the sandbox generation that emitted them, including while waiting in the app's queue.
pub fn current_event(payload: &Value, generation: u64) -> bool {
    payload.get("generation").and_then(Value::as_u64) == Some(generation)
}

/// Where a plugin is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginStatus {
    Off,
    Starting,
    Running,
    Failed,
}

/// What a plugin's row says under its name (statusText).
pub fn status_text(
    enabled: bool,
    status: PluginStatus,
    error: Option<&str>,
    description: &str,
) -> String {
    let or = |text: &str, fallback: &str| {
        if text.is_empty() {
            fallback.to_owned()
        } else {
            text.to_owned()
        }
    };
    if !enabled {
        return or(description, "Off");
    }
    match (status, error) {
        (PluginStatus::Starting, _) => "Starting…".to_owned(),
        (PluginStatus::Failed, error) => error.unwrap_or("Stopped").to_owned(),
        (PluginStatus::Off, error) => error.unwrap_or("Off").to_owned(),
        (PluginStatus::Running, Some(error)) => format!("On · last error: {error}"),
        (PluginStatus::Running, None) => or(description, "On"),
    }
}

/// A plugin's button, view or source, as the state keys it (pluginKey).
pub fn key(plugin: &str, id: &str) -> String {
    format!("{plugin}/{id}")
}

/// A live folder source a plugin adds, as live folders name it (pluginSourceId).
pub fn source_id(plugin: &str, source: &str) -> String {
    format!("plugin:{plugin}:{source}")
}

/// A plugin source's plugin and source (parsePluginSourceId).
pub fn parse_source_id(id: &str) -> Option<(&str, &str)> {
    let (plugin, source) = id.strip_prefix("plugin:")?.split_once(':')?;
    let plugin_ok = (2..=40).contains(&plugin.len())
        && plugin.starts_with(|c: char| c.is_ascii_lowercase())
        && plugin
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    let source_ok = (1..=40).contains(&source.len())
        && source.starts_with(|c: char| c.is_ascii_alphabetic())
        && source
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    (plugin_ok && source_ok).then_some((plugin, source))
}

/// The front public main window: where a plugin's tab opens, and whose page is the active one (frontPublicWindow).
pub fn front_public_window(b: &Browser) -> Option<String> {
    let main = |id: &&String| {
        b.windows
            .get(*id)
            .is_some_and(|w| !w.incognito && !w.is_small())
    };
    b.ui.focus_order
        .iter()
        .find(main)
        .or_else(|| b.window_order.iter().find(main))
        .cloned()
}

/// A page as a plugin may see it: a web page only, never Bay's own.
fn page(b: &Browser, tab_id: &str) -> Option<(String, String)> {
    let tab = b.tabs.get(tab_id)?;
    if !web_address(&tab.url) {
        return None;
    }
    let title = [tab.custom_title.as_deref(), Some(tab.title.as_str())]
        .into_iter()
        .flatten()
        .find(|t| !t.is_empty())
        .unwrap_or(&tab.url);
    Some((tab.url.clone(), title.to_owned()))
}

/// The page a command runs on (commandPage): the tab it was run on from the tab menu, or the window's own; never a
/// private window's.
pub fn command_page(
    b: &Browser,
    window_id: &str,
    tab_id: Option<&str>,
) -> Option<(String, String)> {
    let window = b.windows.get(window_id).filter(|w| !w.incognito)?;
    match tab_id {
        None => page(b, &b.active_tab_id(window_id, None)?),
        Some(id) => b
            .tabs
            .get(id)
            .filter(|t| t.space_id == window.space_id)
            .and_then(|_| page(b, id)),
    }
}

/// The front public window's page (frontPage).
pub fn front_page(b: &Browser) -> Option<(String, String)> {
    command_page(b, &front_public_window(b)?, None)
}

/// The spaces a plugin may send a link to: the public ones, in the sidebar's order, by id and name.
fn link_spaces(b: &Browser) -> Vec<(&str, &str)> {
    b.space_order
        .iter()
        .filter(|id| !is_incognito_space(id))
        .filter_map(|id| Some((id.as_str(), b.spaces.get(id)?.name.as_str())))
        .collect()
}

/// What a decide hook is asked about a link from another app.
pub fn link_question(b: &Browser, url: &str, source_app: Option<&str>) -> Value {
    let spaces: Vec<Value> = link_spaces(b)
        .into_iter()
        .map(|(id, name)| json!({ "id": id, "name": name }))
        .collect();
    json!({ "url": url, "sourceApp": source_app, "spaces": spaces })
}

/// Where a decide hook's answer sends the link (pluginDestination): a space by its id, else by its name; None for a
/// space there isn't, which leaves the link to the rules.
pub fn link_destination(b: &Browser, decision: LinkDecision) -> Option<LinkDestination> {
    let wanted = match decision {
        LinkDecision::LittleBay => return Some(LinkDestination::LittleBay),
        LinkDecision::NewWindow => return Some(LinkDestination::NewWindow),
        LinkDecision::Space(wanted) => wanted,
    };
    let spaces = link_spaces(b);
    let name = wanted.to_lowercase();
    let (space, _) = spaces
        .iter()
        .find(|(id, _)| *id == wanted)
        .or_else(|| spaces.iter().find(|(_, n)| n.to_lowercase() == name))?;
    Some(LinkDestination::Space {
        space_id: (*space).to_owned(),
        sync_profile_id: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_sources_are_named_as_live_folders_name_them() {
        assert_eq!(source_id("pr-feed", "open"), "plugin:pr-feed:open");
        assert_eq!(
            parse_source_id("plugin:pr-feed:open"),
            Some(("pr-feed", "open"))
        );
        assert_eq!(parse_source_id("plugin:Pr:open"), None);
        assert_eq!(parse_source_id("plugin:pr-feed:9x"), None);
        assert_eq!(parse_source_id("github"), None);
        assert_eq!(key("pr-feed", "count"), "pr-feed/count");
    }

    #[test]
    fn plugins_json_keeps_which_secrets_are_set_and_forgets_a_plugin() {
        let mut saved =
            Saved::read(Some(r#"{"enabled":{"a":true},"storage":{"a":{"k":1}}}"#)).unwrap();
        assert_eq!(saved.enabled.get("a"), Some(&true));
        saved.mark_secret("a", "token", true);
        saved.mark_secret("a", "api", true);
        assert_eq!(saved.secrets["a"], ["api", "token"]);
        saved.mark_secret("a", "token", false);
        assert!(!saved.secret_set("a", "token") && saved.secret_set("a", "api"));
        saved.forget("a");
        assert_eq!(saved, Saved::default());
        assert!(Saved::read(Some("[1]")).is_err());
    }

    #[test]
    fn missing_state_is_new_but_invalid_existing_state_is_not() {
        assert_eq!(Saved::read(None).unwrap(), Saved::default());
        for text in ["", "{", "null", "[]", r#"{"enabled":{"a":"yes"}}"#] {
            assert!(Saved::read(Some(text)).is_err(), "{text}");
        }
    }

    // dea13eb11, 668d71322: a torn write must never look like a fresh
    // profile, even during cleanup of another plugin's locked secrets.
    #[test]
    fn interrupted_removal_saves_preserve_the_other_plugins_state_or_fail() {
        let mut saved = Saved::default();
        for id in ["demo", "demo-extra"] {
            saved.enabled.insert(id.into(), true);
            saved
                .settings
                .entry(id.into())
                .or_default()
                .insert("title".into(), json!("café"));
            saved
                .storage
                .entry(id.into())
                .or_default()
                .insert("items".into(), json!([1, {"owner": id}]));
            saved.mark_secret(id, "token", true);
        }
        for (id, other) in [("demo", "demo-extra"), ("demo-extra", "demo")] {
            let mut pending = saved.clone();
            pending.begin_removal(id, &BTreeSet::from(["@v2:token".into()]));
            let text = serde_json::to_string(&pending).unwrap();
            for (cut, _) in text.char_indices() {
                assert!(Saved::read(Some(&text[..cut])).is_err(), "{id} at {cut}");
            }
            let mut restored = Saved::read(Some(&text)).unwrap();
            assert_eq!(restored, pending);
            restored.forget(id);
            assert_eq!(restored.storage[other], saved.storage[other]);
            assert_eq!(restored.settings[other], saved.settings[other]);
            assert!(restored.enabled[other] && restored.secret_set(other, "token"));
            assert!(!restored.secret_set(id, "@v2:token"));
        }
    }

    #[test]
    fn queued_messages_and_exits_cannot_reach_a_replacement_sandbox() {
        for event in [
            json!({"id":"demo", "generation":1, "message":r#"{"t":"ready"}"#}),
            json!({"id":"demo", "generation":1, "message":r#"{"t":"done","n":1,"ok":true}"#}),
            json!({"id":"demo", "generation":1, "reason":"stopped"}),
        ] {
            assert!(current_event(&event, 1));
            assert!(!current_event(&event, 2));
        }
        assert!(!current_event(&json!({"id":"demo"}), 2));
        assert!(!current_event(&json!({"id":"demo", "generation":"2"}), 2));
    }

    #[test]
    fn a_command_sees_only_a_public_web_page() {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let w = b.create_window(bay_state::store::CreateWindow {
            url: Some("https://example.com/a".into()),
            ..Default::default()
        });
        let tab = b.active_tab_id(&w, None).expect("the window's tab");
        if let Some(t) = b.tabs.get_mut(&tab) {
            t.title = "Example".into();
        }
        assert_eq!(
            command_page(&b, &w, None),
            Some(("https://example.com/a".into(), "Example".into()))
        );
        assert_eq!(front_public_window(&b), Some(w.clone()));
        if let Some(t) = b.tabs.get_mut(&tab) {
            t.url = "bay://settings".into();
        }
        assert_eq!(command_page(&b, &w, None), None);
        let private = b.create_window(bay_state::store::CreateWindow {
            incognito: true,
            url: Some("https://example.com/b".into()),
            ..Default::default()
        });
        assert_eq!(command_page(&b, &private, None), None);
    }
    #[test]
    fn a_plugin_sends_a_link_to_a_public_space_by_id_or_name() {
        let b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let (id, space) = b.spaces.iter().next().expect("the first space");
        let question = link_question(&b, "https://a.dev/", Some("com.apple.mail"));
        assert_eq!(question["sourceApp"], "com.apple.mail");
        assert_eq!(
            question["spaces"],
            json!([{ "id": id, "name": space.name }])
        );
        let there = Some(LinkDestination::Space {
            space_id: id.clone(),
            sync_profile_id: None,
        });
        let to = |wanted: &str| link_destination(&b, LinkDecision::Space(wanted.to_owned()));
        assert_eq!(to(id), there);
        assert_eq!(to(&space.name.to_uppercase()), there);
        assert_eq!(to("nowhere"), None);
        assert_eq!(
            link_destination(&b, LinkDecision::LittleBay),
            Some(LinkDestination::LittleBay)
        );
    }

    #[test]
    fn locked_store_removal_keeps_retry_keys_across_restart() {
        let mut state = Saved::default();
        state.enabled.insert("demo".into(), true);
        state.begin_removal("demo", &BTreeSet::from(["@v2:token".into()]));
        let saved = serde_json::to_string(&state).unwrap();
        let mut retry = Saved::read(Some(&saved)).unwrap();
        assert!(retry.removing.contains("demo"));
        assert!(!retry.enabled["demo"]);
        assert!(retry.secret_set("demo", "@v2:token"));
        retry.forget("demo");
        assert_eq!(retry, Saved::default());
    }
}
