//! Native contributions are data owned by one approved generation. Resolve
//! conflicts in plugin ID order, independent of asynchronous host startup.
use crate::plugin_policy::named;
use bay_plugins::{capabilities::CapabilityKind as Kind, manifest::Manifest, view};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeSet, sync::Arc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    version: u64,
    slot: String,
    mode: String,
    view: Value,
    window_id: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Mount {
    pub plugin: String,
    pub generation: u64,
    pub revision: u64,
    pub window: String,
    pub profile: String,
    pub slot: String,
    pub replace: bool,
    pub view: Arc<Value>,
    actions: BTreeSet<String>,
}

impl Mount {
    pub fn parse(
        manifest: &Manifest,
        generation: u64,
        revision: u64,
        scope: &(String, String),
        args: Value,
    ) -> Result<Self, String> {
        let req: Request = serde_json::from_value(args).map_err(|_| "Invalid view request")?;
        if req.version != view::VERSION
            || req.window_id.is_some_and(|w| w != scope.0)
            || !matches!(
                req.slot.as_str(),
                "left" | "right" | "top" | "bottom" | "root"
            )
        {
            return Err("Unsupported view version, window or slot".into());
        }
        let kind = match req.mode.as_str() {
            "append" if req.slot != "root" => Kind::UiAppend,
            "replace" => Kind::UiReplace,
            _ => return Err("Unsupported slot mode".into()),
        };
        if !named(manifest, kind, &req.slot) {
            return Err("Slot access not granted".into());
        }
        let actions = view::validate(&req.view)?;
        Ok(Self {
            plugin: manifest.id.clone(),
            generation,
            revision,
            window: scope.0.clone(),
            profile: scope.1.clone(),
            slot: req.slot,
            replace: req.mode == "replace",
            view: Arc::new(req.view),
            actions,
        })
    }

    pub fn accepts(&self, action: &str, value: &Value) -> bool {
        self.actions.contains(action) && view::validate_event(&self.view, action, value)
    }
    pub fn key(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.plugin, self.generation, self.slot, self.window
        )
    }
}

#[derive(Default)]
pub struct Slots(Vec<Mount>);

impl Slots {
    pub fn insert(&mut self, mount: Mount) -> Result<(), String> {
        if let Some(i) = self.0.iter().position(|v| {
            v.plugin == mount.plugin && v.window == mount.window && v.slot == mount.slot
        }) {
            self.0[i] = mount;
            return Ok(());
        }
        if self.0.iter().filter(|v| v.plugin == mount.plugin).count() >= 16
            || self
                .0
                .iter()
                .filter(|v| v.window == mount.window && v.slot == mount.slot)
                .count()
                >= 8
        {
            return Err("Too many native contributions".into());
        }
        self.0.push(mount);
        self.0.sort_by(|a, b| a.plugin.cmp(&b.plugin));
        Ok(())
    }
    pub fn retain(&mut self, keep: impl FnMut(&Mount) -> bool) {
        self.0.retain(keep);
    }
    pub fn iter(&self) -> impl Iterator<Item = &Mount> {
        self.0.iter()
    }
    pub fn visible(
        &self,
        window: &str,
        slot: &str,
        eligible: impl Fn(&Mount) -> bool,
    ) -> Vec<Mount> {
        let candidates = self
            .0
            .iter()
            .filter(|v| v.window == window && v.slot == slot && eligible(v));
        if let Some(winner) = candidates.clone().find(|v| v.replace) {
            vec![winner.clone()]
        } else {
            candidates.cloned().collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn mount(plugin: &str, mode: &str, slot: &str, revision: u64) -> Result<Mount, String> {
        let manifest = bay_plugins::manifest::check(
            &json!({
                "manifestVersion":2,"apiVersion":1,"id":plugin,"name":"Example","version":"1",
                "capabilities":[{"kind":format!("ui.{mode}"),"scope":{"type":"named","name":slot}}]
            })
            .to_string(),
        )
        .unwrap();
        Mount::parse(
            &manifest,
            1,
            revision,
            &("window".into(), "profile".into()),
            json!({
                "slot":slot,"mode":mode,"version":1,"view":{"type":"button","label":"Go","action":format!("a{revision}")}
            }),
        )
    }
    #[test]
    fn slots_are_stable_and_only_live_handlers_are_eligible() {
        let mut slots = Slots::default();
        for (id, mode) in [
            ("zulu", "replace"),
            ("charlie", "append"),
            ("bravo", "replace"),
            ("alpha", "append"),
        ] {
            slots.insert(mount(id, mode, "right", 1).unwrap()).unwrap();
        }
        assert!(slots.visible("other", "right", |_| true).is_empty());
        assert_eq!(
            slots.visible("window", "right", |_| true)[0].plugin,
            "bravo"
        );
        assert_eq!(
            slots.visible("window", "right", |v| v.plugin != "bravo")[0].plugin,
            "zulu"
        );
        slots.retain(|v| !v.replace);
        slots
            .insert(mount("alpha", "append", "right", 2).unwrap())
            .unwrap();
        let views = slots.visible("window", "right", |_| true);
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].plugin, "alpha");
        assert!(!views[0].accepts("a1", &Value::Null));
        assert!(views[0].accepts("a2", &Value::Null));
        assert!(!views[0].accepts("a2", &json!("forged")));
    }
    #[test]
    fn whole_window_is_exclusive_and_bounded() {
        assert!(mount("app", "append", "root", 1).is_err());
        assert!(mount("app", "replace", "unknown", 1).is_err());
        let mut slots = Slots::default();
        for i in 0..8 {
            slots
                .insert(mount(&format!("demo{i}"), "replace", "root", 1).unwrap())
                .unwrap();
        }
        assert!(
            slots
                .insert(mount("overflow", "replace", "root", 1).unwrap())
                .is_err()
        );
        assert_eq!(slots.visible("window", "root", |_| true).len(), 1);
        assert!(slots.visible("window", "root", |_| false).is_empty());
    }
}
