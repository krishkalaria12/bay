//! Add Plugin… (lib/plugins/pluginActions.ts addPlugin): a plugin's folder copied into Bay's, what it may do said in the
//! Settings window, and the plugin turned on. A new plugin the person doesn't agree to goes again; an update they don't
//! agree to stays, turned off.

use std::path::Path;

use bay_runtime::plugins_pane::summary;
use gpui::App;
use serde_json::Value;

use crate::prompts::{ConfirmOptions, SETTINGS, confirm, when_confirmed};

/// The person picks the folder.
pub fn choose(cx: &mut App) {
    let parent = crate::platform::services::ServiceParent::capture(cx, Some(SETTINGS));
    crate::platform::answer(
        cx,
        |done| {
            crate::platform::files::choose_folder_titled(
                parent,
                "Add Plugin",
                "Choose a plugin's folder: the one with its manifest.json. Bay keeps a copy of it.",
                done,
            )
        },
        |folder, cx| {
            if let Some(folder) = folder {
                add(Path::new(&folder), cx);
            }
        },
    );
}

pub fn add(folder: &Path, cx: &mut App) {
    let Some(root) = super::root() else { return };
    let before: Vec<String> = super::entries()
        .into_iter()
        .map(|p| p.manifest.id)
        .collect();
    let installed = std::fs::create_dir_all(&root)
        .map_err(|e| format!("Bay's plugins folder couldn't be made: {e}"))
        .and_then(|()| bay_plugins::files::install(&root, folder).map_err(|r| r.0));
    let manifest = match installed {
        Ok(manifest) => manifest,
        Err(error) => {
            let options = ConfirmOptions::new("Bay couldn't add the plugin", &error, "OK");
            return when_confirmed(options.within(SETTINGS), cx, |_| {});
        }
    };
    let can: Vec<String> = summary(&serde_json::to_value(&manifest).unwrap_or(Value::Null))
        .iter()
        .map(|line| format!("• {line}"))
        .collect();
    let by = manifest
        .author
        .as_ref()
        .map(|a| format!(" by {a}"))
        .unwrap_or_default();
    let message = [
        manifest.description.clone(),
        format!(
            "{} {}{by} runs on its own, apart from your pages and from Bay. It can:",
            manifest.name, manifest.version
        ),
        can.join("\n"),
        "Settings › Plugins turns it off or removes it.".to_owned(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join("\n");
    let update = before.contains(&manifest.id);
    let options = ConfirmOptions::new(
        &format!("Add “{}”?", manifest.name),
        &message,
        if update {
            "Update Plugin"
        } else {
            "Add Plugin"
        },
    );
    confirm(
        options.within(SETTINGS),
        cx,
        move |confirmed, _, cx| match confirmed || update {
            true => super::set_enabled(&manifest.id, confirmed, cx),
            false => super::delete(&manifest.id, cx),
        },
    );
}
