//! The crate layers (ARCHITECTURE.md): each crate may depend only on its own layer and the ones below it, GPUI only
//! from the UI up, and an async runtime or HTTP client only in the tools (any crate's tests may use one). In the UI,
//! a screen uses the shared crates and never another screen, so what two of them draw has one home. The core also reads no
//! clock (`clocks`).

use std::path::Path;
use std::process::Command;

use serde_json::Value;

use crate::clocks;

/// Lowest first: a layer may use itself and every layer before it.
const ORDER: &[&str] = &["core", "platform", "app", "ui", "ffi", "tools"];

/// The UI crates every screen may use.
const SHARED_UI: &[&str] = &["bay-widgets", "bay-platform", "bay-host", "bay-parts"];

/// The UI crate that puts the screens together.
const APP: &str = "bay-app";

/// Third-party crates a layer below `from` may not use, by name prefix.
const KEPT_UP: &[(&str, &str)] = &[
    ("gpui", "ui"),
    ("tokio", "tools"),
    ("reqwest", "tools"),
    ("hyper", "tools"),
    ("ureq", "tools"),
];

pub fn check(repo: &Path) -> Result<(), String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps", "--locked"])
        .current_dir(repo)
        .output()
        .map_err(|error| format!("couldn't run cargo metadata: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("cargo metadata: {error}"))?;
    let packages = metadata["packages"].as_array().cloned().unwrap_or_default();

    let crates: Vec<(String, String)> = packages
        .iter()
        .map(|package| {
            let manifest = package["manifest_path"].as_str().unwrap_or_default();
            let place = Path::new(manifest)
                .strip_prefix(repo)
                .unwrap_or(Path::new(manifest));
            (
                package["name"].as_str().unwrap_or_default().to_owned(),
                layer_of(place),
            )
        })
        .collect();
    let layer = |name: &str| {
        crates
            .iter()
            .find(|(crate_name, _)| crate_name == name)
            .map(|(_, layer)| layer.as_str())
    };

    let mut problems = Vec::new();
    for (package, (name, from)) in packages.iter().zip(&crates) {
        for dependency in package["dependencies"].as_array().into_iter().flatten() {
            let used = dependency["name"].as_str().unwrap_or_default();
            // Tests may reach for a runtime or client; only what ships keeps to the layers.
            let shipped = dependency["kind"].as_str() != Some("dev");
            let problem = match layer(used) {
                Some(to) if !may_use(from, to) => {
                    Some(format!("{name} ({from}) uses {used} ({to})"))
                }
                Some("ui") if from == "ui" && !may_draw_with(name, used) => Some(format!(
                    "{name} uses {used}, another screen: move what they share to bay-parts or bay-widgets, or ask \
                     the app for it through a host trait"
                )),
                Some(_) => None,
                None if !shipped => None,
                None => KEPT_UP
                    .iter()
                    .find(|(prefix, lowest)| used.starts_with(prefix) && !may_use(from, lowest))
                    .map(|(_, lowest)| {
                        format!("{name} ({from}) uses {used}, kept to {lowest} and above")
                    }),
            };
            problems.extend(problem);
        }
    }

    if problems.is_empty() {
        println!("layers: {} crates keep to their layers", crates.len());
        clocks::check(repo)
    } else {
        problems.sort();
        problems.dedup();
        Err(format!(
            "layers (ARCHITECTURE.md):\n  {}",
            problems.join("\n  ")
        ))
    }
}

/// `crates/<layer>/<crate>`; the relay is its own layer, which may use only the core.
fn layer_of(place: &Path) -> String {
    let mut parts = place.iter().filter_map(|part| part.to_str());
    match (parts.next(), parts.next()) {
        (Some("crates"), Some(layer)) => layer.to_owned(),
        _ => "relay".to_owned(),
    }
}

fn may_use(from: &str, to: &str) -> bool {
    if from == "relay" {
        return to == "core";
    }
    let rank = |layer: &str| ORDER.iter().position(|known| *known == layer);
    match (rank(from), rank(to)) {
        (Some(from), Some(to)) => to <= from,
        _ => false,
    }
}

/// Whether one UI crate may depend on another.
fn may_draw_with(name: &str, used: &str) -> bool {
    name == APP || SHARED_UI.contains(&used)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_uses_the_shared_crates_and_no_other_screen() {
        assert!(may_draw_with("bay-library", "bay-parts"));
        assert!(may_draw_with("bay-app", "bay-library"));
        assert!(!may_draw_with("bay-capture", "bay-library"));
        assert!(!may_draw_with("bay-parts", "bay-settings"));
        assert!(!may_draw_with("bay-library", "bay-app"));
    }

    #[test]
    fn layers_use_only_themselves_and_below() {
        assert!(may_use("app", "core"));
        assert!(may_use("app", "platform"));
        assert!(may_use("app", "app"));
        assert!(!may_use("core", "app"));
        assert!(!may_use("platform", "ui"));
        assert!(may_use("tools", "ui"));
        assert!(may_use("relay", "core"));
        assert!(!may_use("relay", "app"));
    }

    #[test]
    fn a_crate_takes_its_folder_as_layer() {
        assert_eq!(
            layer_of(Path::new("crates/core/bay-core/Cargo.toml")),
            "core"
        );
        assert_eq!(layer_of(Path::new("apps/sync-relay/Cargo.toml")), "relay");
    }
}
